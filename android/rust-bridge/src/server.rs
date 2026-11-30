//! Dcode's small, localhost-only HTTP API and explicit Cloudflare Quick Tunnel.
//! This is a fresh implementation; it intentionally exposes only a tested subset
//! of the behavior users need rather than cloning another product's server.

use crate::server_auth::{ServerAuth, SessionGrant};
use anyhow::{anyhow, Context, Result};
use axum::extract::{Path, State};
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dl_cloudflare_quick_tunnel::QuickTunnelManager;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::runtime::Builder;
use tokio::sync::oneshot;

const DEFAULT_PORT: u16 = 4096;
const MAX_LOGS: usize = 200;
const MAX_SESSION_FILES: usize = 200;
const MAX_SESSION_FILE_BYTES: u64 = 2 * 1024 * 1024;
const PAIR_TTL_SECONDS: u64 = 300;
const SESSION_TTL_SECONDS: u64 = 30 * 24 * 60 * 60;

#[derive(Clone)]
struct ApiState {
    workspace: Arc<PathBuf>,
    port: u16,
    auth: Arc<ServerAuth>,
    logs: Arc<Mutex<Vec<String>>>,
}

struct ServerHandle {
    port: u16,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    auth: Arc<ServerAuth>,
}

struct TunnelHandle {
    url: String,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct ManagerState {
    server: Option<ServerHandle>,
    tunnel: Option<TunnelHandle>,
    logs: Arc<Mutex<Vec<String>>>,
}

static MANAGER: OnceLock<Mutex<ManagerState>> = OnceLock::new();

fn manager() -> &'static Mutex<ManagerState> {
    MANAGER.get_or_init(|| Mutex::new(ManagerState::default()))
}

fn append_log(logs: &Arc<Mutex<Vec<String>>>, message: &str) {
    let clean = redact_log(message);
    if let Ok(mut entries) = logs.lock() {
        entries.push(clean);
        if entries.len() > MAX_LOGS {
            let excess = entries.len() - MAX_LOGS;
            entries.drain(..excess);
        }
    }
}

fn log_line(message: &str) {
    let logs = manager().lock().ok().map(|s| s.logs.clone());
    if let Some(logs) = logs {
        append_log(&logs, message);
    }
}

fn redact_log(message: &str) -> String {
    let mut output = Vec::new();
    let mut hide_next = false;
    for part in message.split_whitespace() {
        if hide_next {
            output.push("[REDACTED]".to_owned());
            hide_next = false;
            continue;
        }
        let lower = part.to_ascii_lowercase();
        if lower == "authorization:" || lower == "authorization" {
            output.push("Authorization: [REDACTED]".to_owned());
            hide_next = lower == "authorization";
            continue;
        }
        if lower == "basic" || lower == "bearer" {
            output.push("[REDACTED]".to_owned());
            hide_next = true;
            continue;
        }
        if let Some((key, _)) = part.split_once('=') {
            if matches!(
                key.to_ascii_lowercase().as_str(),
                "password" | "token" | "secret" | "authorization"
            ) {
                output.push(format!("{key}=[REDACTED]"));
                continue;
            }
        }
        if let Some(index) = part.find('?') {
            output.push(format!("{}?[REDACTED]", &part[..index]));
        } else {
            output.push(part.to_owned());
        }
    }
    output.join(" ").chars().take(2048).collect()
}

/// Start the Dcode HTTP API on loopback only. If the requested port is busy,
/// use an OS-assigned free port; the actual port is returned to the UI.
pub fn start_server(
    workspace: &FsPath,
    requested_port: u16,
    password: Option<&str>,
) -> Result<u16> {
    start_server_with_hook(workspace, requested_port, password, None)
}

