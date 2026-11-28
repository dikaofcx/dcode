use anyhow::{anyhow, Result};
use dcode_core::{cap, Config};
use dcode_rpc::{Framing, RpcConn};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::sync::Mutex;

pub struct Integrations {
    http: reqwest::Client,
    mcp: Mutex<HashMap<String, (RpcConn, Vec<Value>)>>,
    lsp: Mutex<HashMap<String, RpcConn>>,
}

impl Default for Integrations {
    fn default() -> Self {
        Self {
            http: reqwest::Client::new(),
            mcp: Mutex::new(HashMap::new()),
            lsp: Mutex::new(HashMap::new()),
        }
    }
}

fn host_allowed(url: &str, allowed: &[String]) -> bool {
    if allowed.is_empty() {
        return true;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    allowed.iter().any(|pattern| {
        host == pattern || host.ends_with(&format!(".{}", pattern.trim_start_matches('.')))
    })
}

fn strip_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let Some(start) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            out.push_str(after);
            break;
        };
        let tag = after[1..end].trim().to_ascii_lowercase();
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if name == "script" || name == "style" {
            let closing = format!("</{name}");
            let lower = after.to_ascii_lowercase();
            let skip_to = if let Some(pos) = lower.find(&closing) {
                after[pos..]
                    .find('>')
                    .map(|offset| pos + offset + 1)
                    .unwrap_or(after.len())
            } else {
                end + 1
            };
            rest = &after[skip_to..];
        } else {
            out.push(' ');
            rest = &after[end + 1..];
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Integrations {
    pub async fn web_fetch(&self, config: &Config, args: &Value) -> Result<String> {
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("url required"))?;
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(anyhow!("only http/https URLs allowed"));
        }
        if !host_allowed(url, &config.web_allow_hosts) {
            return Err(anyhow!("host not in web_allow_hosts"));
        }
        let resp = self.http.get(url).send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        let bytes = if bytes.len() > 200_000 {
            &bytes[..200_000]
        } else {
            &bytes
        };
        let text = String::from_utf8_lossy(bytes);
        let text = if status.as_u16() == 200 {
            strip_html(&text)
        } else {
            text.to_string()
        };
        Ok(format!(
            "url: {url}\nstatus: {status}\n{}",
            dcode_core::cap(&text, 20_000)
        ))
    }

    pub async fn browser_open(&self, config: &Config, args: &Value) -> Result<String> {
        let url = args
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("url required"))?;
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err(anyhow!("only http/https URLs allowed"));
        }
        if !host_allowed(url, &config.web_allow_hosts) {
            return Err(anyhow!("host not in web_allow_hosts"));
        }
        let chrome = [
            "/usr/bin/google-chrome",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
        ]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .ok_or_else(|| anyhow!("no headless browser installed"))?;
        let out = Command::new(chrome)
            .args([
                "--headless=new",
                "--no-sandbox",
                "--disable-gpu",
                "--disable-dev-shm-usage",
                "--virtual-time-budget=5000",
                "--dump-dom",
                url,
            ])
            .output()?;
        if !out.status.success() {
            return Err(anyhow!(
                "browser exit {:?}: {}",
                out.status.code(),
                cap(&String::from_utf8_lossy(&out.stderr), 1000)
            ));
        }
        Ok(cap(
            &strip_html(&String::from_utf8_lossy(&out.stdout)),
            20_000,
        ))
    }

    pub async fn web_search(&self, args: &Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("query required"))?;
        let url = format!(
            "https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1",
            urlencoding(query)
        );
        let resp = self.http.get(url).send().await?;
        let value: Value = resp.json().await?;
        let mut lines = Vec::new();
        if let Some(text) = value.get("AbstractText").and_then(Value::as_str) {
            if !text.is_empty() {
                lines.push(text.to_string());
            }
        }
        if let Some(topics) = value.get("RelatedTopics").and_then(Value::as_array) {
            for topic in topics.iter().take(10) {
                let text = topic
                    .get("Text")
                    .and_then(Value::as_str)
                    .or_else(|| topic.get("FirstURL").and_then(Value::as_str));
                if let Some(text) = text {
                    if !text.is_empty() {
                        lines.push(text.to_string());
                    }
                }
            }
        }
        Ok(if lines.is_empty() {
            "no results".into()
        } else {
            dcode_core::cap(&lines.join("\n"), 12_000)
        })
    }

    async fn mcp_connection(&self, config: &Config, name: &str) -> Result<()> {
        let mut map = self.mcp.lock().await;
        if map.contains_key(name) {
            return Ok(());
        }
        let server = config
            .mcp_servers
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| anyhow!("no MCP server: {name}"))?;
        let mut conn = RpcConn::spawn(
            &server.command,
            &server.args,
            &server.env,
            &config.workspace,
            Framing::Newline,
        )
        .await?;
        conn.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "dcode", "version": "0.2.0"},
            }),
        )
        .await?;
        conn.notify("notifications/initialized", json!({})).await?;
        let tools = conn
            .request("tools/list", json!({}))
            .await?
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        map.insert(name.to_string(), (conn, tools));
        Ok(())
    }

    pub async fn mcp_tools(&self, config: &Config, args: &Value) -> Result<String> {
        let requested = args.get("server").and_then(Value::as_str).unwrap_or("");
        if requested.is_empty() {
            if config.mcp_servers.is_empty() {
                return Ok("no MCP servers configured".into());
            }
            let names: Vec<&str> = config.mcp_servers.iter().map(|s| s.name.as_str()).collect();
            let mut out = format!(
                "MCP servers: {}\nuse /mcp or mcp_call with a server name",
                names.join(", ")
            );
            for name in names {
                self.mcp_connection(config, name).await?;
                let map = self.mcp.lock().await;
                if let Some((_, tools)) = map.get(name) {
                    for tool in tools {
                        let tool_name = tool.get("name").and_then(Value::as_str).unwrap_or("?");
                        out.push_str(&format!(
                            "\n{name}.{tool_name}: {}",
                            tool.get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                        ));
                    }
                }
            }
            Ok(cap(&out, 20_000))
        } else {
            self.mcp_connection(config, requested).await?;
            let map = self.mcp.lock().await;
            let tools = map
                .get(requested)
                .map(|(_, tools)| tools.clone())
                .unwrap_or_default();
            let names: Vec<&str> = tools
                .iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str))
                .collect();
            Ok(format!("{requested} tools: {}", names.join(", ")))
        }
    }

    pub async fn mcp_call(&self, config: &Config, args: &Value) -> Result<String> {
        let server = args
            .get("server")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("server required"))?;
        let tool = args
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("tool required"))?;
        let arguments = args.get("arguments").cloned().unwrap_or(json!({}));
        self.mcp_connection(config, server).await?;
        let mut map = self.mcp.lock().await;
        let (conn, _) = map
            .get_mut(server)
            .ok_or_else(|| anyhow!("MCP server disconnected: {server}"))?;
        let result = conn
            .request("tools/call", json!({"name": tool, "arguments": arguments}))
            .await?;
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| i.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_else(|| result.to_string());
        Ok(cap(&text, 20_000))
    }

    async fn lsp_connection(&self, config: &Config, path: &Path) -> Result<String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let server = config
            .lsp_servers
            .iter()
            .find(|s| s.extensions.iter().any(|e| e == &ext))
            .ok_or_else(|| anyhow!("no LSP server for {ext}"))?;
        let name = server.name.clone();
        {
            let map = self.lsp.lock().await;
            if map.contains_key(&name) {
                return Ok(name);
            }
        }
        let mut conn = RpcConn::spawn(
            &server.command,
            &server.args,
            &HashMap::new(),
            &config.workspace,
            Framing::Lsp,
        )
        .await?;
        let root = format!("file://{}", config.workspace.display());
        conn.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root,
                "capabilities": {},
                "workspaceFolders": [{"uri": format!("file://{}", config.workspace.display()), "name": "workspace"}],
            }),
        )
        .await?;
        conn.notify("initialized", json!({})).await?;
        self.lsp.lock().await.insert(name.clone(), conn);
        Ok(name)
    }

    async fn lsp_open(&self, config: &Config, path: &Path) -> Result<(String, String)> {
        let name = self.lsp_connection(config, path).await?;
        let uri = format!("file://{}", path.display());
        let text = tokio::fs::read_to_string(path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map
            .get_mut(&name)
            .ok_or_else(|| anyhow!("LSP server disconnected"))?;
        conn.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri,
                "languageId": path.extension().and_then(|e| e.to_str()).unwrap_or("text"),
                "version": 1,
                "text": text,
            }}),
        )
        .await?;
        Ok((name, uri))
    }

    pub async fn lsp_definition(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
        let character = args.get("character").and_then(Value::as_u64).unwrap_or(0);
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let result = conn
            .request(
                "textDocument/definition",
                json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}),
            )
            .await?;
        Ok(cap(&result.to_string(), 10_000))
    }

    pub async fn lsp_references(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
        let character = args.get("character").and_then(Value::as_u64).unwrap_or(0);
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let result = conn
            .request(
                "textDocument/references",
                json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}, "context": {"includeDeclaration": true}}),
            )
            .await?;
        Ok(cap(&result.to_string(), 10_000))
    }

    pub async fn lsp_symbols(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args.get("path").and_then(Value::as_str).unwrap_or("");
        let query = args.get("query").and_then(Value::as_str).unwrap_or("");
        if rel.is_empty() {
            let server = config
                .lsp_servers
                .first()
                .ok_or_else(|| anyhow!("no LSP servers configured"))?;
            let name = server.name.clone();
            let mut map = self.lsp.lock().await;
            let conn = map
                .get_mut(&name)
                .ok_or_else(|| anyhow!("LSP not initialized"))?;
            let result = conn
                .request("workspace/symbol", json!({"query": query}))
                .await?;
            return Ok(cap(&result.to_string(), 12_000));
        }
        let path = safe_join(&config.workspace, rel)?;
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let result = conn
            .request(
                "textDocument/documentSymbol",
                json!({"textDocument": {"uri": uri}}),
            )
            .await?;
        Ok(cap(&result.to_string(), 12_000))
    }

    async fn lsp_position(
        &self,
        config: &Config,
        args: &Value,
        method: &str,
        extra: Value,
    ) -> Result<Value> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
        let character = args.get("character").and_then(Value::as_u64).unwrap_or(0);
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut params = json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        if let (Some(base), Some(ext)) = (params.as_object_mut(), extra.as_object()) {
            for (key, value) in ext {
                base.insert(key.clone(), value.clone());
            }
        }
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        conn.request(method, params).await
    }

    pub async fn lsp_hover(&self, config: &Config, args: &Value) -> Result<String> {
        let result = self
            .lsp_position(config, args, "textDocument/hover", json!({}))
            .await?;
        Ok(cap(&result.to_string(), 8_000))
    }

    pub async fn lsp_completion(&self, config: &Config, args: &Value) -> Result<String> {
        let result = self
            .lsp_position(config, args, "textDocument/completion", json!({}))
            .await?;
        Ok(cap(&result.to_string(), 12_000))
    }

    pub async fn lsp_diagnostics(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let result = conn
            .request(
                "textDocument/diagnostic",
                json!({"textDocument": {"uri": uri}}),
            )
            .await?;
        Ok(cap(&result.to_string(), 16_000))
    }

    pub async fn lsp_rename(&self, config: &Config, args: &Value) -> Result<String> {
        let new_name = args
            .get("new_name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("new_name required"))?;
        let result = self
            .lsp_position(
                config,
                args,
                "textDocument/rename",
                json!({"newName": new_name}),
            )
            .await?;
        Ok(cap(&result.to_string(), 16_000))
    }

    pub async fn semantic_search(&self, config: &Config, args: &Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("query required"))?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(8)
            .min(30) as usize;
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|t| t.len() > 1)
            .map(|t| t.to_ascii_lowercase())
            .collect();
        if terms.is_empty() {
            return Err(anyhow!("query has no usable terms"));
        }
        let root = config
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| config.workspace.clone());
        let mut hits: Vec<(usize, String, String)> = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = tokio::fs::read_dir(&dir).await else {
                continue;
            };
            let mut entries = entries;
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                let Ok(meta) = entry.metadata().await else {
                    continue;
                };
                if meta.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') || name == "target" || name == "node_modules" {
                        continue;
                    }
                    stack.push(path);
                    continue;
                }
                if meta.len() > 512_000 {
                    continue;
                }
                let Ok(text) = tokio::fs::read_to_string(&path).await else {
                    continue;
                };
                let lower = text.to_ascii_lowercase();
                let mut score = 0usize;
                for term in &terms {
                    score += lower.matches(term).count();
                }
                if lower.contains(&query.to_ascii_lowercase()) {
                    score += 10;
                }
                if score == 0 {
                    continue;
                }
                let rel = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                let snippet = text
                    .lines()
                    .find(|line| terms.iter().any(|t| line.to_ascii_lowercase().contains(t)))
                    .unwrap_or("")
                    .trim();
                hits.push((score, rel, cap(snippet, 240)));
            }
        }
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        if hits.is_empty() {
            return Ok("no matches".into());
        }
        let mut out = String::new();
        for (score, rel, snippet) in hits.into_iter().take(limit) {
            out.push_str(&format!("{score:>4}  {rel}  {snippet}\n"));
        }
        Ok(cap(&out, 20_000))
    }
}

fn safe_join(workspace: &Path, rel: &str) -> Result<PathBuf> {
    let path = workspace.join(rel);
    let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    if !canonical.starts_with(&root) {
        return Err(anyhow!("path escapes workspace"));
    }
    Ok(path)
}

fn urlencoding(input: &str) -> String {
    let mut out = String::new();
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_strip_removes_tags_and_scripts() {
        let html = "<html><script>bad()</script><body>Hello <b>world</b></body></html>";
        assert_eq!(strip_html(html), "Hello world");
    }

    #[test]
    fn host_allow_matches_subdomain() {
        let allowed = vec!["example.com".to_string()];
        assert!(host_allowed("https://docs.example.com/a", &allowed));
        assert!(!host_allowed("https://evil.net", &allowed));
    }
}
