use anyhow::{anyhow, Result};
use dcode_core::{cap, Config};
use dcode_rpc::{Framing, RpcConn};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;

static NEXT_WORKSPACE_EDIT_TEMP_ID: AtomicU64 = AtomicU64::new(1);
const MAX_HTTP_RESPONSE_BYTES: usize = 200_000;
const MAX_MCP_TOOL_PAGES: usize = 128;

async fn read_response_prefix(mut response: reqwest::Response) -> Result<(Vec<u8>, bool)> {
    let mut body = Vec::with_capacity(MAX_HTTP_RESPONSE_BYTES);
    loop {
        let Some(chunk) = response.chunk().await? else {
            return Ok((body, false));
        };
        let remaining = MAX_HTTP_RESPONSE_BYTES.saturating_sub(body.len());
        if chunk.len() > remaining {
            body.extend_from_slice(&chunk[..remaining]);
            return Ok((body, true));
        }
        body.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }
}

pub struct Integrations {
    http: reqwest::Client,
    mcp: Mutex<HashMap<String, (RpcConn, Vec<Value>)>>,
    lsp: Mutex<HashMap<String, RpcConn>>,
    documents: Mutex<HashMap<(String, String), OpenDocument>>,
}

struct OpenDocument {
    version: u64,
    text: String,
}

struct PreparedWorkspaceFile {
    path: PathBuf,
    original: Vec<u8>,
    updated: Vec<u8>,
    permissions: std::fs::Permissions,
}

struct StagedWorkspaceFile {
    path: PathBuf,
    original: Vec<u8>,
    permissions: std::fs::Permissions,
    temporary: Option<PathBuf>,
}

fn did_change_params(uri: &str, version: u64, text: &str) -> (u64, Value) {
    let version = version.saturating_add(1);
    (
        version,
        json!({
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": text}],
        }),
    )
}

fn stage_workspace_file(
    path: &Path,
    contents: &[u8],
    permissions: &std::fs::Permissions,
) -> Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("workspace edit file has no parent"))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let (temporary, mut file) = loop {
        let id = NEXT_WORKSPACE_EDIT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(
            ".{name}.dcode-edit-{}-{id}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let result = (|| -> std::io::Result<()> {
        file.set_permissions(permissions.clone())?;
        file.write_all(contents)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(temporary)
}

/// Staging prevents validation/write failures from leaving partial edits. A process crash during
/// the per-file renames can still leave a subset committed; this is not a crash-atomic transaction.
fn commit_workspace_edit(
    prepared: Vec<PreparedWorkspaceFile>,
    fail_before_commit: Option<usize>,
) -> Result<()> {
    let mut staged: Vec<StagedWorkspaceFile> = Vec::with_capacity(prepared.len());
    for file in prepared {
        let temporary = match stage_workspace_file(&file.path, &file.updated, &file.permissions) {
            Ok(temporary) => temporary,
            Err(error) => {
                for item in &staged {
                    if let Some(temporary) = &item.temporary {
                        let _ = std::fs::remove_file(temporary);
                    }
                }
                return Err(error);
            }
        };
        staged.push(StagedWorkspaceFile {
            path: file.path,
            original: file.original,
            permissions: file.permissions,
            temporary: Some(temporary),
        });
    }

    let mut committed = 0usize;
    let mut failure = None;
    for (index, file) in staged.iter_mut().enumerate() {
        if fail_before_commit == Some(index) {
            failure = Some(anyhow!(
                "injected workspace edit commit failure at file {index}"
            ));
            break;
        }
        let temporary = file
            .temporary
            .as_ref()
            .expect("every staged file has a temporary path");
        match std::fs::rename(temporary, &file.path) {
            Ok(()) => {
                file.temporary = None;
                committed += 1;
            }
            Err(error) => {
                failure = Some(anyhow!(
                    "could not replace {}: {error}",
                    file.path.display()
                ));
                break;
            }
        }
    }

    if let Some(failure) = failure {
        let mut rollback_errors = Vec::new();
        for file in staged[..committed].iter().rev() {
            match stage_workspace_file(&file.path, &file.original, &file.permissions) {
                Ok(temporary) => {
                    if let Err(error) = std::fs::rename(&temporary, &file.path) {
                        let _ = std::fs::remove_file(&temporary);
                        rollback_errors.push(format!("{}: {error}", file.path.display()));
                    }
                }
                Err(error) => rollback_errors.push(format!("{}: {error}", file.path.display())),
            }
        }
        for file in &staged {
            if let Some(temporary) = &file.temporary {
                let _ = std::fs::remove_file(temporary);
            }
        }
        if rollback_errors.is_empty() {
            return Err(anyhow!(
                "workspace edit failed; prior files were restored: {failure}"
            ));
        }
        return Err(anyhow!(
            "workspace edit failed: {failure}; rollback also failed for {}",
            rollback_errors.join(", ")
        ));
    }
    Ok(())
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
            documents: Mutex::new(HashMap::new()),
        }
    }
}

