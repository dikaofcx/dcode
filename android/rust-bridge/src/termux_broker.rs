use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use dcode_rpc::{
    BoxAsyncRead, BoxAsyncWrite, ProcessControl, ProcessMode, ProcessSpawner, SpawnedProcess,
};
use jni::objects::{GlobalRef, JObject, JString, JValue};
use jni::JavaVM;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, OnceCell};
use tokio::task::JoinHandle;

const PROTOCOL_VERSION: u64 = 2;
const MAX_CONTROL_BYTES: usize = 256 * 1024;
const MAX_HANDSHAKE_BYTES: usize = 16 * 1024;
const MAX_PENDING_STREAMS: usize = 64;
const MAX_HANDSHAKE_TASKS: usize = 32;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const TERMUX_BASH: &str = "/data/data/com.termux/files/usr/bin/bash";

pub struct TermuxBrokerSpawner {
    vm: Arc<JavaVM>,
    activity: GlobalRef,
    workspace: PathBuf,
    client: OnceCell<Arc<BrokerClient>>,
}

impl TermuxBrokerSpawner {
    pub fn new(vm: Arc<JavaVM>, activity: GlobalRef, workspace: PathBuf) -> Self {
        Self {
            vm,
            activity,
            workspace,
            client: OnceCell::new(),
        }
    }

    async fn client(&self) -> Result<Arc<BrokerClient>> {
        let client = self
            .client
            .get_or_try_init(|| async { self.start_broker().await })
            .await?;
        Ok(client.clone())
    }

    async fn start_broker(&self) -> Result<Arc<BrokerClient>> {
        if !self.workspace.is_absolute() || !self.workspace.is_dir() {
            bail!("selected Project path is not an accessible absolute directory");
        }
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let token = one_time_token()?;
        let shared = Arc::new(BrokerShared::default());
        let (ready_tx, ready_rx) = oneshot::channel();
        let ready = Arc::new(Mutex::new(Some(ready_tx)));
        let accept_task = tokio::spawn(accept_broker_connections(
            listener,
            token.clone(),
            shared.clone(),
            ready,
        ));

        if let Err(error) = self.start_termux_helper(port, &token).await {
            accept_task.abort();
            return Err(error);
        }
        let control = match tokio::time::timeout(CONNECT_TIMEOUT, ready_rx).await {
            Ok(Ok(control)) => control,
            Ok(Err(_)) => {
                accept_task.abort();
                bail!("Termux helper exited before authenticating with Dcode")
            }
            Err(_) => {
                accept_task.abort();
                bail!("Termux helper did not connect within 20 seconds. Check that Python is installed in Termux, `allow-external-apps=true` is enabled, and Termux can access the selected Project folder.")
            }
        };
        Ok(Arc::new(BrokerClient {
            control,
            shared,
            accept_task,
        }))
    }

    async fn start_termux_helper(&self, port: u16, token: &str) -> Result<()> {
        let vm = self.vm.clone();
        let activity = self.activity.clone();
        let workspace = self
            .workspace
            .to_str()
            .ok_or_else(|| anyhow!("selected Project path is not valid UTF-8"))?
            .to_owned();
        let token = token.to_owned();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut env = vm.attach_current_thread()?;
            let token_string = env.new_string(token)?;
            let token_object: JObject<'_> = token_string.into();
            let workspace_string = env.new_string(workspace)?;
            let workspace_object: JObject<'_> = workspace_string.into();
            let response = env
                .call_method(
                    activity.as_obj(),
                    "startTermuxBroker",
                    "(ILjava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[
                        JValue::Int(port as i32),
                        JValue::Object(&token_object),
                        JValue::Object(&workspace_object),
                    ],
                )?
                .l()?;
            let response = JString::from(response);
            let response = env.get_string(&response)?.to_string_lossy().into_owned();
            let value: Value = serde_json::from_str(&response)
                .context("Dcode returned an invalid Termux helper startup response")?;
            if value.get("ok").and_then(Value::as_bool) != Some(true) {
                let error = value
                    .get("stderr")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .unwrap_or("Termux could not install or start the Dcode helper");
                bail!("{error}");
            }
            Ok(())
        })
        .await
        .context("Termux helper startup thread failed")??;
        Ok(())
    }
}