fn start_server_with_hook(
    workspace: &FsPath,
    requested_port: u16,
    password: Option<&str>,
    startup_hook: Option<fn() -> Result<()>>,
) -> Result<u16> {
    if manager()
        .lock()
        .map_err(|_| anyhow!("server state lock poisoned"))?
        .server
        .is_some()
    {
        return Err(anyhow!("Dcode server is already running"));
    }
    let workspace = fs::canonicalize(workspace).context("workspace must exist")?;
    if !workspace.is_dir() {
        return Err(anyhow!("workspace is not a directory"));
    }
    let desired = if requested_port == 0 {
        DEFAULT_PORT
    } else {
        requested_port
    };
    let listener = match StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, desired))) {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            StdTcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
                .context("default server port is busy and no fallback port is available")?
        }
        Err(error) => return Err(error).context("could not bind Dcode server to loopback"),
    };
    listener.set_nonblocking(true)?;
    let actual_port = listener.local_addr()?.port();
    let logs = manager()
        .lock()
        .map_err(|_| anyhow!("server state lock poisoned"))?
        .logs
        .clone();
    if let Ok(mut entries) = logs.lock() {
        entries.clear();
    }

    let auth = Arc::new(ServerAuth::new(password));
    let api_state = ApiState {
        workspace: Arc::new(workspace),
        port: actual_port,
        auth: auth.clone(),
        logs: logs.clone(),
    };
    let app = build_router(api_state);
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
    let worker = thread::Builder::new()
        .name("dcode-http-api".into())
        .spawn(move || {
            if let Some(hook) = startup_hook {
                if let Err(error) = hook() {
                    let _ =
                        ready_tx.send(Err(format!("server worker initialization failed: {error}")));
                    return;
                }
            }
            let runtime = match Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready_tx.send(Err(format!("server runtime failed: {error}")));
                    log_line(&format!("server runtime failed: {error}"));
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("server listener failed: {error}")));
                        log_line(&format!("server listener failed: {error}"));
                        return;
                    }
                };
                if ready_tx.send(Ok(())).is_err() {
                    return;
                }
                let result = axum::serve(listener, app)
                    .with_graceful_shutdown(async {
                        let _ = stop_rx.await;
                    })
                    .await;
                if let Err(error) = result {
                    log_line(&format!("server stopped after HTTP error: {error}"));
                }
            });
            log_line("server stopped");
        })?;

    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            let _ = worker.join();
            return Err(anyhow!(error));
        }
        Err(error) => {
            let _ = worker.join();
            return Err(anyhow!(
                "Dcode server worker exited before becoming ready: {error}"
            ));
        }
    }

    let mut server = Some(ServerHandle {
        port: actual_port,
        stop: Some(stop_tx),
        thread: Some(worker),
        auth,
    });
    let conflict = {
        let mut state = manager()
            .lock()
            .map_err(|_| anyhow!("server state lock poisoned"))?;
        if state.server.is_some() {
            true
        } else {
            state.server = server.take();
            false
        }
    };
    if conflict {
        if let Some(mut abandoned) = server.take() {
            if let Some(stop) = abandoned.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = abandoned.thread.take() {
                let _ = thread.join();
            }
        }
        return Err(anyhow!("Dcode server was started concurrently"));
    }
    log_line(&format!(
        "server listening on 127.0.0.1:{actual_port}; authentication required"
    ));
    Ok(actual_port)
}

pub fn stop_server() {
    stop_tunnel();
    let server = manager()
        .lock()
        .ok()
        .and_then(|mut state| state.server.take());
    if let Some(mut server) = server {
        if let Some(stop) = server.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = server.thread.take() {
            let _ = worker.join();
        }
        log_line("server stopped by user");
    }
}

pub fn server_status_json() -> String {
    let status = manager().lock().map(|state| {
        match state.server.as_ref() {
            Some(server) => json!({"running": true, "host": "127.0.0.1", "port": server.port, "auth_required": true, "tunnel_url": state.tunnel.as_ref().map(|t| t.url.clone())}),
            None => json!({"running": false, "host": "127.0.0.1", "port": null, "auth_required": true, "tunnel_url": state.tunnel.as_ref().map(|t| t.url.clone())}),
        }
    }).unwrap_or_else(|_| json!({"running": false, "error": "server state unavailable"}));
    status.to_string()
}