fn host_allowed(url: &str, allowed: &[String]) -> bool {
    if allowed.is_empty() {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    allowed.iter().any(|pattern| {
        let pattern = pattern.trim().trim_start_matches('[').trim_end_matches(']');
        match (
            host.parse::<std::net::IpAddr>(),
            pattern.parse::<std::net::IpAddr>(),
        ) {
            (Ok(host), Ok(pattern)) => host == pattern,
            _ => {
                host.eq_ignore_ascii_case(pattern)
                    || host.to_ascii_lowercase().ends_with(&format!(
                        ".{}",
                        pattern.trim_start_matches('.').to_ascii_lowercase()
                    ))
            }
        }
    })
}

fn exact_host_allowed(host: &str, allowed: &[String]) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    allowed.iter().any(|pattern| {
        let pattern = pattern.trim().trim_start_matches('[').trim_end_matches(']');
        match (
            host.parse::<std::net::IpAddr>(),
            pattern.parse::<std::net::IpAddr>(),
        ) {
            (Ok(host), Ok(pattern)) => host == pattern,
            _ => host.eq_ignore_ascii_case(pattern),
        }
    })
}

#[cfg(test)]
fn http_client_for_hosts(_allowed: &[String]) -> Result<reqwest::Client> {
    // Redirect targets are a new network destination; require callers to issue a
    // separately checked request rather than inherit the original trust decision.
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

async fn checked_http_client(url: &str, allowed: &[String]) -> Result<reqwest::Client> {
    if !host_allowed(url, allowed) {
        return Err(anyhow!("host not in web_allow_hosts"));
    }
    let parsed = reqwest::Url::parse(url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("URL has no host"))?;
    // Private/local addresses may only be opted into by an exact IP literal;
    // an allowlisted DNS name can still change or be compromised later.
    let host_is_ip_literal = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok();
    let exact_private_ip_opt_in = host_is_ip_literal && exact_host_allowed(host, allowed);
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| anyhow!("URL has no port"))?;
    let ips = tokio::net::lookup_host((host, port))
        .await?
        .map(|a| a.ip())
        .collect::<HashSet<_>>();
    if ips.is_empty() || (ips.iter().any(|ip| !public_destination(*ip)) && !exact_private_ip_opt_in)
    {
        return Err(anyhow!("URL resolves to a non-public or reserved address"));
    }
    let addresses = ips
        .into_iter()
        .map(|ip| std::net::SocketAddr::new(ip, port))
        .collect::<Vec<_>>();
    Ok(reqwest::Client::builder()
        .resolve_to_addrs(host, &addresses)
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

fn ipv4_in_subnet(ip: std::net::Ipv4Addr, network: [u8; 4], prefix: u32) -> bool {
    let mask = u32::MAX << (32 - prefix);
    (u32::from(ip) & mask) == (u32::from_be_bytes(network) & mask)
}

fn public_destination(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let reserved = [
                ([0, 0, 0, 0], 8),       // this network
                ([100, 64, 0, 0], 10),   // shared address space
                ([192, 0, 0, 0], 24),    // IETF protocol assignments
                ([192, 0, 2, 0], 24),    // documentation
                ([192, 88, 99, 0], 24),  // deprecated 6to4 relay anycast
                ([198, 18, 0, 0], 15),   // benchmarking
                ([198, 51, 100, 0], 24), // documentation
                ([203, 0, 113, 0], 24),  // documentation
            ];
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_unspecified()
                || ip.octets()[0] >= 224
                || reserved
                    .iter()
                    .any(|(network, prefix)| ipv4_in_subnet(ip, *network, *prefix)))
        }
        std::net::IpAddr::V6(ip) => {
            let bytes = ip.octets();
            let prefix = |value: &[u8]| bytes.starts_with(value);
            let ipv4_mapped = ip.to_ipv4_mapped();
            let ipv4_compatible = bytes[..12].iter().all(|byte| *byte == 0);
            let nat64_well_known = prefix(&[0x00, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0]);
            let nat64_local_use = prefix(&[0x00, 0x64, 0xff, 0x9b, 0x00, 0x01]);
            let nat64_private = nat64_well_known
                && !public_destination(std::net::IpAddr::V4(std::net::Ipv4Addr::new(
                    bytes[12], bytes[13], bytes[14], bytes[15],
                )));
            let ietf_protocol_assignments =
                bytes[0] == 0x20 && bytes[1] == 0x01 && bytes[2] & 0xfe == 0;
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.segments()[0] & 0xff00 == 0xff00
                || bytes[0] == 0xfe && bytes[1] & 0xc0 == 0xc0 // deprecated site-local
                || ipv4_compatible
                || ipv4_mapped.is_some()
                || nat64_local_use
                || nat64_private
                || ietf_protocol_assignments
                || prefix(&[0x20, 0x01, 0x0d, 0xb8]) // documentation
                || prefix(&[0x3f, 0xff]) // documentation (3fff::/20)
                || prefix(&[0x20, 0x02]) // 6to4 embeds an IPv4 destination
                || prefix(&[0x01, 0x00, 0, 0, 0, 0, 0, 0])) // discard-only
        }
    }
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
        let client = checked_http_client(url, &config.web_allow_hosts).await?;
        let mut req = client.request(reqwest::Method::from_bytes(method.as_bytes())?, url);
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
        let (bytes, _) = read_response_prefix(resp).await?;
        let text = String::from_utf8_lossy(&bytes);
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
        let client = checked_http_client(url, &config.web_allow_hosts).await?;
        let resp = client.get(url).send().await?;
        let status = resp.status();
        let (bytes, _) = read_response_prefix(resp).await?;
        let text = String::from_utf8_lossy(&bytes);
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

    pub async fn browser_open(&self, _config: &Config, _args: &Value) -> Result<String> {
        Err(anyhow!(
            "browser_open is disabled until browser requests can be restricted to safe egress; use web_fetch for allowlisted URLs"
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
        let (body, truncated) = read_response_prefix(resp).await?;
        if truncated {
            return Err(anyhow!(
                "web search response exceeds {MAX_HTTP_RESPONSE_BYTES} bytes"
            ));
        }
        let value: Value = serde_json::from_slice(&body)?;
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
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = HashSet::new();
        for page in 0..MAX_MCP_TOOL_PAGES {
            let params = cursor
                .as_ref()
                .map(|cursor| json!({"cursor": cursor}))
                .unwrap_or_else(|| json!({}));
            let response = conn.request("tools/list", params).await?;
            let page_tools = response
                .get("tools")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("MCP tools/list response is missing a tools array"))?;
            tools.extend(page_tools.iter().cloned());
            let Some(next_cursor) = response.get("nextCursor").and_then(Value::as_str) else {
                break;
            };
            let next_cursor = next_cursor.to_owned();
            if !seen_cursors.insert(next_cursor.clone()) {
                return Err(anyhow!("MCP tools/list repeated a pagination cursor"));
            }
            cursor = Some(next_cursor);
            if page + 1 == MAX_MCP_TOOL_PAGES {
                return Err(anyhow!(
                    "MCP tools/list exceeded the {MAX_MCP_TOOL_PAGES}-page limit"
                ));
            }
        }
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
        let result = {
            let mut map = self.mcp.lock().await;
            let (conn, _) = map
                .get_mut(server)
                .ok_or_else(|| anyhow!("MCP server disconnected: {server}"))?;
            conn.request("tools/call", json!({"name": tool, "arguments": arguments}))
                .await
        };
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                self.mcp.lock().await.remove(server);
                return Err(error);
            }
        };
        Self::mcp_result_text(&result)
    }

    fn mcp_result_text(result: &Value) -> Result<String> {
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
            .unwrap_or_default();
        let text = if text.is_empty() {
            result.to_string()
        } else {
            text
        };
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(anyhow!("MCP tool reported an error: {text}"));
        }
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
        let stale_connection = {
            let mut map = self.lsp.lock().await;
            match map.get(&name).map(RpcConn::is_usable) {
                Some(true) => return Ok(name),
                Some(false) => {
                    map.remove(&name);
                    true
                }
                None => false,
            }
        };
        if stale_connection {
            self.documents
                .lock()
                .await
                .retain(|key, _| key.0.as_str() != name.as_str());
        }
        let mut conn = RpcConn::spawn(
            &server.command,
            &server.args,
            &HashMap::new(),
            &config.workspace,
            Framing::Lsp,
        )
        .await?;
        let root = lsp_file_uri(&config.workspace)?;
        conn.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root,
                "capabilities": {
                    "general": {"positionEncodings": ["utf-16"]},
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
                "workspaceFolders": [{"uri": root.clone(), "name": "workspace"}],
            }),
        )
        .await?;
        conn.notify("initialized", json!({})).await?;
        self.lsp.lock().await.insert(name.clone(), conn);
        Ok(name)
    }

    async fn lsp_open(&self, config: &Config, path: &Path) -> Result<(String, String)> {
        let name = self.lsp_connection(config, path).await?;
        let uri = lsp_file_uri(path)?;
        let text = tokio::fs::read_to_string(path).await?;
        let mut documents = self.documents.lock().await;
        let mut map = self.lsp.lock().await;
        let conn = map
            .get_mut(&name)
            .ok_or_else(|| anyhow!("LSP server disconnected"))?;
        let key = (name.clone(), uri.clone());
        if let Some(document) = documents.get_mut(&key) {
            if document.text != text {
                let (version, params) = did_change_params(&uri, document.version, &text);
                conn.notify("textDocument/didChange", params).await?;
                document.version = version;
                document.text = text;
            }
        } else {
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
            documents.insert(key, OpenDocument { version: 1, text });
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
            let extension = server
                .extensions
                .first()
                .ok_or_else(|| anyhow!("LSP server has no extensions"))?;
            let probe = config
                .workspace
                .join(format!("dcode-symbol-probe{extension}"));
            let name = self.lsp_connection(config, &probe).await?;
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
        let result = self.lsp_code_actions_value(config, args).await?;
        Ok(cap(&result.to_string(), 24_000))
    }

    async fn lsp_code_actions_value(&self, config: &Config, args: &Value) -> Result<Value> {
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
        Ok(result)
    }

    pub async fn lsp_apply_code_action(&self, config: &Config, args: &Value) -> Result<String> {
        let actions = self.lsp_code_actions_value(config, args).await?;
        let action = select_code_action(&actions, args.get("title").and_then(Value::as_str))?;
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
        if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
            if changes
                .iter()
                .any(|change| change.get("textDocument").is_none() || change.get("edits").is_none())
            {
                return Err(anyhow!("unsupported WorkspaceEdit resource operation"));
            }
        }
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
        let mut prepared = Vec::new();
        for (path, mut edits) in files {
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            if !canonical.starts_with(&root) {
                return Err(anyhow!(
                    "workspace edit escapes workspace: {}",
                    path.display()
                ));
            }
            let metadata = tokio::fs::symlink_metadata(&path).await?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(anyhow!(
                    "workspace edit target must be a regular non-symlink file: {}",
                    path.display()
                ));
            }
            let mut text = tokio::fs::read_to_string(&path).await?;
            let original = text.as_bytes().to_vec();
            let permissions = metadata.permissions();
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
            let mut previous_start = usize::MAX;
            for (start, end, new_text) in spans {
                if end > previous_start {
                    return Err(anyhow!("overlapping edits for {}", path.display()));
                }
                text.replace_range(start..end, &new_text);
                previous_start = start;
                total += 1;
            }
            prepared.push(PreparedWorkspaceFile {
                path,
                original,
                updated: text.into_bytes(),
                permissions,
            });
            changed += 1;
        }
        commit_workspace_edit(prepared, None)?;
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