#[async_trait]
impl ProcessSpawner for TermuxBrokerSpawner {
    async fn spawn(
        &self,
        program: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: &Path,
        mode: ProcessMode,
    ) -> Result<SpawnedProcess> {
        let cwd = canonical_cwd_within_workspace(&self.workspace, cwd)?;
        validate_spawn_size(program, args, env)?;
        let client = self.client().await?;
        let cwd = cwd
            .to_str()
            .ok_or_else(|| anyhow!("process working directory is not valid UTF-8"))?;
        let response = client
            .request(json!({
                "op": "spawn",
                "program": program,
                "args": args,
                "env": env,
                "cwd": cwd,
                "mode": match mode {
                    ProcessMode::Stdio => "stdio",
                    ProcessMode::Background => "background",
                },
            }))
            .await?;
        let child_id = response
            .get("child_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 64)
            .ok_or_else(|| anyhow!("Termux helper returned an invalid process ID"))?
            .to_owned();
        let streams: Result<(TcpStream, Option<TcpStream>)> = async {
            match mode {
                ProcessMode::Stdio => {
                    Ok((client.wait_process_stream(&child_id, "stdio").await?, None))
                }
                ProcessMode::Background => {
                    let (stdout, stderr) = tokio::try_join!(
                        client.wait_process_stream(&child_id, "stdout"),
                        client.wait_process_stream(&child_id, "stderr"),
                    )?;
                    Ok((stdout, Some(stderr)))
                }
            }
        }
        .await;
        let (stdout_stream, stderr_stream) = match streams {
            Ok(streams) => streams,
            Err(error) => {
                let _ = client
                    .request(json!({"op": "kill", "child_id": child_id}))
                    .await;
                return Err(error);
            }
        };
        let (stdin, stdout, stderr) = match mode {
            ProcessMode::Stdio => {
                let (reader, writer) = stdout_stream.into_split();
                (
                    Some(Box::new(writer) as BoxAsyncWrite),
                    Box::new(reader) as BoxAsyncRead,
                    None,
                )
            }
            ProcessMode::Background => {
                let (stdout_reader, stdout_writer) = stdout_stream.into_split();
                drop(stdout_writer);
                let stderr_stream = stderr_stream
                    .ok_or_else(|| anyhow!("Termux helper omitted the stderr stream"))?;
                let (stderr_reader, stderr_writer) = stderr_stream.into_split();
                drop(stderr_writer);
                (
                    None,
                    Box::new(stdout_reader) as BoxAsyncRead,
                    Some(Box::new(stderr_reader) as BoxAsyncRead),
                )
            }
        };
        Ok(SpawnedProcess {
            stdin,
            stdout,
            stderr,
            control: Box::new(TermuxProcessControl { client, child_id }),
        })
    }

    async fn spawn_shell(
        &self,
        script: &str,
        cwd: &Path,
        mode: ProcessMode,
    ) -> Result<SpawnedProcess> {
        self.spawn(
            TERMUX_BASH,
            &["-c".into(), script.into()],
            &HashMap::new(),
            cwd,
            mode,
        )
        .await
    }
}

fn validate_spawn_size(
    program: &str,
    args: &[String],
    env: &HashMap<String, String>,
) -> Result<()> {
    const MAX_ARGS: usize = 512;
    const MAX_ARG_BYTES: usize = 128 * 1024;
    const MAX_ENV: usize = 256;
    const MAX_ENV_BYTES: usize = 64 * 1024;
    if program.is_empty() || program.len() > 4096 || program.contains('\0') {
        bail!("invalid process program");
    }
    if args.len() > MAX_ARGS
        || args.iter().any(|arg| arg.contains('\0'))
        || args.iter().map(String::len).sum::<usize>() > MAX_ARG_BYTES
    {
        bail!("process arguments exceed the broker limits");
    }
    if env.len() > MAX_ENV
        || env
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
        || env
            .iter()
            .map(|(key, value)| key.len() + value.len())
            .sum::<usize>()
            > MAX_ENV_BYTES
    {
        bail!("process environment exceeds the broker limits");
    }
    Ok(())
}

fn canonical_cwd_within_workspace(workspace: &Path, cwd: &Path) -> Result<PathBuf> {
    let canonical_workspace = workspace
        .canonicalize()
        .context("selected Project folder is not accessible")?;
    let canonical_cwd = cwd
        .canonicalize()
        .context("process working directory is not accessible")?;
    if !canonical_cwd.is_dir() || !canonical_cwd.starts_with(&canonical_workspace) {
        bail!("Termux broker refused a working directory outside the selected Project folder");
    }
    Ok(canonical_cwd)
}

fn one_time_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut token, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(token)
}