pub fn server_logs_json() -> String {
    let logs = manager()
        .lock()
        .ok()
        .map(|state| state.logs.clone())
        .and_then(|logs| logs.lock().ok().map(|entries| entries.clone()))
        .unwrap_or_default();
    json!({"logs": logs}).to_string()
}

pub fn set_server_password(password: Option<&str>) -> Result<()> {
    let auth = manager()
        .lock()
        .map_err(|_| anyhow!("server state lock poisoned"))?
        .server
        .as_ref()
        .map(|server| server.auth.clone())
        .ok_or_else(|| anyhow!("Dcode server is not running"))?;
    auth.set_password(password);
    log_line("server password changed; existing sessions and pair codes revoked");
    Ok(())
}

fn ensure_tunnel_password(auth: &ServerAuth) -> Result<()> {
    if !auth.permits_public_tunnel() {
        return Err(anyhow!(
            "Change the default/short password before starting a public tunnel"
        ));
    }
    Ok(())
}

pub fn start_tunnel() -> Result<String> {
    let (port, auth) = {
        let state = manager()
            .lock()
            .map_err(|_| anyhow!("server state lock poisoned"))?;
        if state.tunnel.is_some() {
            return Err(anyhow!("Quick Tunnel is already running"));
        }
        let server = state
            .server
            .as_ref()
            .ok_or_else(|| anyhow!("start the Dcode server before starting a tunnel"))?;
        (server.port, server.auth.clone())
    };

    ensure_tunnel_password(&auth)?;

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<String, String>>(1);
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let worker = thread::Builder::new()
        .name("dcode-cloudflare-tunnel".into())
        .spawn(move || {
            let runtime = match Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ready_tx.send(Err(format!("could not start tunnel runtime: {error}")));
                    return;
                }
            };
            runtime.block_on(async move {
                match QuickTunnelManager::new(port)
                    .with_ha_connections(1)
                    .start()
                    .await
                {
                    Ok(handle) => {
                        let url = handle.url.clone();
                        if ready_tx.send(Ok(url)).is_ok() {
                            let _ = stop_rx.await;
                        }
                        if let Err(error) = handle.shutdown().await {
                            log_line(&format!("tunnel shutdown returned an error: {error}"));
                        }
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("Quick Tunnel startup failed: {error}")));
                    }
                }
            });
        })?;

    let url = match ready_rx.recv_timeout(Duration::from_secs(45)) {
        Ok(Ok(url)) => url,
        Ok(Err(error)) => {
            let _ = worker.join();
            return Err(anyhow!(error));
        }
        Err(error) => {
            let _ = stop_tx.send(());
            let _ = worker.join();
            return Err(anyhow!("Quick Tunnel did not become ready: {error}"));
        }
    };

    let mut tunnel = Some(TunnelHandle {
        url: url.clone(),
        stop: Some(stop_tx),
        thread: Some(worker),
    });
    let conflict = {
        let mut state = manager()
            .lock()
            .map_err(|_| anyhow!("server state lock poisoned"))?;
        if state.server.as_ref().map(|server| server.port) != Some(port) || state.tunnel.is_some() {
            true
        } else {
            state.tunnel = tunnel.take();
            false
        }
    };
    if conflict {
        if let Some(mut abandoned) = tunnel.take() {
            if let Some(stop) = abandoned.stop.take() {
                let _ = stop.send(());
            }
            if let Some(worker) = abandoned.thread.take() {
                let _ = worker.join();
            }
        }
        return Err(anyhow!(
            "server changed while the Quick Tunnel was starting"
        ));
    }
    log_line(&format!("Quick Tunnel started: {url}"));
    Ok(url)
}