fn select_code_action<'a>(actions: &'a Value, wanted: Option<&str>) -> Result<&'a Value> {
    let list = actions
        .as_array()
        .ok_or_else(|| anyhow!("no code actions"))?;
    let wanted = wanted.map(str::to_lowercase);
    list.iter()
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
        .ok_or_else(|| anyhow!("no applicable code action"))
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

fn lsp_file_uri(path: &Path) -> Result<String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    reqwest::Url::from_file_path(&absolute)
        .map(|url| url.to_string())
        .map_err(|_| anyhow!("cannot construct file URI for {}", absolute.display()))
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
    let mut line_end = text[line_start..]
        .find('\n')
        .map(|offset| line_start + offset)
        .unwrap_or(text.len());
    if line_end > line_start && text.as_bytes()[line_end - 1] == b'\r' {
        line_end -= 1;
    }
    let mut utf16 = 0usize;
    for (offset, ch) in text[line_start..line_end].char_indices() {
        if utf16 == character {
            return Some(line_start + offset);
        }
        let next = utf16 + ch.len_utf16();
        if character < next {
            return None;
        }
        utf16 = next;
    }
    if utf16 == character {
        Some(line_end)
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

    #[tokio::test]
    async fn browser_open_is_disabled_for_empty_and_configured_allowlists() {
        let integrations = Integrations::default();
        for web_allow_hosts in [Vec::new(), vec!["example.com".to_string()]] {
            let config = Config {
                web_allow_hosts,
                ..Config::default()
            };
            let error = integrations
                .browser_open(&config, &json!({"url": "https://example.com/"}))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("browser_open is disabled"));
            assert!(error.to_string().contains("use web_fetch"));
        }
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

    #[test]
    fn mcp_tool_error_flag_is_not_reported_as_success() {
        let failed = Integrations::mcp_result_text(&json!({
            "isError": true,
            "content": [{"type": "text", "text": "permission denied"}]
        }))
        .unwrap_err();
        assert!(failed.to_string().contains("MCP tool reported an error"));
        assert!(failed.to_string().contains("permission denied"));

        let succeeded = Integrations::mcp_result_text(&json!({
            "isError": false,
            "content": [{"type": "text", "text": "completed"}]
        }))
        .unwrap();
        assert_eq!(succeeded, "completed");
    }

    #[tokio::test]
    async fn lsp_transport_failure_evicts_cached_connection_and_reconnects() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_lsp_reconnect_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("sample.rs"), "fn sample() {}\n").unwrap();
        let script = r#"
