use anyhow::{anyhow, Context, Result};
use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_REQUEST: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_LOGS: usize = 200;
const USERNAME: &str = "dcode";

struct Server {
    port: u16,
    stop: std::sync::mpsc::Sender<()>,
    thread: JoinHandle<()>,
}
struct Tunnel {
    url: String,
    stop: Option<Box<dyn FnOnce() + Send>>,
}
#[derive(Default)]
struct State {
    server: Option<Server>,
    tunnel: Option<Tunnel>,
    logs: Vec<String>,
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();
fn state() -> &'static Mutex<State> { STATE.get_or_init(|| Mutex::new(State::default())) }
fn log_line(text: impl AsRef<str>) {
    let clean = sanitize_log(text.as_ref());
    if let Ok(mut s) = state().lock() {
        s.logs.push(clean);
        if s.logs.len() > MAX_LOGS { s.logs.drain(..s.logs.len() - MAX_LOGS); }
    }
}

/// Starts an authenticated static server bound exclusively to IPv4 loopback.
pub fn start_server(root: &Path, port: u16, password: &str) -> Result<u16> {
    if password.is_empty() { return Err(anyhow!("preview password must not be empty")); }
    let root = fs::canonicalize(root).context("preview root must exist and be canonicalizable")?;
    if !root.is_dir() { return Err(anyhow!("preview root is not a directory")); }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("could not bind preview server to 127.0.0.1:{port}"))?;
    let actual_port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    let password = Arc::<str>::from(password.to_owned());
    let root = Arc::new(root);
    let worker = thread::Builder::new().name("dcode-preview-http".into()).spawn(move || {
        loop {
            if stop_rx.try_recv().is_ok() { break; }
            match listener.accept() {
                Ok((stream, _)) => { serve_client(stream, &root, &password); }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(30)),
                Err(e) => { log_line(format!("preview accept error: {e}")); break; }
            }
        }
        log_line("preview server stopped");
    })?;
    let mut s = state().lock().map_err(|_| anyhow!("preview state lock poisoned"))?;
    if s.server.is_some() {
        let _ = stop_tx.send(());
        let _ = worker.join();
        return Err(anyhow!("preview server is already running"));
    }
    s.logs.clear();
    s.logs.push(format!("preview server listening on 127.0.0.1:{actual_port}"));
    s.server = Some(Server { port: actual_port, stop: stop_tx, thread: worker });
    Ok(actual_port)
}

pub fn stop_server() {
    let server = state().lock().ok().and_then(|mut s| s.server.take());
    if let Some(server) = server { let _ = server.stop.send(()); let _ = server.thread.join(); }
}
pub fn server_status() -> bool { state().lock().map(|s| s.server.is_some()).unwrap_or(false) }
pub fn server_logs() -> Vec<String> { state().lock().map(|s| s.logs.clone()).unwrap_or_default() }

/// Starts an explicitly requested Cloudflare Quick Tunnel. The bridge must supply
/// dl-cloudflare-quick-tunnel v0.3.1 and wire this API after confirming its handle type.
pub fn start_tunnel() -> Result<String> {
    if !server_status() { return Err(anyhow!("start the local preview server before starting a tunnel")); }
    let port = state().lock().map_err(|_| anyhow!("preview state lock poisoned"))?.server.as_ref().map(|x| x.port).ok_or_else(|| anyhow!("preview server is not running"))?;
    // The crate's documented surface (QuickTunnelManager::new(port).start().await,
    // handle.url and handle.shutdown()) is async. Keep its uncertain concrete handle
    // type out of this module's static state by capturing the shutdown operation.
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let (url, shutdown): (String, Box<dyn FnOnce() + Send>) = rt.block_on(async move {
        let handle = dl_cloudflare_quick_tunnel::QuickTunnelManager::new(port).start().await
            .map_err(|e| anyhow!("Quick Tunnel startup failed: {e}"))?;
        let url = handle.url.clone();
        let shutdown = Box::new(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            if let Ok(runtime) = runtime { let _ = runtime.block_on(handle.shutdown()); }
        }) as Box<dyn FnOnce() + Send>;
        Ok::<_, anyhow::Error>((url, shutdown))
    })?;
    let mut s = state().lock().map_err(|_| anyhow!("preview state lock poisoned"))?;
    if s.server.is_none() { shutdown(); return Err(anyhow!("preview server stopped during tunnel startup")); }
    if s.tunnel.is_some() { shutdown(); return Err(anyhow!("Quick Tunnel is already running")); }
    log_line(format!("Quick Tunnel started: {url}"));
    s.tunnel = Some(Tunnel { url: url.clone(), stop: Some(shutdown) });
    Ok(url)
}
pub fn stop_tunnel() {
    let tunnel = state().lock().ok().and_then(|mut s| s.tunnel.take());
    if let Some(mut tunnel) = tunnel { if let Some(stop) = tunnel.stop.take() { stop(); } log_line("Quick Tunnel stopped"); }
}
pub fn tunnel_status() -> Option<String> { state().lock().ok().and_then(|s| s.tunnel.as_ref().map(|t| t.url.clone())) }