pub fn stop_tunnel() {
    let tunnel = manager()
        .lock()
        .ok()
        .and_then(|mut state| state.tunnel.take());
    if let Some(mut tunnel) = tunnel {
        if let Some(stop) = tunnel.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = tunnel.thread.take() {
            let _ = worker.join();
        }
        log_line("Quick Tunnel stopped by user");
    }
}

pub fn create_pairing_code(password: &str) -> Result<String> {
    let auth = manager()
        .lock()
        .map_err(|_| anyhow!("server state lock poisoned"))?
        .server
        .as_ref()
        .map(|server| server.auth.clone())
        .ok_or_else(|| anyhow!("Dcode server is not running"))?;
    if !auth.verify_password(password) {
        return Err(anyhow!("server password is incorrect"));
    }
    Ok(auth.create_pair().code)
}

pub fn session_list_json(workspace: &FsPath) -> String {
    match list_sessions(workspace) {
        Ok(items) => json!({"sessions": items}).to_string(),
        Err(_) => json!({"sessions": [], "error": "could not read saved sessions"}).to_string(),
    }
}

pub fn rename_saved_session(workspace: &FsPath, old_id: &str, new_id: &str) -> Result<()> {
    if !valid_session_id(old_id) || !valid_session_id(new_id) {
        return Err(anyhow!(
            "session names may contain only letters, numbers, - and _"
        ));
    }
    if old_id == new_id {
        return Ok(());
    }
    let directory = checked_sessions_directory(workspace)?;
    let _locks = lock_saved_sessions(&directory, &[old_id, new_id])?;
    let source = checked_session_file(&directory, old_id)?;
    let destination = directory.join(format!("{new_id}.json"));
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&source)?)
        .context("saved session is not valid JSON")?;
    let object = record
        .as_object_mut()
        .ok_or_else(|| anyhow!("saved session record must be a JSON object"))?;
    object.insert("id".to_owned(), Value::String(new_id.to_owned()));

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = directory.join(format!(".rename-{old_id}-{new_id}-{stamp}.tmp"));
    let mut staged = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    staged.write_all(&serde_json::to_vec_pretty(&record)?)?;
    staged.sync_all()?;
    drop(staged);

    if let Err(error) = fs::hard_link(&temporary, &destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error).context("a session with that name already exists or cannot be created");
    }
    if let Err(error) = fs::remove_file(&temporary) {
        let _ = fs::remove_file(&destination);
        return Err(error).context("could not finish renaming the session");
    }
    if let Err(error) = fs::remove_file(&source) {
        let _ = fs::remove_file(&destination);
        return Err(error).context("could not remove the old session file");
    }
    Ok(())
}

pub fn delete_saved_session(workspace: &FsPath, id: &str) -> Result<()> {
    if !valid_session_id(id) {
        return Err(anyhow!("invalid saved session name"));
    }
    let directory = checked_sessions_directory(workspace)?;
    let _lock = lock_saved_sessions(&directory, &[id])?;
    let path = checked_session_file(&directory, id)?;
    fs::remove_file(path).context("could not delete saved session")
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

fn checked_sessions_directory(workspace: &FsPath) -> Result<PathBuf> {
    let root = fs::canonicalize(workspace)?;
    let directory = fs::canonicalize(root.join(".dcode").join("sessions"))?;
    if !directory.starts_with(&root) || !directory.is_dir() {
        return Err(anyhow!("session directory is outside the workspace"));
    }
    Ok(directory)
}

fn checked_session_file(directory: &FsPath, id: &str) -> Result<PathBuf> {
    let path = directory.join(format!("{id}.json"));
    let metadata = fs::symlink_metadata(&path).context("saved session was not found")?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_SESSION_FILE_BYTES {
        return Err(anyhow!("saved session is not a regular session file"));
    }
    Ok(path)
}

fn lock_saved_sessions(directory: &FsPath, ids: &[&str]) -> Result<Vec<fs::File>> {
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut locks = Vec::with_capacity(sorted.len());
    for id in sorted {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(format!("{id}.lock")))?;
        file.try_lock()
            .map_err(|_| anyhow!("session {id} is currently in use"))?;
        locks.push(file);
    }
    Ok(locks)
}