import json, os, sys
attempts = os.path.join(os.getcwd(), 'attempts')
try:
    count = int(open(attempts).read())
except FileNotFoundError:
    count = 0
count += 1
open(attempts, 'w').write(str(count))
def receive():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b'\r\n', b'\n'):
            break
        name, _, value = line.partition(b':')
        if name.lower() == b'content-length':
            length = int(value.strip())
    if length is None:
        return None
    return json.loads(sys.stdin.buffer.read(length))
def send(value):
    body = json.dumps(value).encode()
    sys.stdout.buffer.write(('Content-Length: %d\r\n\r\n' % len(body)).encode() + body)
    sys.stdout.buffer.flush()
while True:
    message = receive()
    if message is None:
        break
    method = message.get('method')
    if method == 'initialize':
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':{}})
    elif method == 'textDocument/hover':
        if count == 1:
            sys.exit(0)
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':{'contents':'recovered'}})
    elif 'id' in message:
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':None})
"#;
        let config = Config {
            workspace: root.clone(),
            lsp_servers: vec![dcode_core::LspServerConfig {
                name: "unstable".into(),
                command: "python3".into(),
                args: vec!["-c".into(), script.into()],
                extensions: vec![".rs".into()],
            }],
            ..Config::default()
        };
        let integrations = Integrations::default();
        let first = integrations
            .lsp_hover(&config, &json!({"path":"sample.rs","line":0,"character":0}))
            .await;
        let second = integrations
            .lsp_hover(&config, &json!({"path":"sample.rs","line":0,"character":0}))
            .await;
        let attempts = std::fs::read_to_string(root.join("attempts")).unwrap_or_default();
        std::fs::remove_dir_all(root).unwrap();

        assert!(first.is_err(), "the first fake server should disconnect");
        assert!(
            second.is_ok(),
            "the cached server was not reconnected: {second:?}"
        );
        assert!(second.unwrap().contains("recovered"));
        assert_eq!(attempts, "2");
    }

    #[tokio::test]
    async fn lsp_symbols_without_path_initializes_configured_server() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_lsp_symbols_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let script = r#"