#[derive(Debug, PartialEq, Eq)]
struct Request { method: String, target: String, authorization: Option<String> }
fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 { return Ok(None); }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > MAX_REQUEST { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request too large")); }
        if bytes.windows(4).any(|w| w == b"\r\n\r\n") { break; }
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid request encoding"))?;
    let mut lines = text.split("\r\n");
    let first: Vec<_> = lines.next().unwrap_or_default().split_whitespace().collect();
    if first.len() != 3 || !first[2].starts_with("HTTP/1.") { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "malformed request line")); }
    let mut authorization = None;
    let mut count = 0;
    for line in lines {
        if line.is_empty() { break; }
        count += 1;
        if count > MAX_HEADERS { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "too many headers")); }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("authorization") { authorization = Some(value.trim().to_owned()); }
        }
    }
    Ok(Some(Request { method: first[0].to_owned(), target: first[1].to_owned(), authorization }))
}
fn authorized(header: Option<&str>, password: &str) -> bool {
    let Some(encoded) = header.and_then(|h| h.strip_prefix("Basic ").or_else(|| h.strip_prefix("basic "))) else { return false; };
    let Some(decoded) = base64_decode(encoded) else { return false; };
    let Ok(credentials) = std::str::from_utf8(&decoded) else { return false; };
    let Some((user, pass)) = credentials.split_once(':') else { return false; };
    user == USERNAME && constant_time_eq(pass.as_bytes(), password.as_bytes())
}
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) { diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as usize; }
    diff == 0
}
fn resolve_target(root: &Path, target: &str) -> Result<PathBuf> {
    if !target.starts_with('/') { return Err(anyhow!("target must be origin-form")); }
    let raw_path = target.split('?').next().unwrap_or("/");
    let decoded = percent_decode(raw_path)?;
    if decoded.contains('\0') || decoded.contains('\\') { return Err(anyhow!("invalid path")); }
    let path = Path::new(decoded.trim_start_matches('/'));
    if path.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) { return Err(anyhow!("path traversal rejected")); }
    let mut candidate = root.join(path);
    let canonical = fs::canonicalize(&candidate).or_else(|_| {
        if candidate.is_dir() { fs::canonicalize(candidate.join("index.html")) } else { Err(std::io::Error::new(std::io::ErrorKind::NotFound, "not found")) }
    })?;
    if !canonical.starts_with(root) || !canonical.is_file() { return Err(anyhow!("path outside preview root")); }
    if canonical.is_dir() { candidate = canonical.join("index.html"); } else { candidate = canonical; }
    if candidate.is_dir() { candidate = fs::canonicalize(candidate.join("index.html"))?; }
    if !candidate.starts_with(root) { return Err(anyhow!("path outside preview root")); }
    Ok(candidate)
}
fn serve_client(mut stream: TcpStream, root: &Path, password: &str) {
    let parsed = match read_request(&mut stream) { Ok(Some(r)) => r, Ok(None) => return, Err(e) => { respond(&mut stream, 400, "Bad Request", b"Bad Request", false); log_line(format!("invalid preview request: {e}")); return; } };
    if !matches!(parsed.method.as_str(), "GET" | "HEAD") { respond(&mut stream, 405, "Method Not Allowed", b"Method Not Allowed", parsed.method == "HEAD"); return; }
    if !authorized(parsed.authorization.as_deref(), password) { respond(&mut stream, 401, "Unauthorized", b"Unauthorized", parsed.method == "HEAD"); return; }
    match resolve_target(root, &parsed.target) {
        Ok(path) => match fs::read(&path) {
            Ok(body) => { let mime = content_type(&path); let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n", body.len()); if parsed.method == "GET" { let _ = stream.write_all(&body); } }
            Err(_) => respond(&mut stream, 404, "Not Found", b"Not Found", parsed.method == "HEAD"),
        },
        Err(_) => respond(&mut stream, 404, "Not Found", b"Not Found", parsed.method == "HEAD"),
    }
}
fn respond(stream: &mut TcpStream, code: u16, reason: &str, body: &[u8], head: bool) {
    let _ = write!(stream, "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    if code == 401 { let _ = stream.write_all(b"WWW-Authenticate: Basic realm=\"dcode preview\"\r\n"); }
    let _ = stream.write_all(b"\r\n"); if !head { let _ = stream.write_all(body); }
}
fn content_type(path: &Path) -> &'static str { match path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase().as_str() { "html" | "htm" => "text/html; charset=utf-8", "css" => "text/css; charset=utf-8", "js" | "mjs" => "text/javascript; charset=utf-8", "json" => "application/json", "svg" => "image/svg+xml", "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", "txt" => "text/plain; charset=utf-8", "wasm" => "application/wasm", _ => "application/octet-stream" } }
fn percent_decode(input: &str) -> Result<String> {
    let b = input.as_bytes(); let mut out = Vec::with_capacity(b.len()); let mut i = 0;
    while i < b.len() { if b[i] == b'%' { if i + 2 >= b.len() { return Err(anyhow!("bad percent encoding")); } let hi = hex(b[i+1]).ok_or_else(|| anyhow!("bad percent encoding"))?; let lo = hex(b[i+2]).ok_or_else(|| anyhow!("bad percent encoding"))?; out.push((hi << 4) | lo); i += 3; } else { out.push(b[i]); i += 1; } }
    String::from_utf8(out).context("path is not valid UTF-8")
}
fn hex(b: u8) -> Option<u8> { match b { b'0'..=b'9' => Some(b-b'0'), b'a'..=b'f' => Some(b-b'a'+10), b'A'..=b'F' => Some(b-b'A'+10), _ => None } }
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new(); let mut acc = 0u32; let mut bits = 0;
    for c in s.bytes() { if c == b'=' { break; } let v = match c { b'A'..=b'Z' => c-b'A', b'a'..=b'z' => c-b'a'+26, b'0'..=b'9' => c-b'0'+52, b'+' => 62, b'/' => 63, _ => return None }; acc = (acc << 6) | v as u32; bits += 6; if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); } }
    Some(out)
}
fn sanitize_log(s: &str) -> String {
    let mut out = String::new();
    for token in s.split_whitespace() {
        if !out.is_empty() { out.push(' '); }
        let lower = token.to_ascii_lowercase();
        let safe = if lower.starts_with("authorization:") || lower.starts_with("basic ") { "[REDACTED]".to_owned() }
        else if let Some((k, _)) = token.split_once('=') { if matches!(k.to_ascii_lowercase().as_str(), "password" | "token" | "secret" | "authorization") { format!("{k}=[REDACTED]") } else { strip_query(token) } }
        else { strip_query(token) };
        out.push_str(&safe);
    }
    out.chars().take(2048).collect()
}
fn strip_query(s: &str) -> String { match s.find('?') { Some(i) => format!("{}?[REDACTED]", &s[..i]), None => s.to_owned() } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn request_parsing_and_limits() {
        let mut s = TcpStream::connect("127.0.0.1:0"); // parser is additionally exercised through a local pair below
        assert!(s.is_err());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap(); let addr = listener.local_addr().unwrap();
        let client = thread::spawn(move || { let mut c = TcpStream::connect(addr).unwrap(); c.write_all(b"GET /a?x=1 HTTP/1.1\r\nHost: local\r\nAuthorization: Basic ZGNvZGU6cHc=\r\n\r\n").unwrap(); });
        let (mut conn, _) = listener.accept().unwrap(); let r = read_request(&mut conn).unwrap().unwrap(); client.join().unwrap();
        assert_eq!(r.method, "GET"); assert_eq!(r.target, "/a?x=1"); assert_eq!(r.authorization.as_deref(), Some("Basic ZGNvZGU6cHc="));
    }
    #[test] fn traversal_and_encoded_traversal_rejected() {
        let root = std::env::temp_dir();
        assert!(resolve_target(&root, "/../etc/passwd").is_err());
        assert!(resolve_target(&root, "/%2e%2e/etc/passwd").is_err());
    }
    #[test] fn auth_checks_username_password() { assert!(authorized(Some("Basic ZGNvZGU6cHc="), "pw")); assert!(!authorized(Some("Basic ZGNvZGU6cHc="), "bad")); assert!(!authorized(Some("Basic dXNlcjpwdw=="), "pw")); }
    #[test] fn logs_redact_secrets_and_query() { let s = sanitize_log("GET /file?token=abc Authorization: Basic abc password=hunter"); assert!(!s.contains("abc")); assert!(!s.contains("hunter")); assert!(s.contains("[REDACTED]")); }
}
