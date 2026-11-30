//! JSON-RPC 2.0 over stdio, with newline and LSP `Content-Length` framing.
//!
//! MCP speaks newline-delimited JSON; LSP requires `Content-Length` headers.
//! Keeping both in one transport avoids two subtly different clients.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub mod process;
pub use process::{
    register_workspace_process_spawner, set_process_spawner, spawn_process, spawn_shell_process,
    unregister_workspace_process_spawner, BoxAsyncRead, BoxAsyncWrite, ProcessControl, ProcessMode,
    ProcessSpawner, SpawnedProcess,
};

// Conservative framing limits compatible with ordinary JSON-RPC/LSP payloads.
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_FRAMING_LINE_BYTES: usize = 16 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;

async fn read_bounded_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if bytes.is_empty() {
                Ok(None)
            } else {
                Err(anyhow!("unterminated rpc framing line"))
            };
        }
        let take = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |i| i + 1);
        if bytes.len() + take > max_bytes {
            return Err(anyhow!("rpc framing line exceeds {max_bytes} bytes"));
        }
        let complete = available[take - 1] == b'\n';
        bytes.extend_from_slice(&available[..take]);
        reader.consume(take);
        if complete {
            return Ok(Some(String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
}

fn content_length_header(line: &str) -> Option<usize> {
    let (name, value) = line.split_once(':')?;
    name.trim()
        .eq_ignore_ascii_case("Content-Length")
        .then(|| value.trim().parse::<usize>().ok())
        .flatten()
}

fn validate_message_length(length: usize) -> Result<()> {
    if length > MAX_MESSAGE_BYTES {
        return Err(anyhow!("rpc message exceeds {MAX_MESSAGE_BYTES} bytes"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    Newline,
    Lsp,
}

pub struct RpcConn {
    control: Box<dyn ProcessControl>,
    stdin: BoxAsyncWrite,
    reader: BufReader<BoxAsyncRead>,
    next_id: u64,
    framing: Framing,
    notifications: Vec<Value>,
    unusable: bool,
}

impl RpcConn {
    pub async fn spawn(
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: &Path,
        framing: Framing,
    ) -> Result<Self> {
        let mut process = spawn_process(command, args, env, cwd, ProcessMode::Stdio).await?;
        let stdin = process.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = process.stdout;
        Ok(Self {
            control: process.control,
            stdin,
            reader: BufReader::new(stdout),
            next_id: 1,
            framing,
            notifications: Vec::new(),
            unusable: false,
        })
    }

    async fn write_value(&mut self, value: &Value) -> Result<()> {
        let json = value.to_string();
        match self.framing {
            Framing::Newline => {
                self.stdin.write_all(json.as_bytes()).await?;
                self.stdin.write_all(b"\n").await?;
            }
            Framing::Lsp => {
                let header = format!("Content-Length: {}\r\n\r\n", json.len());
                self.stdin.write_all(header.as_bytes()).await?;
                self.stdin.write_all(json.as_bytes()).await?;
            }
        }
        self.stdin.flush().await?;
        Ok(())
    }

    async fn read_value(&mut self) -> Result<Value> {
        match self.framing {
            Framing::Newline => loop {
                let line = read_bounded_line(&mut self.reader, MAX_MESSAGE_BYTES + 1)
                    .await?
                    .ok_or_else(|| anyhow!("rpc server closed"))?;
                if let Ok(value) = serde_json::from_str::<Value>(line.trim()) {
                    return Ok(value);
                }
            },
            Framing::Lsp => loop {
                let mut length: Option<usize> = None;
                let mut header_bytes = 0;
                loop {
                    let line = read_bounded_line(&mut self.reader, MAX_FRAMING_LINE_BYTES)
                        .await?
                        .ok_or_else(|| anyhow!("rpc server closed"))?;
                    header_bytes += line.len();
                    if header_bytes > MAX_HEADER_BYTES {
                        return Err(anyhow!("rpc header block exceeds {MAX_HEADER_BYTES} bytes"));
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some(value) = content_length_header(trimmed) {
                        length = Some(value);
                    }
                }
                let Some(length) = length else { continue };
                validate_message_length(length)?;
                let mut buf = vec![0u8; length];
                self.reader.read_exact(&mut buf).await?;
                if let Ok(value) = serde_json::from_slice::<Value>(&buf) {
                    return Ok(value);
                }
            },
        }
    }

    async fn queue_server_message(&mut self, value: Value) -> Result<()> {
        if let Some(response) = server_request_response(&value) {
            self.write_value(&response).await?;
        }
        self.notifications.push(value);
        Ok(())
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        if self.unusable {
            return Err(anyhow!("rpc connection is unusable after a read timeout"));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.write_value(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        let future = async {
            loop {
                let value = self.read_value().await?;
                if value.get("id").and_then(Value::as_u64) != Some(id) {
                    if value.get("method").is_some() {
                        self.queue_server_message(value).await?;
                    }
                    continue;
                }
                if let Some(error) = value.get("error") {
                    return Err(anyhow!("rpc error: {}", error));
                }
                return Ok(value.get("result").cloned().unwrap_or(Value::Null));
            }
        };
        match tokio::time::timeout(Duration::from_secs(20), future).await {
            Ok(result) => result,
            Err(_) => {
                self.unusable = true;
                let _ = self.control.kill().await;
                Err(anyhow!(
                    "rpc timeout: {method}; connection closed to avoid framing desynchronization"
                ))
            }
        }
    }

    pub async fn read_notifications(&mut self, millis: u64) -> Vec<Value> {
        if self.unusable {
            return Vec::new();
        }
        let mut notifications = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(millis);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, self.read_value()).await {
                Ok(Ok(value)) if value.get("method").is_some() => {
                    if let Some(response) = server_request_response(&value) {
                        if self.write_value(&response).await.is_err() {
                            self.unusable = true;
                            let _ = self.control.kill().await;
                            break;
                        }
                    }
                    notifications.push(value);
                }
                Ok(Ok(_)) => {}
                // Idle intervals are normal; this timeout only bounds the poll.
                Err(_) => break,
                Ok(Err(_)) => {
                    self.unusable = true;
                    let _ = self.control.kill().await;
                    break;
                }
            }
        }
        notifications
    }

    pub fn drain_notifications(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.notifications)
    }

    pub async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        if self.unusable {
            return Err(anyhow!("rpc connection is unusable after a read timeout"));
        }
        self.write_value(&json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }
}

fn server_request_response(value: &Value) -> Option<Value> {
    let id = value.get("id")?.clone();
    let method = value.get("method")?.as_str()?;
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "workspace/configuration" => Value::Array(
            params
                .get("items")
                .and_then(Value::as_array)
                .map(|items| vec![Value::Null; items.len()])
                .unwrap_or_default(),
        ),
        "client/registerCapability"
        | "client/unregisterCapability"
        | "window/workDoneProgress/create" => Value::Null,
        "workspace/workspaceFolders" => json!([]),
        "workspace/applyEdit" => json!({
            "applied": false,
            "failureReason": "workspace edits are not handled by the RPC transport"
        }),
        "window/showMessageRequest" => Value::Null,
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("method not found: {method}")
                }
            }));
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

#[cfg(test)]
mod tests {
    use super::{
        content_length_header, read_bounded_line, validate_message_length, Framing, RpcConn,
        MAX_FRAMING_LINE_BYTES, MAX_MESSAGE_BYTES,
    };
    use serde_json::json;
    use std::collections::HashMap;
    use std::path::Path;
    use tokio::io::BufReader;

    #[test]
    fn content_length_header_is_case_insensitive() {
        assert_eq!(content_length_header("Content-Length: 42"), Some(42));
        assert_eq!(content_length_header("content-length: 42"), Some(42));
        assert_eq!(content_length_header("CONTENT-LENGTH: 42"), Some(42));
    }

    #[test]
    fn content_length_header_rejects_unrelated_or_invalid_headers() {
        assert_eq!(
            content_length_header("Content-Type: application/json"),
            None
        );
        assert_eq!(content_length_header("Content-Length: nope"), None);
    }

    #[test]
    fn rpc_message_length_limit_is_inclusive_and_bounded() {
        assert!(validate_message_length(MAX_MESSAGE_BYTES).is_ok());
        assert!(validate_message_length(MAX_MESSAGE_BYTES + 1).is_err());
    }

    #[tokio::test]
    async fn rpc_framing_line_accepts_limit_and_rejects_over_limit() {
        let mut within = vec![b'a'; MAX_FRAMING_LINE_BYTES - 1];
        within.push(b'\n');
        let mut reader = BufReader::new(std::io::Cursor::new(within));
        assert_eq!(
            read_bounded_line(&mut reader, MAX_FRAMING_LINE_BYTES)
                .await
                .unwrap()
                .unwrap()
                .len(),
            MAX_FRAMING_LINE_BYTES
        );

        let oversized = vec![b'a'; MAX_FRAMING_LINE_BYTES + 1];
        let mut reader = BufReader::new(std::io::Cursor::new(oversized));
        let error = read_bounded_line(&mut reader, MAX_FRAMING_LINE_BYTES)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("framing line exceeds"));
    }

    #[tokio::test]
    async fn idle_notification_poll_does_not_invalidate_connection() {
        let response = json!({"jsonrpc":"2.0","id":1,"result":"still alive"}).to_string();
        let script = format!(
            "sleep 0.1; printf 'Content-Length: {}\\r\\n\\r\\n{}'",
            response.len(),
            response
        );
        let mut conn = RpcConn::spawn(
            "sh",
            &["-c".into(), script],
            &HashMap::new(),
            Path::new("/tmp"),
            Framing::Lsp,
        )
        .await
        .unwrap();
        assert!(conn.read_notifications(10).await.is_empty());
        let result = conn
            .request("textDocument/diagnostic", json!({}))
            .await
            .unwrap();
        assert_eq!(result, json!("still alive"));
    }

    #[tokio::test]
    async fn lsp_server_requests_receive_client_responses() {
        let script = r#"
import json, select, sys
def read_message():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line or line in (b'\r\n', b'\n'):
            break
        key, value = line.decode().split(':', 1)
        headers[key.lower()] = value.strip()
    length = int(headers['content-length'])
    return json.loads(sys.stdin.buffer.read(length))
def send(value):
    body = json.dumps(value).encode()
    sys.stdout.buffer.write(b'Content-Length: ' + str(len(body)).encode() + b'\r\n\r\n' + body)
    sys.stdout.buffer.flush()
request = read_message()
send({'jsonrpc':'2.0','id':99,'method':'workspace/configuration','params':{'items':[{},{}]}})
ready, _, _ = select.select([sys.stdin.buffer], [], [], 0.5)
response = read_message() if ready else None
send({'jsonrpc':'2.0','id':request['id'],'result':{'server_received_response':response is not None,'response':response}})
"#;
        let mut conn = RpcConn::spawn(
            "python3",
            &["-c".into(), script.into()],
            &HashMap::new(),
            Path::new("/tmp"),
            Framing::Lsp,
        )
        .await
        .unwrap();
        let result = conn.request("textDocument/hover", json!({})).await.unwrap();
        assert_eq!(
            result,
            json!({
                "server_received_response": true,
                "response": {
                    "jsonrpc": "2.0",
                    "id": 99,
                    "result": [null, null]
                }
            })
        );
    }

    #[tokio::test]
    async fn newline_response_above_lsp_line_limit_is_accepted() {
        let script = "import json,sys; sys.stdin.readline(); print(json.dumps({'jsonrpc':'2.0','id':1,'result':'x'*20000}), flush=True)";
        let mut conn = RpcConn::spawn(
            "python3",
            &["-c".into(), script.into()],
            &HashMap::new(),
            Path::new("/tmp"),
            Framing::Newline,
        )
        .await
        .unwrap();
        let result = conn.request("large", json!({})).await.unwrap();
        assert_eq!(result.as_str().unwrap().len(), 20_000);
    }

    #[tokio::test]
    async fn newline_response_above_message_limit_is_rejected() {
        let script = "import json,sys; sys.stdin.readline(); print(json.dumps({'jsonrpc':'2.0','id':1,'result':'x'*(8*1024*1024)}), flush=True)";
        let mut conn = RpcConn::spawn(
            "python3",
            &["-c".into(), script.into()],
            &HashMap::new(),
            Path::new("/tmp"),
            Framing::Newline,
        )
        .await
        .unwrap();
        let error = conn.request("too-large", json!({})).await.unwrap_err();
        assert!(error.to_string().contains("framing line exceeds"));
    }
}
