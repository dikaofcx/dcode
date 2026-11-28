use anyhow::{anyhow, Result};
use dcode_core::{cap, Config};
use dcode_rpc::{Framing, RpcConn};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::sync::Mutex;

pub struct Integrations {
    http: reqwest::Client,
    mcp: Mutex<HashMap<String, (RpcConn, Vec<Value>)>>,
    lsp: Mutex<HashMap<String, RpcConn>>,
    opened: Mutex<HashSet<String>>,
}

#[derive(Clone, Debug)]
pub struct McpTool {
    pub server: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

impl Default for Integrations {
    fn default() -> Self {
        Self {
            http: reqwest::Client::new(),
            mcp: Mutex::new(HashMap::new()),
            lsp: Mutex::new(HashMap::new()),
            opened: Mutex::new(HashSet::new()),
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

fn normalized_mcp_input_schema(input: Option<&Value>) -> Result<Value> {
    let mut schema = match input {
        Some(value) if value.is_object() => value.clone(),
        Some(_) => return Err(anyhow!("inputSchema must be an object")),
        None => return Err(anyhow!("inputSchema is missing")),
    };
    let object = schema
        .as_object_mut()
        .ok_or_else(|| anyhow!("inputSchema must be an object"))?;
    match object.get("type") {
        Some(value) if value.as_str() == Some("object") => {}
        Some(_) => return Err(anyhow!("root type must be object")),
        None => {
            object.insert("type".into(), json!("object"));
        }
    }
    validate_schema_node(&schema)?;
    Ok(schema)
}

fn validate_schema_node(schema: &Value) -> Result<()> {
    if schema.is_boolean() {
        return Ok(());
    }
    let object = schema
        .as_object()
        .ok_or_else(|| anyhow!("schema nodes must be objects or booleans"))?;
    if let Some(kind) = object.get("type") {
        const TYPES: &[&str] = &[
            "null", "boolean", "object", "array", "number", "string", "integer",
        ];
        let valid_type = match kind {
            Value::String(kind) => TYPES.contains(&kind.as_str()),
            Value::Array(kinds) => {
                !kinds.is_empty()
                    && kinds
                        .iter()
                        .all(|kind| kind.as_str().is_some_and(|kind| TYPES.contains(&kind)))
            }
            _ => false,
        };
        if !valid_type {
            return Err(anyhow!("type must name a JSON Schema type"));
        }
    }
    if let Some(properties) = object.get("properties") {
        let properties = properties
            .as_object()
            .ok_or_else(|| anyhow!("properties must be an object"))?;
        for property in properties.values() {
            validate_schema_node(property)?;
        }
    }
    if let Some(required) = object.get("required") {
        let required = required
            .as_array()
            .ok_or_else(|| anyhow!("required must be an array of strings"))?;
        if required.iter().any(|name| !name.is_string()) {
            return Err(anyhow!("required must be an array of strings"));
        }
    }
    if let Some(items) = object.get("items") {
        if let Some(items) = items.as_array() {
            for item in items {
                validate_schema_node(item)?;
            }
        } else {
            validate_schema_node(items)?;
        }
    }
    for key in [
        "additionalProperties",
        "not",
        "if",
        "then",
        "else",
        "contains",
        "propertyNames",
    ] {
        if let Some(value) = object.get(key) {
            validate_schema_node(value)?;
        }
    }
    for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        if let Some(value) = object.get(key) {
            let schemas = value
                .as_array()
                .ok_or_else(|| anyhow!("{key} must be an array of schemas"))?;
            for child in schemas {
                validate_schema_node(child)?;
            }
        }
    }
    Ok(())
}

impl Integrations {
    pub async fn http_request(&self, config: &Config, args: &Value) -> Result<String> {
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
        let method = args
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_ascii_uppercase();
        if !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].contains(&method.as_str()) {
            return Err(anyhow!("method not allowed: {method}"));
        }
        let mut req = self
            .http
            .request(reqwest::Method::from_bytes(method.as_bytes())?, url);
        if let Some(headers) = args.get("headers").and_then(Value::as_object) {
            for (key, value) in headers {
                if let Some(value) = value.as_str() {
                    req = req.header(key, value);
                }
            }
        }
        if let Some(json) = args.get("json") {
            req = req.json(json);
        } else if let Some(body) = args.get("body").and_then(Value::as_str) {
            req = req.body(body.to_string());
        }
        let resp = req.send().await?;
        let status = resp.status();
        let bytes = resp.bytes().await?;
        let bytes = &bytes[..bytes.len().min(200_000)];
        let text = String::from_utf8_lossy(bytes);
        Ok(format!("status: {status}\n{}", cap(&text, 20_000)))
    }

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

    /// Connect to configured MCP servers and return their tools and input schemas.
    /// A broken server is reported without preventing other servers from loading.
    pub async fn discover_mcp_tools(&self, config: &Config) -> (Vec<McpTool>, Vec<String>) {
        let mut discovered = Vec::new();
        let mut errors = Vec::new();
        for server in &config.mcp_servers {
            if let Err(error) = self.mcp_connection(config, &server.name).await {
                errors.push(format!("{}: {error}", server.name));
                continue;
            }
            let map = self.mcp.lock().await;
            let Some((_, tools)) = map.get(&server.name) else {
                errors.push(format!("{}: connection returned no tools", server.name));
                continue;
            };
            for tool in tools {
                let Some(name) = tool.get("name").and_then(Value::as_str) else {
                    errors.push(format!("{}: skipped MCP tool without a name", server.name));
                    continue;
                };
                let input_schema = match normalized_mcp_input_schema(tool.get("inputSchema")) {
                    Ok(schema) => schema,
                    Err(error) => {
                        errors.push(format!(
                            "{}/{}: invalid inputSchema: {error}",
                            server.name, name
                        ));
                        continue;
                    }
                };
                discovered.push(McpTool {
                    server: server.name.clone(),
                    name: name.to_string(),
                    description: tool
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    input_schema,
                });
            }
        }
        (discovered, errors)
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
                "capabilities": {
                    "textDocument": {
                        "diagnostic": {},
                        "codeAction": {
                            "codeActionLiteralSupport": {
                                "codeActionKind": {
                                    "valueSet": ["", "quickfix", "refactor", "source"]
                                }
                            }
                        }
                    }
                },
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
        let first_open = self.opened.lock().await.insert(uri.clone());
        let mut map = self.lsp.lock().await;
        let conn = map
            .get_mut(&name)
            .ok_or_else(|| anyhow!("LSP server disconnected"))?;
        if first_open {
            conn.notify(
                "textDocument/didOpen",
                json!({"textDocument": {
                    "uri": uri,
                    "languageId": language_id(path),
                    "version": 1,
                    "text": text,
                }}),
            )
            .await?;
        }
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

    pub async fn lsp_workspace_symbols(&self, config: &Config, args: &Value) -> Result<String> {
        let query = args.get("query").and_then(Value::as_str).unwrap_or("");
        let requested = args.get("server").and_then(Value::as_str).unwrap_or("");
        let server = if requested.is_empty() {
            config.lsp_servers.first()
        } else {
            config
                .lsp_servers
                .iter()
                .find(|server| server.name == requested)
        }
        .ok_or_else(|| anyhow!("no matching LSP server"))?;
        let ext = server
            .extensions
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("LSP server has no extensions"))?;
        let probe = config.workspace.join(format!("dcode-symbol-probe{ext}"));
        let name = self.lsp_connection(config, &probe).await?;
        let mut map = self.lsp.lock().await;
        let conn = map
            .get_mut(&name)
            .ok_or_else(|| anyhow!("LSP disconnected"))?;
        let mut result = conn
            .request("workspace/symbol", json!({"query": query}))
            .await?;
        if result
            .as_array()
            .map(|items| items.is_empty())
            .unwrap_or(false)
        {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            result = conn
                .request("workspace/symbol", json!({"query": query}))
                .await?;
        }
        Ok(cap(&result.to_string(), 20_000))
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

    pub async fn lsp_code_actions(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
        let character = args.get("character").and_then(Value::as_u64).unwrap_or(0);
        let mut end_line = args.get("end_line").and_then(Value::as_u64).unwrap_or(line);
        let mut end_character = args
            .get("end_character")
            .and_then(Value::as_u64)
            .unwrap_or(character + 1);
        let _ = self.lsp_connection(config, &path).await?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let (name, uri) = self.lsp_open(config, &path).await?;
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let diagnostics = match args.get("diagnostics") {
            Some(diagnostics) => diagnostics.clone(),
            None => {
                let notifications = conn.read_notifications(5000).await;
                notifications
                    .into_iter()
                    .filter(|notification| {
                        notification.get("method").and_then(Value::as_str)
                            == Some("textDocument/publishDiagnostics")
                            && notification
                                .get("params")
                                .and_then(|params| params.get("uri"))
                                .and_then(Value::as_str)
                                == Some(uri.as_str())
                    })
                    .filter_map(|notification| {
                        notification
                            .get("params")
                            .and_then(|params| params.get("diagnostics"))
                            .and_then(Value::as_array)
                            .cloned()
                    })
                    .flatten()
                    .collect::<Vec<_>>()
                    .into()
            }
        };
        if args.get("end_character").is_none() {
            if let Some(first) = diagnostics.as_array().and_then(|items| items.first()) {
                if let Some(range) = first.get("range") {
                    end_line = range
                        .get("end")
                        .and_then(|end| end.get("line"))
                        .and_then(Value::as_u64)
                        .unwrap_or(end_line);
                    end_character = range
                        .get("end")
                        .and_then(|end| end.get("character"))
                        .and_then(Value::as_u64)
                        .unwrap_or(end_character);
                }
            }
        }
        let result = conn
            .request(
                "textDocument/codeAction",
                json!({
                    "textDocument": {"uri": uri},
                    "range": {
                        "start": {"line": line, "character": character},
                        "end": {"line": end_line, "character": end_character}
                    },
                    "context": {"diagnostics": diagnostics, "triggerKind": 1}
                }),
            )
            .await?;
        Ok(cap(&result.to_string(), 24_000))
    }

    pub async fn lsp_apply_code_action(&self, config: &Config, args: &Value) -> Result<String> {
        let raw = self.lsp_code_actions(config, args).await?;
        let actions: Value = serde_json::from_str(&raw)?;
        let list = actions
            .as_array()
            .ok_or_else(|| anyhow!("no code actions"))?;
        let wanted = args
            .get("title")
            .and_then(Value::as_str)
            .map(|title| title.to_lowercase());
        let action = list
            .iter()
            .find(|action| {
                wanted.as_ref().is_some_and(|wanted| {
                    action
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(wanted)
                })
            })
            .or_else(|| {
                list.iter().find(|action| {
                    action.get("isPreferred").and_then(Value::as_bool) == Some(true)
                        && action.get("edit").is_some()
                })
            })
            .or_else(|| list.iter().find(|action| action.get("edit").is_some()))
            .ok_or_else(|| anyhow!("no applicable code action"))?;
        let edit = action
            .get("edit")
            .cloned()
            .ok_or_else(|| anyhow!("code action has no edit"))?;
        let title = action
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let applied = self
            .apply_workspace_edit(config, &json!({"edit": edit}))
            .await?;
        Ok(json!({"title": title, "applied": applied}).to_string())
    }

    pub async fn lsp_rename(&self, config: &Config, args: &Value) -> Result<String> {
        let new_name = args
            .get("new_name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("new_name required"))?;
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
        let character = args.get("character").and_then(Value::as_u64).unwrap_or(0);
        let _ = self.lsp_connection(config, &path).await?;
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let (name, uri) = self.lsp_open(config, &path).await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let result = conn
            .request(
                "textDocument/rename",
                json!({
                    "textDocument": {"uri": uri},
                    "position": {"line": line, "character": character},
                    "newName": new_name
                }),
            )
            .await?;
        Ok(cap(&result.to_string(), 16_000))
    }

    pub async fn lsp_formatting(&self, config: &Config, args: &Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("path required"))?;
        let path = safe_join(&config.workspace, rel)?;
        let tab_size = args.get("tab_size").and_then(Value::as_u64).unwrap_or(4);
        let insert_spaces = args
            .get("insert_spaces")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let (name, uri) = self.lsp_open(config, &path).await?;
        let mut map = self.lsp.lock().await;
        let conn = map.get_mut(&name).ok_or_else(|| anyhow!("no LSP"))?;
        let edits = conn
            .request(
                "textDocument/formatting",
                json!({
                    "textDocument": {"uri": uri},
                    "options": {"tabSize": tab_size, "insertSpaces": insert_spaces}
                }),
            )
            .await?;
        drop(map);
        let edits = edits.as_array().cloned().unwrap_or_default();
        if edits.is_empty() {
            return Ok(json!({"path": rel, "applied": 0}).to_string());
        }
        let mut changes = serde_json::Map::new();
        changes.insert(uri, Value::Array(edits));
        let applied = self
            .apply_workspace_edit(config, &json!({"changes": changes}))
            .await?;
        Ok(json!({"path": rel, "applied": applied}).to_string())
    }

    pub async fn apply_workspace_edit(&self, config: &Config, args: &Value) -> Result<String> {
        let edit = args.get("edit").unwrap_or(args);
        let mut files: BTreeMap<PathBuf, Vec<Value>> = BTreeMap::new();
        if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
            for (uri, edits) in changes {
                if let Some(edits) = edits.as_array() {
                    files
                        .entry(uri_to_path(uri)?)
                        .or_default()
                        .extend(edits.clone());
                }
            }
        }
        if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
            for change in changes {
                let Some(text_document) = change.get("textDocument") else {
                    continue;
                };
                let Some(uri) = text_document.get("uri").and_then(Value::as_str) else {
                    continue;
                };
                let Some(edits) = change.get("edits").and_then(Value::as_array) else {
                    continue;
                };
                files
                    .entry(uri_to_path(uri)?)
                    .or_default()
                    .extend(edits.clone());
            }
        }
        if files.is_empty() {
            return Err(anyhow!("workspace edit has no text changes"));
        }
        let root = config
            .workspace
            .canonicalize()
            .unwrap_or_else(|_| config.workspace.clone());
        let mut total = 0usize;
        let mut changed = 0usize;
        for (path, mut edits) in files {
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            if !canonical.starts_with(&root) {
                return Err(anyhow!(
                    "workspace edit escapes workspace: {}",
                    path.display()
                ));
            }
            let mut text = tokio::fs::read_to_string(&path).await?;
            let mut spans = Vec::new();
            for edit in edits.drain(..) {
                let Some(range) = edit.get("range") else {
                    continue;
                };
                let start = position_to_offset(&text, range.get("start"))
                    .ok_or_else(|| anyhow!("bad edit start"))?;
                let end = position_to_offset(&text, range.get("end"))
                    .ok_or_else(|| anyhow!("bad edit end"))?;
                if start > end {
                    return Err(anyhow!("edit start after end"));
                }
                let new_text = edit.get("newText").and_then(Value::as_str).unwrap_or("");
                spans.push((start, end, new_text.to_string()));
            }
            spans.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (start, end, new_text) in spans {
                text.replace_range(start..end, &new_text);
                total += 1;
            }
            let temp = path.with_extension(format!("dcode-edit-{}", std::process::id()));
            tokio::fs::write(&temp, text.as_bytes()).await?;
            tokio::fs::rename(&temp, &path).await?;
            changed += 1;
        }
        Ok(format!("applied {total} edits across {changed} files"))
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
        Ok(crate::search_workspace(&config.workspace, query, limit))
    }
}

fn language_id(path: &Path) -> &str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "rs" => "rust",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" => "javascript",
        "jsx" => "javascriptreact",
        "py" => "python",
        "cc" | "cpp" | "hpp" => "cpp",
        "h" => "c",
        "md" => "markdown",
        other => other,
    }
}