fn build_router(state: ApiState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/", get(home))
        .route("/api/info", get(info))
        .route("/api/login", post(login))
        .route("/api/pair", post(pair))
        .route("/api/sessions", get(sessions))
        .route("/api/logs", get(logs))
        .route("/auth/connect/{code}", get(connect_pair))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok"}))
}

async fn home(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&state.auth, &headers) {
        return unauthorized();
    }
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Dcode server</title><style>body{{font:16px system-ui;background:#101513;color:#eef4eb;max-width:720px;margin:8vh auto;padding:24px}}a{{color:#b6f36a}}article{{background:#1c2520;padding:20px;border-radius:18px}}code{{color:#b6f36a}}</style><h1>Dcode server</h1><article><p>Authenticated local API is running on <code>127.0.0.1:{}</code>.</p><ul><li><a href=\"/api/info\">Server info</a></li><li><a href=\"/api/sessions\">Saved sessions</a></li><li><a href=\"/api/logs\">Server logs</a></li></ul><p>Remote access is available only while you explicitly start a tunnel in the Dcode app. Keep this page private.</p></article></html>",
        state.port
    );
    html_response(StatusCode::OK, html)
}

async fn info(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&state.auth, &headers) {
        return unauthorized();
    }
    Json(json!({
        "name": "Dcode",
        "version": env!("CARGO_PKG_VERSION"),
        "host": "127.0.0.1",
        "port": state.port,
        "ready": true,
        "auth_required": true,
        "api": ["/api/info", "/api/login", "/api/pair", "/api/sessions", "/api/logs"]
    }))
    .into_response()
}

async fn login(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    let Some(header) = basic_header(&headers) else {
        return unauthorized();
    };
    if !state.auth.verify_basic_header(Some(header)) {
        return unauthorized();
    }
    let pair = state.auth.create_pair();
    let Some(grant) = state.auth.consume_pair(&pair.code) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not create session",
        )
            .into_response();
    };
    session_response(&state.auth, grant, &headers)
}

async fn pair(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    let Some(header) = basic_header(&headers) else {
        return unauthorized();
    };
    if !state.auth.verify_basic_header(Some(header)) {
        return unauthorized();
    }
    let grant = state.auth.create_pair();
    append_log(&state.logs, "pairing code created; code omitted from logs");
    Json(json!({"code": grant.code, "expires_in": PAIR_TTL_SECONDS})).into_response()
}

async fn connect_pair(
    Path(code): Path<String>,
    State(state): State<ApiState>,
    headers: HeaderMap,
) -> Response {
    match state.auth.consume_pair(&code) {
        Some(grant) => session_response(&state.auth, grant, &headers),
        None => (
            StatusCode::GONE,
            "pairing code is expired, invalid, or already used",
        )
            .into_response(),
    }
}

fn session_response(auth: &ServerAuth, grant: SessionGrant, headers: &HeaderMap) -> Response {
    let accepts_json = headers
        .get(axum::http::header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"));
    let secure = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("https"));
    if accepts_json {
        return Json(json!({"token": grant.token, "expires_in": SESSION_TTL_SECONDS}))
            .into_response();
    }
    let mut response = Redirect::to("/").into_response();
    match HeaderValue::from_str(&auth.cookie_header(&grant, secure)) {
        Ok(value) => {
            response.headers_mut().insert(SET_COOKIE, value);
            response
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not set session cookie",
        )
            .into_response(),
    }
}

async fn sessions(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&state.auth, &headers) {
        return unauthorized();
    }
    match list_sessions(&state.workspace) {
        Ok(items) => Json(json!({"sessions": items})).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not read saved sessions",
        )
            .into_response(),
    }
}