#[derive(Default)]
struct BrokerShared {
    streams: Mutex<StreamInbox>,
    session_token: Mutex<Option<String>>,
}

#[derive(Default)]
struct StreamInbox {
    waiting: HashMap<(String, String), oneshot::Sender<TcpStream>>,
    early: HashMap<(String, String), TcpStream>,
}

impl BrokerShared {
    async fn deliver_stream(&self, child_id: String, channel: String, stream: TcpStream) {
        let key = (child_id, channel);
        let mut inbox = self.streams.lock().await;
        if let Some(sender) = inbox.waiting.remove(&key) {
            let _ = sender.send(stream);
        } else if inbox.early.len() < MAX_PENDING_STREAMS && !inbox.early.contains_key(&key) {
            inbox.early.insert(key, stream);
        }
    }

    async fn wait_stream(&self, child_id: &str, channel: &str) -> Result<TcpStream> {
        let key = (child_id.to_owned(), channel.to_owned());
        let (sender, receiver) = oneshot::channel();
        {
            let mut inbox = self.streams.lock().await;
            if let Some(stream) = inbox.early.remove(&key) {
                return Ok(stream);
            }
            if inbox.waiting.contains_key(&key) {
                bail!("duplicate pending Termux process stream");
            }
            inbox.waiting.insert(key.clone(), sender);
        }
        match tokio::time::timeout(Duration::from_secs(15), receiver).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(_)) => bail!("Termux process stream closed before attachment"),
            Err(_) => {
                self.streams.lock().await.waiting.remove(&key);
                bail!("Termux helper did not open the process stdio stream in time")
            }
        }
    }
}

struct BrokerClient {
    control: Arc<Mutex<ControlConnection>>,
    shared: Arc<BrokerShared>,
    accept_task: JoinHandle<()>,
}

impl Drop for BrokerClient {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl BrokerClient {
    async fn request(&self, request: Value) -> Result<Value> {
        self.control.lock().await.request(request).await
    }

    async fn wait_process_stream(&self, child_id: &str, channel: &str) -> Result<TcpStream> {
        self.shared.wait_stream(child_id, channel).await
    }
}

struct ControlConnection {
    reader: BufReader<TcpStream>,
    next_id: u64,
    request_timeout: Duration,
    pending_line: Vec<u8>,
    unusable: bool,
}

impl ControlConnection {
    fn new(stream: TcpStream) -> Self {
        Self {
            reader: BufReader::new(stream),
            next_id: 1,
            request_timeout: Duration::from_secs(15),
            pending_line: Vec::new(),
            unusable: false,
        }
    }