fn uri_to_path(uri: &str) -> Result<PathBuf> {
    let raw = uri
        .strip_prefix("file://")
        .ok_or_else(|| anyhow!("unsupported URI: {uri}"))?;
    let mut bytes = Vec::new();
    let raw = raw.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            let hex = std::str::from_utf8(&raw[i + 1..i + 3])?;
            bytes.push(u8::from_str_radix(hex, 16)?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()))
}

fn position_to_offset(text: &str, position: Option<&Value>) -> Option<usize> {
    let position = position?;
    let line = position.get("line")?.as_u64()? as usize;
    let character = position.get("character")?.as_u64()? as usize;
    let mut line_start = 0usize;
    for _ in 0..line {
        line_start = text[line_start..].find('\n')? + line_start + 1;
    }
    let mut utf16 = 0usize;
    for (offset, ch) in text[line_start..].char_indices() {
        if utf16 >= character {
            return Some(line_start + offset);
        }
        if ch == '\n' {
            break;
        }
        utf16 += ch.len_utf16();
    }
    if utf16 == character {
        Some(text.len())
    } else {
        None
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

    #[test]
    fn mcp_schema_validation_rejects_invalid_provider_shapes() {
        assert!(normalized_mcp_input_schema(None).is_err());
        assert!(normalized_mcp_input_schema(Some(&json!("object"))).is_err());
        assert!(normalized_mcp_input_schema(Some(&json!([]))).is_err());
        assert!(normalized_mcp_input_schema(Some(&json!({"type": 7}))).is_err());
        assert!(normalized_mcp_input_schema(Some(&json!({
            "type": "object",
            "properties": {"query": {"type": 7}}
        })))
        .is_err());
        assert!(normalized_mcp_input_schema(Some(&json!({
            "type": "object",
            "not": [true]
        })))
        .is_err());
        assert!(normalized_mcp_input_schema(Some(&json!({
            "type": "object",
            "required": ["query"]
        })))
        .is_ok());
    }
}