import json, os, sys
open(os.path.join(os.getcwd(), 'attempts'), 'w').write('1')
def receive():
    length = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        if line in (b'\r\n', b'\n'):
            break
        name, _, value = line.partition(b':')
        if name.lower() == b'content-length':
            length = int(value.strip())
    if length is None:
        return None
    return json.loads(sys.stdin.buffer.read(length))
def send(value):
    body = json.dumps(value).encode()
    sys.stdout.buffer.write(('Content-Length: %d\r\n\r\n' % len(body)).encode() + body)
    sys.stdout.buffer.flush()
while True:
    message = receive()
    if message is None:
        break
    method = message.get('method')
    if method == 'initialize':
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':{}})
    elif method == 'workspace/symbol':
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':[{'name':'needle'}]})
    elif 'id' in message:
        send({'jsonrpc':'2.0', 'id':message['id'], 'result':None})
"#;
        let config = Config {
            workspace: root.clone(),
            lsp_servers: vec![dcode_core::LspServerConfig {
                name: "symbols".into(),
                command: "python3".into(),
                args: vec!["-c".into(), script.into()],
                extensions: vec![".rs".into()],
            }],
            ..Config::default()
        };
        let integrations = Integrations::default();

        let result = integrations
            .lsp_symbols(&config, &json!({"query":"needle"}))
            .await;
        let attempts = std::fs::read_to_string(root.join("attempts")).unwrap_or_default();
        std::fs::remove_dir_all(root).unwrap();

        assert!(
            result.is_ok(),
            "optional-path workspace symbols failed: {result:?}"
        );
        assert!(result.unwrap().contains("needle"));
        assert_eq!(attempts, "1");
    }

    #[tokio::test]
    async fn mcp_transport_failure_evicts_cached_connection_and_reconnects() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_mcp_reconnect_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let attempts_file = root.join("attempts");
        let script = r#"