    async fn request(&mut self, mut request: Value) -> Result<Value> {
        if self.unusable {
            bail!("Termux control connection is unusable; restart the helper");
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let object = request
            .as_object_mut()
            .ok_or_else(|| anyhow!("invalid Termux broker request"))?;
        object.insert("request_id".into(), json!(id));
        object.insert("version".into(), json!(PROTOCOL_VERSION));
        let mut encoded = serde_json::to_vec(&request)?;
        if encoded.len() > MAX_CONTROL_BYTES {
            bail!("Termux broker request exceeds {MAX_CONTROL_BYTES} bytes");
        }
        encoded.push(b'\n');
        let deadline = tokio::time::Instant::now() + self.request_timeout;
        let write_timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(write_timeout, async {
            let stream = self.reader.get_mut();
            stream.write_all(&encoded).await?;
            stream.flush().await?;
            Ok::<(), std::io::Error>(())
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.unusable = true;
                let _ = self.reader.get_mut().shutdown().await;
                return Err(error.into());
            }
            Err(_) => {
                self.unusable = true;
                let _ = self.reader.get_mut().shutdown().await;
                bail!("timed out writing to the Termux helper; connection closed");
            }
        }
        let read_timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
        let read_result = tokio::time::timeout(read_timeout, async {
            loop {
                let line = read_bounded_line_persistent(
                    &mut self.reader,
                    &mut self.pending_line,
                    MAX_CONTROL_BYTES,
                )
                .await?;
                let response: Value = serde_json::from_slice(&line)?;
                match response.get("request_id").and_then(Value::as_u64) {
                    Some(response_id) if response_id < id => continue,
                    Some(response_id) if response_id == id => return Ok(response),
                    _ => bail!("Termux helper response ID did not match the request"),
                }
            }
        })
        .await;
        let response = match read_result {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                self.unusable = true;
                let _ = self.reader.get_mut().shutdown().await;
                return Err(error);
            }
            // The partially received line is kept in `pending_line`, so a later
            // response can finish it and stale request IDs can be discarded.
            Err(_) => return Err(anyhow!("timed out waiting for the Termux helper")),
        };
        if response.get("ok").and_then(Value::as_bool) != Some(true) {
            let message = response
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("Termux helper rejected the request");
            bail!("{message}");
        }
        Ok(response)
    }
}

struct TermuxProcessControl {
    client: Arc<BrokerClient>,
    child_id: String,
}

#[async_trait]
impl ProcessControl for TermuxProcessControl {
    async fn try_wait(&mut self) -> Result<Option<i32>> {
        let response = self
            .client
            .request(json!({"op": "status", "child_id": self.child_id}))
            .await?;
        if response.get("running").and_then(Value::as_bool) == Some(true) {
            Ok(None)
        } else {
            Ok(Some(
                response
                    .get("exit_code")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1) as i32,
            ))
        }
    }

    async fn kill(&mut self) -> Result<()> {
        self.client
            .request(json!({"op": "kill", "child_id": self.child_id}))
            .await?;
        Ok(())
    }
}

async fn accept_broker_connections(
    listener: TcpListener,
    bootstrap_token: String,
    shared: Arc<BrokerShared>,
    ready: Arc<Mutex<Option<oneshot::Sender<Arc<Mutex<ControlConnection>>>>>>,
) {
    let handshake_slots = Arc::new(tokio::sync::Semaphore::new(MAX_HANDSHAKE_TASKS));
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let Ok(slot) = handshake_slots.clone().try_acquire_owned() else {
            drop(stream);
            continue;
        };
        let bootstrap_token = bootstrap_token.clone();
        let shared = shared.clone();
        let ready = ready.clone();
        tokio::spawn(async move {
            let Ok(Ok(line)) = tokio::time::timeout(
                HANDSHAKE_TIMEOUT,
                read_socket_line(&mut stream, MAX_HANDSHAKE_BYTES),
            )
            .await
            else {
                return;
            };
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                return;
            };
            if message.get("version").and_then(Value::as_u64) != Some(PROTOCOL_VERSION) {
                return;
            }
            match message.get("type").and_then(Value::as_str) {
                Some("control") => {
                    let Some(received_token) = message.get("token").and_then(Value::as_str) else {
                        return;
                    };
                    if !constant_time_token_eq(received_token, &bootstrap_token) {
                        return;
                    }
                    drop(slot);
                    let mut slot = ready.lock().await;
                    let Some(sender) = slot.take() else {
                        return;
                    };
                    let Ok(session_token) = one_time_token() else {
                        return;
                    };
                    *shared.session_token.lock().await = Some(session_token.clone());
                    if write_json_line(
                        &mut stream,
                        &json!({"ok": true, "version": PROTOCOL_VERSION, "session_token": session_token}),
                    )
                    .await
                    .is_err()
                    {
                        return;
                    }
                    let connection = Arc::new(Mutex::new(ControlConnection::new(stream)));
                    let _ = sender.send(connection);
                }
                Some("stdio") | Some("background") => {
                    let channel = match message.get("type").and_then(Value::as_str) {
                        Some("stdio") => "stdio",
                        Some("background") => {
                            match message.get("channel").and_then(Value::as_str) {
                                Some("stdout") => "stdout",
                                Some("stderr") => "stderr",
                                _ => return,
                            }
                        }
                        _ => return,
                    };
                    let Some(received_token) = message.get("token").and_then(Value::as_str) else {
                        return;
                    };
                    let expected_token = shared.session_token.lock().await.clone();
                    if !expected_token
                        .as_deref()
                        .is_some_and(|expected| constant_time_token_eq(received_token, expected))
                    {
                        return;
                    }
                    let Some(child_id) = message
                        .get("child_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty() && id.len() <= 64)
                        .map(str::to_owned)
                    else {
                        return;
                    };
                    drop(slot);
                    if write_json_line(&mut stream, &json!({"ok": true}))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    shared
                        .deliver_stream(child_id, channel.to_owned(), stream)
                        .await;
                }
                _ => {}
            }
        });
    }
}

