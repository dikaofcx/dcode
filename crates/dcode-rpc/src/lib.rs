//! JSON-RPC 2.0 over stdio, with newline and LSP `Content-Length` framing.
//!
//! MCP speaks newline-delimited JSON; LSP requires `Content-Length` headers.
//! Keeping both in one transport avoids two subtly different clients.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    Newline,
    Lsp,
}

pub struct RpcConn {
    _child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    next_id: u64,
    framing: Framing,
    notifications: Vec<Value>,
}

impl RpcConn {
    pub async fn spawn(
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: &Path,
        framing: Framing,
    ) -> Result<Self> {
        let mut cmd = Command::new(command);
        cmd.args(args)
            .envs(env.iter())
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        Ok(Self {
            _child: child,
            stdin,
            reader: BufReader::new(stdout),
            next_id: 1,
            framing,
            notifications: Vec::new(),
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
                let mut line = String::new();
                if self.reader.read_line(&mut line).await? == 0 {
                    return Err(anyhow!("rpc server closed"));
                }
                if let Ok(value) = serde_json::from_str::<Value>(line.trim()) {
                    return Ok(value);
                }
            },
            Framing::Lsp => loop {
                let mut length: Option<usize> = None;
                loop {
                    let mut line = String::new();
                    if self.reader.read_line(&mut line).await? == 0 {
                        return Err(anyhow!("rpc server closed"));
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some(value) = trimmed.strip_prefix("Content-Length:") {
                        length = value.trim().parse::<usize>().ok();
                    }
                }
                let Some(length) = length else { continue };
                let mut buf = vec![0u8; length];
                self.reader.read_exact(&mut buf).await?;
                if let Ok(value) = serde_json::from_slice::<Value>(&buf) {
                    return Ok(value);
                }
            },
        }
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.write_value(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        let future = async {
            loop {
                let value = self.read_value().await?;
                if value.get("id").and_then(Value::as_u64) != Some(id) {
                    if value.get("method").is_some() {
                        self.notifications.push(value);
                    }
                    continue;
                }
                if let Some(error) = value.get("error") {
                    return Err(anyhow!("rpc error: {}", error));
                }
                return Ok(value.get("result").cloned().unwrap_or(Value::Null));
            }
        };
        tokio::time::timeout(Duration::from_secs(20), future)
            .await
            .map_err(|_| anyhow!("rpc timeout: {method}"))?
    }

    pub async fn read_notifications(&mut self, millis: u64) -> Vec<Value> {
        let mut notifications = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(millis);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, self.read_value()).await {
                Ok(Ok(value)) if value.get("method").is_some() => notifications.push(value),
                Ok(Ok(_)) => {}
                _ => break,
            }
        }
        notifications
    }

    pub fn drain_notifications(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.notifications)
    }

    pub async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write_value(&json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }
}