async fn logs(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&state.auth, &headers) {
        return unauthorized();
    }
    let items = state
        .logs
        .lock()
        .map(|entries| entries.clone())
        .unwrap_or_default();
    Json(json!({"logs": items})).into_response()
}

fn authorized(auth: &ServerAuth, headers: &HeaderMap) -> bool {
    if let Some(value) = basic_header(headers) {
        if auth.verify_basic_header(Some(value)) {
            return true;
        }
    }
    let Some(cookie) = headers.get(COOKIE).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    cookie
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("dcode_session="))
        .is_some_and(|token| auth.validate_session(token))
}

fn basic_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
}

fn unauthorized() -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, "authentication required").into_response();
    response.headers_mut().insert(
        WWW_AUTHENTICATE,
        HeaderValue::from_static("Basic realm=\"Dcode\", charset=\"UTF-8\""),
    );
    response
}

fn html_response(status: StatusCode, body: String) -> Response {
    let mut response = (status, body).into_response();
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    response
}

fn list_sessions(workspace: &FsPath) -> Result<Vec<Value>> {
    let root = fs::canonicalize(workspace)?;
    let directory = root.join(".dcode").join("sessions");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let canonical_dir = fs::canonicalize(&directory)?;
    if !canonical_dir.starts_with(&root) || !canonical_dir.is_dir() {
        return Err(anyhow!("session directory is outside workspace"));
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(&canonical_dir)?.flatten() {
        if items.len() >= MAX_SESSION_FILES {
            break;
        }
        let file_type = match entry.file_type() {
            Ok(value) => value,
            Err(_) => continue,
        };
        if !file_type.is_file()
            || entry.path().extension().and_then(|ext| ext.to_str()) != Some("json")
        {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(value) => value,
            Err(_) => continue,
        };
        if metadata.len() > MAX_SESSION_FILE_BYTES {
            continue;
        }
        let text = match fs::read_to_string(entry.path()) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let fallback_path = entry.path();
        let fallback_id = fallback_path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !valid_session_id(fallback_id) {
            continue;
        }
        let prompt = value
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let final_text = value
            .get("final")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        items.push(json!({
            "id": fallback_id,
            "model": value.get("model").and_then(Value::as_str).unwrap_or_default(),
            "prompt": truncate(prompt, 240),
            "final": truncate(final_text, 320),
            "updated_unix_seconds": modified,
            "message_count": value.get("messages").and_then(Value::as_array).map(Vec::len).unwrap_or(0)
        }));
    }
    items.sort_by(|a, b| {
        b.get("updated_unix_seconds")
            .and_then(Value::as_u64)
            .cmp(&a.get("updated_unix_seconds").and_then(Value::as_u64))
    });
    Ok(items)
}

fn truncate(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[allow(dead_code)]
fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    static SERVER_LIFECYCLE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn server_lifecycle_guard() -> std::sync::MutexGuard<'static, ()> {
        SERVER_LIFECYCLE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn fail_worker_initialization() -> Result<()> {
        Err(anyhow!("injected initialization failure"))
    }

    #[test]
    fn tunnel_policy_checks_the_active_server_password_after_save() {
        let auth = ServerAuth::new(None);
        assert!(ensure_tunnel_password(&auth).is_err());
        auth.set_password(Some("owner-change-placeholder"));
        assert!(ensure_tunnel_password(&auth).is_ok());
        auth.set_password(Some("short-test"));
        assert!(ensure_tunnel_password(&auth).is_err());
    }

    #[test]
    fn log_redaction_removes_auth_and_query_values() {
        let value =
            redact_log("GET /api/info?token=secret Authorization: Basic abc password=hunter");
        assert!(!value.contains("secret"));
        assert!(!value.contains("abc"));
        assert!(!value.contains("hunter"));
        assert!(value.contains("[REDACTED]"));
    }

    #[test]
    fn runtime_server_binds_loopback_and_protects_api() {
        use std::io::{Read, Write};
        use std::net::TcpStream;

        let _lifecycle = server_lifecycle_guard();
        let root =
            std::env::temp_dir().join(format!("dcode-server-runtime-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let probe = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let requested_port = probe.local_addr().unwrap().port();
        drop(probe);

        let port = start_server(&root, requested_port, Some("runtime-test-password")).unwrap();
        let status: Value = serde_json::from_str(&server_status_json()).unwrap();
        assert_eq!(status["running"], true);
        assert_eq!(status["host"], "127.0.0.1");
        assert_eq!(status["port"].as_u64(), Some(u64::from(port)));

        let request = |path: &str| {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        assert!(request("/health").contains("200 OK"));
        assert!(request("/api/info").contains("401 Unauthorized"));

        stop_server();
        let status: Value = serde_json::from_str(&server_status_json()).unwrap();
        assert_eq!(status["running"], false);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn worker_initialization_failure_is_returned_and_allows_retry() {
        let _lifecycle = server_lifecycle_guard();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode-server-startup-failure-{stamp}"));
        fs::create_dir_all(&root).unwrap();

        let error = start_server_with_hook(
            &root,
            0,
            Some("retry-test-password"),
            Some(fail_worker_initialization),
        )
        .unwrap_err();
        assert!(error
            .to_string()
            .contains("injected initialization failure"));
        let status: Value = serde_json::from_str(&server_status_json()).unwrap();
        assert_eq!(status["running"], false);

        start_server(&root, 0, Some("retry-test-password")).unwrap();
        let status: Value = serde_json::from_str(&server_status_json()).unwrap();
        assert_eq!(status["running"], true);
        stop_server();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn session_list_skips_malformed_and_unsafe_names() {
        let root = std::env::temp_dir().join(format!("dcode-sessions-test-{}", std::process::id()));
        let dir = root.join(".dcode").join("sessions");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ok.json"),
            r#"{"id":"ok","model":"m","prompt":"hello","final":"world","messages":[]}"#,
        )
        .unwrap();
        fs::write(dir.join("bad.json"), "not json").unwrap();
        fs::write(
            dir.join("renamed.json"),
            r#"{"id":"stale-old-name","model":"m","prompt":"renamed","messages":[]}"#,
        )
        .unwrap();
        let listed = list_sessions(&root).unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|row| row["id"] == "ok"));
        assert!(listed.iter().any(|row| row["id"] == "renamed"));
        assert!(!listed.iter().any(|row| row["id"] == "stale-old-name"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn saved_session_rename_preserves_record_and_updates_its_id() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode-session-rename-{stamp}"));
        let directory = root.join(".dcode").join("sessions");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("before.json"),
            r#"{"id":"before","model":"m","prompt":"hello","messages":[1]}"#,
        )
        .unwrap();

        rename_saved_session(&root, "before", "after_name").unwrap();

        assert!(!directory.join("before.json").exists());
        let record: Value =
            serde_json::from_str(&fs::read_to_string(directory.join("after_name.json")).unwrap())
                .unwrap();
        assert_eq!(record["id"], "after_name");
        assert_eq!(record["prompt"], "hello");
        assert_eq!(record["messages"][0], 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn saved_session_delete_validates_ids_and_removes_only_the_record() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode-session-delete-{stamp}"));
        let directory = root.join(".dcode").join("sessions");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("keep.json"), r#"{"id":"keep"}"#).unwrap();
        fs::write(directory.join("remove.json"), r#"{"id":"remove"}"#).unwrap();

        assert!(delete_saved_session(&root, "../keep").is_err());
        delete_saved_session(&root, "remove").unwrap();

        assert!(directory.join("keep.json").exists());
        assert!(!directory.join("remove.json").exists());
        let _ = fs::remove_dir_all(root);
    }
}