fn constant_time_token_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    let mut difference = (left.len() ^ right.len()) as u8;
    for index in 0..left.len().max(right.len()) {
        difference |=
            left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0);
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::{
        accept_broker_connections, canonical_cwd_within_workspace, constant_time_token_eq,
        read_bounded_line, read_socket_line, validate_spawn_size, write_json_line, BrokerShared,
        ControlConnection, MAX_CONTROL_BYTES, PROTOCOL_VERSION,
    };
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{oneshot, Mutex};

    #[test]
    fn workspace_cwd_allows_real_descendants_but_rejects_escapes() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode-termux-cwd-{id}"));
        let nested = root.join(".dcode/worktrees/child");
        let sibling = root.with_extension("outside");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        assert_eq!(
            canonical_cwd_within_workspace(&root, &nested).unwrap(),
            nested.canonicalize().unwrap()
        );
        assert!(canonical_cwd_within_workspace(&root, &sibling).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = root.join("escape");
            symlink(&sibling, &link).unwrap();
            assert!(canonical_cwd_within_workspace(&root, &link).is_err());
        }
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&sibling).unwrap();
        let token = "ab".repeat(32);
        assert!(constant_time_token_eq(&token, &token));
        assert!(!constant_time_token_eq(&token, &"ac".repeat(32)));
    }

    #[test]
    fn process_arguments_and_environment_are_bounded() {
        let env = HashMap::new();
        assert!(validate_spawn_size("sh", &["ok".into()], &env).is_ok());
        assert!(validate_spawn_size("sh", &["bad\0arg".into()], &env).is_err());
        assert!(validate_spawn_size("sh", &["x".repeat(128 * 1024 + 1)], &env).is_err());
        let too_many_env = (0..257)
            .map(|i| (format!("K{i}"), "v".to_owned()))
            .collect();
        assert!(validate_spawn_size("sh", &[], &too_many_env).is_err());
    }

    #[tokio::test]
    async fn control_bootstrap_preserves_stdio_and_separates_background_output() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let bootstrap_token = "a1".repeat(32);
        let shared = Arc::new(BrokerShared::default());
        let (ready_tx, ready_rx) = oneshot::channel::<Arc<Mutex<ControlConnection>>>();
        let accept_task = tokio::spawn(accept_broker_connections(
            listener,
            bootstrap_token.clone(),
            shared.clone(),
            Arc::new(Mutex::new(Some(ready_tx))),
        ));

        let mut control_peer = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut control_peer,
            &json!({"type":"control", "version":PROTOCOL_VERSION, "token":bootstrap_token.clone()}),
        )
        .await
        .unwrap();
        let response: Value = serde_json::from_slice(
            &read_socket_line(&mut control_peer, 16 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(response["ok"], true);
        let session_token = response["session_token"].as_str().unwrap().to_owned();
        assert_ne!(session_token, bootstrap_token);

        let control = ready_rx.await.unwrap();
        let request_task =
            tokio::spawn(async move { control.lock().await.request(json!({"op":"status"})).await });
        let request: Value = serde_json::from_slice(
            &read_socket_line(&mut control_peer, MAX_CONTROL_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
        let request_id = request["request_id"].as_u64().unwrap();
        write_json_line(
            &mut control_peer,
            &json!({"request_id":request_id, "ok":true, "running":false, "exit_code":0}),
        )
        .await
        .unwrap();
        assert_eq!(request_task.await.unwrap().unwrap()["exit_code"], 0);

        let mut stdio_peer = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut stdio_peer,
            &json!({"type":"stdio", "version":PROTOCOL_VERSION, "token":session_token.clone(), "child_id":"child-1"}),
        )
        .await
        .unwrap();
        let ack: Value =
            serde_json::from_slice(&read_socket_line(&mut stdio_peer, 16 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(ack["ok"], true);
        let mut dcode_stream = shared.wait_stream("child-1", "stdio").await.unwrap();
        let lsp_frame = b"Content-Length: 4\r\n\r\nping";
        stdio_peer.write_all(lsp_frame).await.unwrap();
        let mut from_client = vec![0; lsp_frame.len()];
        dcode_stream.read_exact(&mut from_client).await.unwrap();
        assert_eq!(from_client, lsp_frame);
        dcode_stream.write_all(b"jsonrpc\n").await.unwrap();
        let mut from_dcode = [0; 8];
        stdio_peer.read_exact(&mut from_dcode).await.unwrap();
        assert_eq!(&from_dcode, b"jsonrpc\n");

        let mut stdout_peer = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut stdout_peer,
            &json!({"type":"background","version":PROTOCOL_VERSION,"token":session_token.clone(),"child_id":"child-bg","channel":"stdout"}),
        )
        .await
        .unwrap();
        let stdout_ack: Value =
            serde_json::from_slice(&read_socket_line(&mut stdout_peer, 16 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(stdout_ack["ok"], true);

        let mut stderr_peer = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut stderr_peer,
            &json!({"type":"background","version":PROTOCOL_VERSION,"token":session_token,"child_id":"child-bg","channel":"stderr"}),
        )
        .await
        .unwrap();
        let stderr_ack: Value =
            serde_json::from_slice(&read_socket_line(&mut stderr_peer, 16 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(stderr_ack["ok"], true);

        let mut stdout_stream = shared.wait_stream("child-bg", "stdout").await.unwrap();
        let mut stderr_stream = shared.wait_stream("child-bg", "stderr").await.unwrap();
        stdout_peer.write_all(b"only stdout").await.unwrap();
        stderr_peer.write_all(b"only stderr").await.unwrap();
        let mut stdout_bytes = [0; 11];
        let mut stderr_bytes = [0; 11];
        stdout_stream.read_exact(&mut stdout_bytes).await.unwrap();
        stderr_stream.read_exact(&mut stderr_bytes).await.unwrap();
        assert_eq!(&stdout_bytes, b"only stdout");
        assert_eq!(&stderr_bytes, b"only stderr");

        accept_task.abort();
    }

    #[tokio::test]
    async fn unauthenticated_and_oversized_frames_are_rejected() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let shared = Arc::new(BrokerShared::default());
        let (ready_tx, mut ready_rx) = oneshot::channel::<Arc<Mutex<ControlConnection>>>();
        let accept_task = tokio::spawn(accept_broker_connections(
            listener,
            "bb".repeat(32),
            shared,
            Arc::new(Mutex::new(Some(ready_tx))),
        ));
        let mut peer = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut peer,
            &json!({"type":"control", "version":PROTOCOL_VERSION, "token":"ff".repeat(32)}),
        )
        .await
        .unwrap();
        let mut byte = [0];
        let count = tokio::time::timeout(Duration::from_secs(1), peer.read(&mut byte))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(count, 0);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut ready_rx)
                .await
                .is_err()
        );
        accept_task.abort();

        let (mut writer, reader) = tokio::io::duplex(64);
        writer.write_all(b"123456789\n").await.unwrap();
        let mut reader = BufReader::new(reader);
        assert!(read_bounded_line(&mut reader, 8).await.is_err());
    }

    #[tokio::test]
    async fn late_response_after_timeout_is_discarded_before_next_response() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let client_task = tokio::spawn(async move {
            let stream = TcpStream::connect(address).await.unwrap();
            let mut control = ControlConnection::new(stream);
            control.request_timeout = Duration::from_millis(40);
            assert!(control.request(json!({"op":"first"})).await.is_err());
            control.request_timeout = Duration::from_secs(1);
            let response = control.request(json!({"op":"second"})).await.unwrap();
            response["value"].as_str().unwrap().to_owned()
        });
        let (mut peer, _) = listener.accept().await.unwrap();
        let first: Value = serde_json::from_slice(
            &read_socket_line(&mut peer, MAX_CONTROL_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        write_json_line(
            &mut peer,
            &json!({"request_id":first["request_id"],"ok":true,"value":"late"}),
        )
        .await
        .unwrap();
        let second: Value = serde_json::from_slice(
            &read_socket_line(&mut peer, MAX_CONTROL_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
        write_json_line(
            &mut peer,
            &json!({"request_id":second["request_id"],"ok":true,"value":"current"}),
        )
        .await
        .unwrap();
        assert_eq!(client_task.await.unwrap(), "current");
    }

    #[tokio::test]
    async fn partial_late_response_after_timeout_is_not_lost_or_desynchronized() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let client_task = tokio::spawn(async move {
            let stream = TcpStream::connect(address).await.unwrap();
            let mut control = ControlConnection::new(stream);
            control.request_timeout = Duration::from_millis(40);
            assert!(control.request(json!({"op":"first"})).await.is_err());
            control.request_timeout = Duration::from_secs(1);
            let response = control.request(json!({"op":"second"})).await.unwrap();
            response["value"].as_str().unwrap().to_owned()
        });
        let (mut peer, _) = listener.accept().await.unwrap();
        let first: Value = serde_json::from_slice(
            &read_socket_line(&mut peer, MAX_CONTROL_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
        let mut late = serde_json::to_vec(&json!({
            "request_id": first["request_id"],
            "ok": true,
            "value": "late"
        }))
        .unwrap();
        late.push(b'\n');
        let split = late.len() / 2;
        peer.write_all(&late[..split]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        let second: Value = serde_json::from_slice(
            &read_socket_line(&mut peer, MAX_CONTROL_BYTES)
                .await
                .unwrap(),
        )
        .unwrap();
        peer.write_all(&late[split..]).await.unwrap();
        write_json_line(
            &mut peer,
            &json!({"request_id":second["request_id"],"ok":true,"value":"current"}),
        )
        .await
        .unwrap();
        assert_eq!(client_task.await.unwrap(), "current");
    }

    #[tokio::test]
    async fn excess_stalled_handshakes_are_rejected_and_slots_recover() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let shared = Arc::new(BrokerShared::default());
        let (ready_tx, _ready_rx) = oneshot::channel::<Arc<Mutex<ControlConnection>>>();
        let accept_task = tokio::spawn(accept_broker_connections(
            listener,
            "bb".repeat(32),
            shared,
            Arc::new(Mutex::new(Some(ready_tx))),
        ));
        let mut peers = Vec::new();
        for _ in 0..super::MAX_HANDSHAKE_TASKS + 1 {
            peers.push(TcpStream::connect(address).await.unwrap());
        }
        let mut closed = 0;
        for peer in &mut peers {
            let mut byte = [0];
            if tokio::time::timeout(Duration::from_millis(150), peer.read(&mut byte))
                .await
                .is_ok()
            {
                closed += 1;
            }
        }
        assert!(
            closed >= 1,
            "the excess stalled peer should be closed promptly"
        );
        tokio::time::sleep(super::HANDSHAKE_TIMEOUT + Duration::from_millis(50)).await;
        let mut recovery = TcpStream::connect(address).await.unwrap();
        write_json_line(
            &mut recovery,
            &json!({"type":"control","version":PROTOCOL_VERSION,"token":"ff"}),
        )
        .await
        .unwrap();
        let mut response = [0];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), recovery.read(&mut response))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        accept_task.abort();
    }
}

async fn read_socket_line(stream: &mut TcpStream, limit: usize) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let byte = stream.read_u8().await?;
        if byte == b'\n' {
            return Ok(line);
        }
        if line.len() >= limit {
            bail!("Termux broker handshake exceeds {limit} bytes");
        }
        line.push(byte);
    }
}

#[cfg(test)]
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> Result<Vec<u8>> {
    let mut pending = Vec::new();
    read_bounded_line_persistent(reader, &mut pending, limit).await
}

async fn read_bounded_line_persistent<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    pending: &mut Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            bail!("Termux helper closed its control stream");
        }
        let take = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        if pending.len() + take > limit {
            bail!("Termux helper control frame exceeds {limit} bytes");
        }
        let complete = available[take - 1] == b'\n';
        pending.extend_from_slice(&available[..take]);
        reader.consume(take);
        if complete {
            pending.pop();
            return Ok(std::mem::take(pending));
        }
    }
}

async fn write_json_line(stream: &mut TcpStream, value: &Value) -> Result<()> {
    let mut encoded = serde_json::to_vec(value)?;
    if encoded.len() > MAX_CONTROL_BYTES {
        bail!("broker response exceeds limit");
    }
    encoded.push(b'\n');
    stream.write_all(&encoded).await?;
    stream.flush().await?;
    Ok(())
}