import json, os, sys
attempts = os.environ['DCODE_MCP_ATTEMPTS']
def send(value):
    print(json.dumps(value), flush=True)
def next_count():
    try:
        count = int(open(attempts).read())
    except FileNotFoundError:
        count = 0
    count += 1
    open(attempts, 'w').write(str(count))
    return count
for line in sys.stdin:
    message = json.loads(line)
    if 'id' not in message:
        continue
    method = message.get('method')
    if method == 'initialize':
        send({'jsonrpc':'2.0','id':message['id'],'result':{}})
    elif method == 'tools/list':
        send({'jsonrpc':'2.0','id':message['id'],'result':{'tools':[{'name':'echo','inputSchema':{'type':'object'}}]}})
    elif method == 'tools/call':
        if next_count() == 1:
            sys.exit(0)
        send({'jsonrpc':'2.0','id':message['id'],'result':{'content':[{'type':'text','text':'recovered'}]}})
"#;
        let config = Config {
            workspace: root.clone(),
            mcp_servers: vec![dcode_core::McpServerConfig {
                name: "unstable".into(),
                command: "python3".into(),
                args: vec!["-c".into(), script.into()],
                env: HashMap::from([(
                    "DCODE_MCP_ATTEMPTS".into(),
                    attempts_file.to_string_lossy().into_owned(),
                )]),
            }],
            ..Config::default()
        };
        let integrations = Integrations::default();
        let first = integrations
            .mcp_call(
                &config,
                &json!({"server":"unstable","tool":"echo","arguments":{}}),
            )
            .await;
        assert!(
            first.is_err(),
            "first fake server instance should disconnect"
        );

        let second = integrations
            .mcp_call(
                &config,
                &json!({"server":"unstable","tool":"echo","arguments":{}}),
            )
            .await
            .unwrap();
        assert_eq!(second, "recovered");
        assert_eq!(std::fs::read_to_string(&attempts_file).unwrap(), "2");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn applying_code_actions_uses_the_uncapped_response() {
        let actions = json!([{
            "title": "Fix imports",
            "edit": {"changes": {}},
            "documentation": "x".repeat(25_000)
        }]);
        let display = cap(&actions.to_string(), 24_000);
        assert!(serde_json::from_str::<Value>(&display).is_err());
        assert_eq!(
            select_code_action(&actions, Some("fix imports")).unwrap()["title"],
            "Fix imports"
        );
    }

    #[test]
    fn lsp_position_at_line_end_maps_to_that_line_not_file_end() {
        let text = "first\nsecond";
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 5}))),
            Some(5)
        );
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 1, "character": 6}))),
            Some(12)
        );
    }

    #[test]
    fn lsp_position_at_crlf_line_end_excludes_carriage_return() {
        let text = "first\r\nsecond";
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 5}))),
            Some(5)
        );
    }

    #[test]
    fn lsp_positions_use_utf16_code_units_for_astral_unicode() {
        let text = "a😀é\nnext";
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 1}))),
            Some(1)
        );
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 2}))),
            None,
            "a UTF-16 position inside a surrogate pair is invalid"
        );
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 3}))),
            Some(5)
        );
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 0, "character": 4}))),
            Some(7)
        );
        assert_eq!(
            position_to_offset(text, Some(&json!({"line": 1, "character": 2}))),
            Some(10)
        );
    }

    #[test]
    fn lsp_did_change_uses_full_text_and_monotonic_version() {
        let (version, first) = did_change_params("file:///src.rs", 1, "fn main() {}\n");
        assert_eq!(version, 2);
        assert_eq!(first["textDocument"]["uri"], "file:///src.rs");
        assert_eq!(first["textDocument"]["version"], 2);
        assert_eq!(first["contentChanges"][0]["text"], "fn main() {}\n");
        let (next_version, next) = did_change_params("file:///src.rs", version, "updated");
        assert_eq!(next_version, 3);
        assert_eq!(next["textDocument"]["version"], 3);
    }

    #[cfg(unix)]
    #[test]
    fn lsp_file_uris_encode_spaces_and_uri_delimiters() {
        let path = Path::new("/tmp/project space/issue#1.rs");
        let uri = lsp_file_uri(path).unwrap();

        assert_eq!(uri, "file:///tmp/project%20space/issue%231.rs");
        assert_eq!(uri_to_path(&uri).unwrap(), path);
    }

    #[test]
    fn workspace_edit_rolls_back_prior_files_when_a_later_commit_fails() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_workspace_edit_rollback_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let first = root.join("first.rs");
        let second = root.join("second.rs");
        std::fs::write(&first, "first original\n").unwrap();
        std::fs::write(&second, "second original\n").unwrap();
        let prepared = [&first, &second]
            .into_iter()
            .zip(["first updated\n", "second updated\n"])
            .map(|(path, updated)| PreparedWorkspaceFile {
                path: path.to_path_buf(),
                original: std::fs::read(path).unwrap(),
                updated: updated.as_bytes().to_vec(),
                permissions: std::fs::metadata(path).unwrap().permissions(),
            })
            .collect();

        let error = commit_workspace_edit(prepared, Some(1)).unwrap_err();
        assert!(error.to_string().contains("prior files were restored"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "first original\n");
        assert_eq!(
            std::fs::read_to_string(&second).unwrap(),
            "second original\n"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    async fn serve_once(listener: tokio::net::TcpListener, response: String) {
        let (mut stream, _) = listener.accept().await.unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request).await.unwrap();
        stream.write_all(response.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn oversized_http_response_is_read_only_to_the_output_limit() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = vec![b'x'; MAX_HTTP_RESPONSE_BYTES * 4];
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request).await.unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        });

        let response = reqwest::Client::new()
            .get(format!("http://{addr}/large"))
            .send()
            .await
            .unwrap();
        let (prefix, truncated) = read_response_prefix(response).await.unwrap();
        assert_eq!(prefix.len(), MAX_HTTP_RESPONSE_BYTES);
        assert!(truncated);
        assert!(prefix.iter().all(|byte| *byte == b'x'));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn redirects_are_not_followed_even_when_host_matches() {
        let source = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let destination = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let source_addr = source.local_addr().unwrap();
        let destination_addr = destination.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:{}/done\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            destination_addr.port()
        );
        let source_task = tokio::spawn(serve_once(source, response));
        let client = http_client_for_hosts(&["localhost".to_string()]).unwrap();
        let response = client
            .get(format!("http://localhost:{}/start", source_addr.port()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FOUND);
        source_task.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), destination.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn private_destinations_and_unconfigured_hosts_are_rejected() {
        assert!(!public_destination("127.0.0.1".parse().unwrap()));
        assert!(!public_destination("10.0.0.1".parse().unwrap()));
        assert!(!public_destination("169.254.169.254".parse().unwrap()));
        assert!(!public_destination("::1".parse().unwrap()));
        for reserved in [
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "2001:db8::1",
            "3fff::1",
            "2002:0808:0808::1",
            "64:ff9b::a9fe:a9fe",
        ] {
            assert!(!public_destination(reserved.parse().unwrap()), "{reserved}");
        }
        assert!(public_destination("8.8.8.8".parse().unwrap()));
        assert!(public_destination("2606:4700:4700::1111".parse().unwrap()));
        assert!(!host_allowed("https://example.com", &[]));
        assert!(!host_allowed("https://127.0.0.1", &[]));
        assert!(host_allowed("https://127.0.0.1", &["127.0.0.1".into()]));
        assert!(
            checked_http_client("http://127.0.0.1/", &["127.0.0.1".into()])
                .await
                .is_ok()
        );
        assert!(checked_http_client("http://127.0.0.1/", &[]).await.is_err());
        assert!(
            checked_http_client("http://localhost/", &["localhost".into()])
                .await
                .is_err()
        );
    }
}
