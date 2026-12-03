pub mod integrations;

use anyhow::{anyhow, Result};
use dcode_core::{cap, Config, Risk};
use dcode_rpc::{spawn_process, spawn_shell_process, ProcessControl, ProcessMode};
use integrations::{Integrations, McpTool};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// Captured result from a process launched through the workspace process backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedProcessOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Run a program through the configured process backend and drain both output pipes.
pub async fn capture_process_output(
    program: &str,
    args: &[String],
    cwd: &Path,
) -> Result<CapturedProcessOutput> {
    let mut process =
        spawn_process(program, args, &HashMap::new(), cwd, ProcessMode::Background).await?;
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    if let Some(mut stderr_pipe) = process.stderr.take() {
        let (stdout_bytes, stderr_bytes) = tokio::try_join!(
            process.stdout.read_to_end(&mut stdout),
            stderr_pipe.read_to_end(&mut stderr)
        )?;
        let _ = (stdout_bytes, stderr_bytes);
    } else {
        process.stdout.read_to_end(&mut stdout).await?;
    }
    let exit_code = process.control.wait().await?;
    Ok(CapturedProcessOutput {
        exit_code,
        stdout,
        stderr,
    })
}

/// Result returned by an installed synchronous shell runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Injectable synchronous execution backend for selected workspace checks.
pub trait ShellRunner: Send + Sync {
    fn run(&self, workspace: &Path, script: &str, timeout: Duration) -> Result<ShellResult>;
}

static SHELL_RUNNER: OnceLock<RwLock<Option<Arc<dyn ShellRunner>>>> = OnceLock::new();

/// Install or clear the process-wide shell runner.
pub fn set_shell_runner(runner: Option<Arc<dyn ShellRunner>>) {
    *SHELL_RUNNER
        .get_or_init(|| RwLock::new(None))
        .write()
        .expect("shell runner lock poisoned") = runner;
}

/// Register the Android shell runner for one exact workspace and owning session.
pub fn register_workspace_shell_runner(
    workspace: &Path,
    owner: i64,
    runner: Arc<dyn ShellRunner>,
) -> Result<()> {
    let mut workspaces = WORKSPACE_SHELL_RUNNERS
        .get_or_init(|| RwLock::new(HashMap::new()))
        .write()
        .map_err(|_| anyhow!("workspace shell runner registry lock was poisoned"))?;
    let registrations = workspaces
        .entry(workspace.as_os_str().to_os_string())
        .or_default();
    registrations.retain(|(registered_owner, _)| *registered_owner != owner);
    registrations.push((owner, runner));
    Ok(())
}

/// Remove one session's workspace shell runner without disturbing other sessions.
pub fn unregister_workspace_shell_runner(owner: i64) -> Result<()> {
    let Some(registry) = WORKSPACE_SHELL_RUNNERS.get() else {
        return Ok(());
    };
    let mut workspaces = registry
        .write()
        .map_err(|_| anyhow!("workspace shell runner registry lock was poisoned"))?;
    workspaces.retain(|_, registrations| {
        registrations.retain(|(registered_owner, _)| *registered_owner != owner);
        !registrations.is_empty()
    });
    Ok(())
}

fn installed_shell_runner(workspace: &Path) -> Option<Arc<dyn ShellRunner>> {
    let workspace_runner = WORKSPACE_SHELL_RUNNERS.get().and_then(|registry| {
        registry.read().ok().and_then(|workspaces| {
            workspaces
                .get(workspace.as_os_str())
                .and_then(|registrations| registrations.last())
                .map(|(_, runner)| runner.clone())
        })
    });
    if workspace_runner.is_some() {
        return workspace_runner;
    }
    SHELL_RUNNER
        .get()
        .and_then(|lock| lock.read().ok().and_then(|runner| runner.clone()))
}

fn shell_quote_argument(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Construct the host shell invocation used by command tools and hooks.
pub fn shell_command(script: &str) -> tokio::process::Command {
    let mut command = if cfg!(windows) {
        tokio::process::Command::new("cmd.exe")
    } else {
        tokio::process::Command::new("sh")
    };
    command
        .arg(if cfg!(windows) { "/C" } else { "-c" })
        .arg(script);
    command
}

fn require_command_sandbox() -> Result<()> {
    validate_command_sandbox(
        cfg!(target_os = "linux"),
        Path::new("/usr/bin/bwrap").is_file(),
    )
}

fn validate_command_sandbox(is_linux: bool, bwrap_available: bool) -> Result<()> {
    if !is_linux {
        return Err(anyhow!(
            "command sandboxing requires Linux with bubblewrap; refusing to run unsandboxed"
        ));
    }
    if !bwrap_available {
        return Err(anyhow!(
            "command sandbox requested, but /usr/bin/bwrap is unavailable; refusing to run unsandboxed"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod shell_platform_tests {
    use super::{
        installed_shell_runner, register_workspace_shell_runner, shell_command,
        unregister_workspace_shell_runner, ShellResult, ShellRunner,
    };
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn shell_command_uses_the_host_interpreter() {
        let command = shell_command("echo dcode");
        let std_command = command.as_std();
        let expected_program = if cfg!(windows) { "cmd.exe" } else { "sh" };
        let expected_flag = if cfg!(windows) { "/C" } else { "-c" };
        assert_eq!(std_command.get_program(), expected_program);
        let args = std_command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(args, [expected_flag, "echo dcode"]);
    }

    #[test]
    fn requested_sandbox_fails_closed_without_linux_bubblewrap() {
        assert!(super::validate_command_sandbox(false, true).is_err());
        assert!(super::validate_command_sandbox(true, false).is_err());
        assert!(super::validate_command_sandbox(true, true).is_ok());
    }

    struct TestRunner;

    impl ShellRunner for TestRunner {
        fn run(
            &self,
            _workspace: &Path,
            _script: &str,
            _timeout: Duration,
        ) -> anyhow::Result<ShellResult> {
            unreachable!("routing regression test does not execute a command")
        }
    }

    #[test]
    fn concurrent_sessions_keep_shell_runners_bound_to_their_workspace() {
        let owner_a = 2_000_000 + i64::from(std::process::id());
        let owner_b = owner_a + 1;
        let workspace_a = PathBuf::from(format!("/tmp/dcode-shell-project-a-{owner_a}"));
        let workspace_b = PathBuf::from(format!("/tmp/dcode-shell-project-b-{owner_a}"));
        let runner_a: Arc<dyn ShellRunner> = Arc::new(TestRunner);
        let runner_b: Arc<dyn ShellRunner> = Arc::new(TestRunner);

        register_workspace_shell_runner(&workspace_a, owner_a, runner_a.clone()).unwrap();
        register_workspace_shell_runner(&workspace_b, owner_b, runner_b.clone()).unwrap();

        assert!(Arc::ptr_eq(
            &installed_shell_runner(&workspace_a).unwrap(),
            &runner_a
        ));
        assert!(Arc::ptr_eq(
            &installed_shell_runner(&workspace_b).unwrap(),
            &runner_b
        ));

        unregister_workspace_shell_runner(owner_a).unwrap();
        assert!(Arc::ptr_eq(
            &installed_shell_runner(&workspace_b).unwrap(),
            &runner_b
        ));
        unregister_workspace_shell_runner(owner_b).unwrap();
    }
}

pub fn search_workspace(root: &Path, query: &str, limit: usize) -> String {
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|term| term.len() > 1)
        .map(|term| term.to_ascii_lowercase())
        .collect();
    if terms.is_empty() {
        return "query has no usable terms".into();
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if let Ok(out) = dcode_index::search_text(&root, query, limit) {
        return out;
    }
    let mut hits: Vec<(usize, String, String)> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.')
                    || name == "target"
                    || name == "node_modules"
                    || name == "dist"
                {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if meta.len() > 512_000 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let lower = text.to_ascii_lowercase();
            let score: usize = terms.iter().map(|term| lower.matches(term).count()).sum();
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
                .find(|line| {
                    terms
                        .iter()
                        .any(|term| line.to_ascii_lowercase().contains(term))
                })
                .unwrap_or("")
                .trim();
            hits.push((score, rel, cap(snippet, 240)));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    if hits.is_empty() {
        return "no matches".into();
    }
    let mut out = String::new();
    for (score, rel, snippet) in hits.into_iter().take(limit) {
        out.push_str(&format!("{score:>4}  {rel}\n      {snippet}\n"));
    }
    cap(&out, 12_000)
}

pub fn render_todos(items: &[Value]) -> String {
    if items.is_empty() {
        return "no todos".into();
    }
    let mut out = String::new();
    for item in items {
        let content = item.get("content").and_then(Value::as_str).unwrap_or("");
        let mark = match item.get("status").and_then(Value::as_str) {
            Some("completed") => "x",
            Some("in_progress") => "~",
            _ => " ",
        };
        out.push_str(&format!("- [{mark}] {content}\n"));
    }
    out.trim_end().to_string()
}

const MAX_WORKSPACE_SKILL_BYTES: u64 = 32 * 1024;

fn real_skill_directory(parent: &Path, name: &str) -> Result<Option<PathBuf>> {
    let path = parent.join(name);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.file_type().is_dir() {
        return Err(anyhow!("{} is not a real directory", path.display()));
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(parent) {
        return Err(anyhow!("{} resolves outside its parent", path.display()));
    }
    Ok(Some(canonical))
}

fn workspace_skill_directory(workspace: &Path) -> Result<Option<PathBuf>> {
    let root = workspace.canonicalize()?;
    let Some(dcode) = real_skill_directory(&root, ".dcode")? else {
        return Ok(None);
    };
    real_skill_directory(&dcode, "skills")
}

/// Load small, regular Markdown workflows from the workspace's `.dcode/skills` directory.
pub fn load_workspace_skills(workspace: &Path) -> Vec<(String, String)> {
    let Some(dir) = workspace_skill_directory(workspace).ok().flatten() else {
        return Vec::new();
    };
    let mut skills = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file()
                || entry.path().extension().and_then(|ext| ext.to_str()) != Some("md")
                || entry.metadata().ok()?.len() > MAX_WORKSPACE_SKILL_BYTES
            {
                return None;
            }
            let text = std::fs::read_to_string(entry.path()).ok()?;
            let name = entry.path().file_stem()?.to_str()?.to_string();
            Some((name, text.trim().to_string()))
        })
        .collect::<Vec<_>>();
    skills.sort_by(|left, right| left.0.cmp(&right.0));
    skills
}

/// Read one named workspace workflow without following symlinks or leaving the skills directory.
pub fn read_workspace_skill(workspace: &Path, name: &str) -> Result<String> {
    let name_path = Path::new(name);
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.chars().any(char::is_control)
        || name_path.components().count() != 1
        || name_path.file_name().and_then(|value| value.to_str()) != Some(name)
    {
        return Err(anyhow!(
            "invalid skill name; use list_skills to discover names"
        ));
    }
    let dir = workspace_skill_directory(workspace)?
        .ok_or_else(|| anyhow!("no workspace skills directory"))?;
    let path = dir.join(format!("{name}.md"));
    let metadata = std::fs::symlink_metadata(&path)?;
    if !metadata.file_type().is_file() {
        return Err(anyhow!("skill is not a regular file"));
    }
    if metadata.len() > MAX_WORKSPACE_SKILL_BYTES {
        return Err(anyhow!("skill exceeds {MAX_WORKSPACE_SKILL_BYTES} bytes"));
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(&dir) {
        return Err(anyhow!("skill path resolves outside the skills directory"));
    }
    Ok(std::fs::read_to_string(canonical)?)
}

struct Background {
    control: Box<dyn ProcessControl>,
    _stdin: Option<dcode_rpc::BoxAsyncWrite>,
    log: PathBuf,
    log_truncated: Arc<AtomicBool>,
    log_failed: Arc<AtomicBool>,
    command: String,
    started: Instant,
    output_tasks: Vec<JoinHandle<()>>,
}

impl Drop for Background {
    fn drop(&mut self) {
        for task in &self.output_tasks {
            task.abort();
        }
    }
}

fn tail_text(text: &str, max_bytes: usize) -> String {
    let mut start = text.len().saturating_sub(max_bytes);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    text[start..].to_string()
}

static BACKGROUND_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static ATOMIC_WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn ensure_real_workspace_directory(path: &Path, workspace: &Path) -> Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::create_dir(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(error) => return Err(error.into()),
    }
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        anyhow::bail!(
            "background log directory must be a real directory: {}",
            path.display()
        );
    }
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(workspace) {
        anyhow::bail!(
            "background log directory is outside the workspace: {}",
            path.display()
        );
    }
    Ok(canonical)
}

fn background_log_directory(workspace: &Path) -> Result<PathBuf> {
    let canonical_workspace = workspace.canonicalize()?;
    let metadata =
        ensure_real_workspace_directory(&canonical_workspace.join(".dcode"), &canonical_workspace)?;
    let directory =
        ensure_real_workspace_directory(&metadata.join("processes"), &canonical_workspace)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

fn background_id_at(millis: u128) -> String {
    let sequence = BACKGROUND_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("bg-{}-{millis}-{sequence}", std::process::id())
}

async fn create_background_log_at(
    directory: &Path,
    id: &str,
) -> std::io::Result<(PathBuf, tokio::fs::File)> {
    let log = directory.join(format!("{id}.log"));
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&log)?;
        tokio::fs::File::from_std(file)
    };
    #[cfg(not(unix))]
    let file = tokio::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&log)
        .await?;
    Ok((log, file))
}

async fn create_background_log(
    directory: &Path,
    millis: u128,
) -> Result<(String, PathBuf, tokio::fs::File)> {
    create_background_log_with(directory, || background_id_at(millis)).await
}

async fn create_background_log_with<F>(
    directory: &Path,
    mut next_id: F,
) -> Result<(String, PathBuf, tokio::fs::File)>
where
    F: FnMut() -> String,
{
    for _ in 0..128 {
        let id = next_id();
        match create_background_log_at(directory, &id).await {
            Ok((log, file)) => return Ok((id, log, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(anyhow!("could not allocate a unique background log file"))
}

async fn output_with_timeout(
    command: &mut tokio::process::Command,
    timeout: Duration,
    timeout_message: impl Into<String>,
) -> Result<std::process::Output> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }

    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command.spawn()?;
    #[cfg(not(unix))]
    let _ = child.id(); // kill_on_drop ends the child after timeout on Windows
    #[cfg(unix)]
    let process_id = child.id();
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(result) => Ok(result?),
        Err(_) => {
            #[cfg(unix)]
            if let Some(process_id) = process_id.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
                // SAFETY: this command was started in a process group whose ID is its PID.
                unsafe {
                    libc::kill(-process_id, libc::SIGKILL);
                }
            }
            Err(anyhow!("{}", timeout_message.into()))
        }
    }
}

const MAX_BACKGROUND_LOG_BYTES: u64 = 1_048_576;

async fn trim_background_log(
    file: &mut tokio::fs::File,
    incoming_bytes: usize,
) -> std::io::Result<bool> {
    let length = file.metadata().await?.len();
    if length.saturating_add(incoming_bytes as u64) <= MAX_BACKGROUND_LOG_BYTES {
        return Ok(false);
    }

    let retain_bytes = (MAX_BACKGROUND_LOG_BYTES / 2).min(length);
    let retain_len = retain_bytes as usize;
    if retain_len > 0 {
        file.seek(std::io::SeekFrom::Start(length - retain_bytes))
            .await?;
    }
    let mut retained = vec![0u8; retain_len];
    if retain_len > 0 {
        file.read_exact(&mut retained).await?;
    }
    file.seek(std::io::SeekFrom::Start(0)).await?;
    file.write_all(&retained).await?;
    file.set_len(retained.len() as u64).await?;
    file.seek(std::io::SeekFrom::End(0)).await?;
    Ok(true)
}

async fn read_log_tail(path: &Path, max_bytes: usize) -> String {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return String::new();
    };
    let Ok(metadata) = file.metadata().await else {
        return String::new();
    };
    let read_bytes = max_bytes.saturating_add(3);
    let offset = metadata.len().saturating_sub(read_bytes as u64);
    if file.seek(std::io::SeekFrom::Start(offset)).await.is_err() {
        return String::new();
    }
    let mut bytes = Vec::with_capacity(read_bytes);
    if file
        .take(read_bytes as u64)
        .read_to_end(&mut bytes)
        .await
        .is_err()
    {
        return String::new();
    }
    tail_text(&String::from_utf8_lossy(&bytes), max_bytes)
}

async fn copy_process_output(
    mut source: dcode_rpc::BoxAsyncRead,
    output: Arc<Mutex<tokio::fs::File>>,
    log_truncated: Arc<AtomicBool>,
    log_failed: Arc<AtomicBool>,
) {
    let mut buffer = [0u8; 8192];
    let mut logging = true;
    loop {
        let count = match source.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(count) => count,
        };
        if !logging || log_failed.load(Ordering::Relaxed) {
            continue;
        }
        let mut file = output.lock().await;
        match trim_background_log(&mut file, count).await {
            Ok(true) => log_truncated.store(true, Ordering::Relaxed),
            Ok(false) => {}
            Err(_) => {
                log_failed.store(true, Ordering::Relaxed);
                logging = false;
                continue;
            }
        }
        if file.write_all(&buffer[..count]).await.is_err() {
            log_failed.store(true, Ordering::Relaxed);
            logging = false;
        }
    }
}

async fn finish_process_output_tasks(tasks: Vec<JoinHandle<()>>, deadline: Instant) {
    for mut task in tasks {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || tokio::time::timeout(remaining, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
    }
}

pub struct ToolRegistry {
    pub workspace: PathBuf,
    pub config: Config,
    integrations: Integrations,
    processes: Mutex<HashMap<String, Background>>,
    mcp_aliases: Mutex<HashMap<String, (String, String)>>,
}

impl ToolRegistry {
    pub fn new(workspace: PathBuf, config: Config) -> Self {
        Self {
            workspace,
            config,
            integrations: Integrations::default(),
            processes: Mutex::new(HashMap::new()),
            mcp_aliases: Mutex::new(HashMap::new()),
        }
    }

    async fn execute_shell_script(
        &self,
        script: &str,
        timeout: Duration,
        timeout_message: String,
    ) -> Result<ShellResult> {
        self.execute_shell_script_at(&self.workspace, script, timeout, timeout_message)
            .await
    }

    async fn execute_shell_script_at(
        &self,
        cwd: &Path,
        script: &str,
        timeout: Duration,
        timeout_message: String,
    ) -> Result<ShellResult> {
        let runner = if self.config.sandbox_commands {
            None
        } else {
            installed_shell_runner(&self.workspace)
        };
        if let Some(runner) = runner {
            let working_directory = cwd.to_path_buf();
            let script = script.to_string();
            return tokio::task::spawn_blocking(move || {
                runner.run(&working_directory, &script, timeout)
            })
            .await
            .map_err(|e| anyhow!("shell runner task failed: {e}"))?;
        }
        if self.config.sandbox_commands {
            require_command_sandbox()?;
            if !cwd.starts_with(&self.workspace) {
                return Err(anyhow!("shell working directory is outside the workspace"));
            }
            let ws = &self.workspace;
            let mut command = tokio::process::Command::new("/usr/bin/bwrap");
            command
                .args([
                    "--ro-bind",
                    "/",
                    "/",
                    "--tmpfs",
                    "/tmp",
                    "--dev",
                    "/dev",
                    "--proc",
                    "/proc",
                    "--bind",
                ])
                .arg(ws)
                .arg(ws)
                .args(["--unshare-all", "--die-with-parent", "--chdir"])
                .arg(cwd)
                .args(["sh", "-c"])
                .arg(script)
                .current_dir(cwd);
            let out = output_with_timeout(&mut command, timeout, timeout_message).await?;
            return Ok(ShellResult {
                exit_code: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }
        let mut command = shell_command(script);
        command.current_dir(cwd);
        let out = output_with_timeout(&mut command, timeout, timeout_message).await?;
        Ok(ShellResult {
            exit_code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }

    fn mcp_call_denied(&self, args: &Value) -> bool {
        self.config.is_denied("mcp_call") || self.config.permission("mcp_call", args) == Some(false)
    }

    /// Return provider-ready function schemas for configured MCP tools.
    /// Failed servers are isolated so local tools remain usable.
    pub async fn mcp_schemas(&self) -> (Vec<Value>, Vec<String>) {
        if self.mcp_call_denied(&json!({})) {
            *self.mcp_aliases.lock().await = HashMap::new();
            return (
                Vec::new(),
                vec!["MCP discovery skipped by mcp_call policy".into()],
            );
        }
        let (tools, mut errors) = self.integrations.discover_mcp_tools(&self.config).await;
        let mut aliases = HashMap::new();
        let mut schemas = Vec::new();
        for mcp_tool in tools {
            let alias = mcp_tool_alias(&mcp_tool.server, &mcp_tool.name);
            if aliases.contains_key(&alias) {
                errors.push(format!(
                    "{}: skipped {} because its MCP function alias collides",
                    mcp_tool.server, mcp_tool.name
                ));
                continue;
            }
            aliases.insert(
                alias.clone(),
                (mcp_tool.server.clone(), mcp_tool.name.clone()),
            );
            schemas.push(mcp_function_schema(&alias, &mcp_tool));
        }
        *self.mcp_aliases.lock().await = aliases;
        (schemas, errors)
    }

    /// Resolve a model-facing MCP function name to its configured server/tool.
    pub async fn mcp_target(&self, name: &str) -> Option<(String, String)> {
        self.mcp_aliases.lock().await.get(name).cloned()
    }

    /// Human-readable label for events and approval prompts.
    pub async fn display_name(&self, name: &str) -> String {
        self.mcp_target(name)
            .await
            .map(|(server, tool)| format!("{server}/{tool}"))
            .unwrap_or_else(|| name.to_string())
    }

    pub fn risk(&self, name: &str) -> Risk {
        if name.starts_with("mcp__") {
            return Risk::Destructive;
        }
        match name {
            "delete_file"
            | "run_command"
            | "run_background"
            | "process_kill"
            | "git_commit"
            | "mcp_call"
            | "lsp_rename"
            | "lsp_formatting"
            | "lsp_apply_code_action"
            | "apply_workspace_edit"
            | "apply_patch"
            | "run_tests"
            | "git_worktree"
            | "check"
            | "http_request" => Risk::Destructive,
            "write_file" | "append_file" | "edit_file" | "create_dir" | "copy_file"
            | "move_file" | "git_stage" | "git_unstage" | "todo" | "multi_edit" | "remember" => {
                Risk::Write
            }
            _ => Risk::Safe,
        }
    }

    /// Whether a successful call may have changed workspace content.
    pub fn may_modify_workspace(&self, name: &str, args: &Value) -> bool {
        if name.starts_with("mcp__") {
            return true;
        }
        match name {
            "write_file"
            | "append_file"
            | "edit_file"
            | "multi_edit"
            | "delete_file"
            | "copy_file"
            | "move_file"
            | "create_dir"
            | "apply_patch"
            | "apply_workspace_edit"
            | "lsp_apply_code_action"
            | "lsp_formatting"
            | "run_command"
            | "run_background"
            | "run_tests"
            | "check"
            | "mcp_call" => true,
            "git_worktree" => args.get("action").and_then(Value::as_str) == Some("adopt"),
            _ => false,
        }
    }

    pub fn has_project_checks(&self) -> bool {
        !check_commands(&self.workspace).is_empty()
    }

    /// Only these side-effect-free local reads may share a model tool-call batch.
    pub fn is_parallel_safe(&self, name: &str) -> bool {
        matches!(
            name,
            "read_file"
                | "read_many"
                | "list_skills"
                | "read_skill"
                | "list_files"
                | "search"
                | "file_info"
                | "git_status"
                | "git_diff"
                | "git_log"
                | "git_branch"
                | "git_show"
                | "env_info"
        )
    }

    pub fn schemas() -> Vec<Value> {
        vec![
            tool(
                "json_validate",
                "Validate a JSON string (maximum 1 MiB); return valid JSON pretty-printed, or a parse error location.",
                json!({"json": {"type": "string", "maxLength": 1048576}}),
                &["json"],
            ),
            tool(
                "read_file",
                "Read a UTF-8 text file in the workspace, with a 20,000-byte output cap; optionally select a 1-based line range.",
                json!({"path": {"type": "string"}, "start_line": {"type": "integer", "minimum": 1}, "line_count": {"type": "integer", "minimum": 1, "maximum": 1000}}),
                &["path"],
            ),
            tool(
                "list_skills",
                "List workspace Markdown workflow skills and their opening summaries.",
                json!({}),
                &[],
            ),
            tool(
                "read_skill",
                "Read a relevant workspace workflow by its name without the .md suffix.",
                p(&[("name", "string")]),
                &["name"],
            ),
            tool(
                "read_many",
                "Read several text files at once.",
                json!({"paths": {"type": "array", "items": {"type": "string"}}}),
                &["paths"],
            ),
            tool(
                "write_file",
                "Create or overwrite a file.",
                json!({"path": {"type": "string"}, "content": {"type": "string"}}),
                &["path", "content"],
            ),
            tool(
                "append_file",
                "Append text to a file.",
                json!({"path": {"type": "string"}, "text": {"type": "string"}}),
                &["path", "text"],
            ),
            tool(
                "edit_file",
                "Replace the first occurrence of text. Read the file first.",
                json!({"path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}}),
                &["path", "old", "new"],
            ),
            tool(
                "create_dir",
                "Create a directory (and parents).",
                p(&[("path", "string")]),
                &["path"],
            ),
            tool(
                "delete_file",
                "Delete a file in the workspace.",
                p(&[("path", "string")]),
                &["path"],
            ),
            tool(
                "copy_file",
                "Copy a file inside the workspace.",
                json!({"src": {"type": "string"}, "dst": {"type": "string"}}),
                &["src", "dst"],
            ),
            tool(
                "move_file",
                "Move or rename a file inside the workspace.",
                json!({"src": {"type": "string"}, "dst": {"type": "string"}}),
                &["src", "dst"],
            ),
            tool(
                "list_files",
                "List a directory (default: workspace root).",
                p(&[("path", "string")]),
                &[],
            ),
            tool(
                "search",
                "Find lines containing a substring in text files.",
                json!({"pattern": {"type": "string"}, "path": {"type": "string"}}),
                &["pattern"],
            ),
            tool(
                "file_info",
                "Show size and kind of a file.",
                p(&[("path", "string")]),
                &["path"],
            ),
            tool(
                "run_command",
                "Run a shell command in the workspace. Needs approval.",
                p(&[("command", "string")]),
                &["command"],
            ),
            tool(
                "git_worktree",
                "Create, list, or remove worktrees; adopt a reviewed DCode delegate branch into the parent as staged changes, without committing.",
                json!({"action": {"type": "string", "enum": ["add", "list", "remove", "adopt"]}, "path": {"type": "string"}, "branch": {"type": "string"}}),
                &["action"],
            ),
            tool(
                "remember",
                "Append a durable fact to project memory (.dcode/memory.md).",
                json!({"text": {"type": "string"}}),
                &["text"],
            ),
            tool(
                "check",
                "Run detected format, lint and test checks; return per-step pass/fail.",
                json!({}),
                &[],
            ),
            tool(
                "apply_patch",
                "Apply a unified diff inside the workspace with git apply.",
                json!({"patch": {"type": "string"}}),
                &["patch"],
            ),
            tool(
                "run_tests",
                "Run the project test command and return pass/fail plus output.",
                json!({"command": {"type": "string"}, "timeout": {"type": "integer"}}),
                &[],
            ),
            tool(
                "git_status",
                "Show short git status for the workspace.",
                json!({}),
                &[],
            ),
            tool(
                "git_diff",
                "Show a bounded git diff summary or unified diff; scope is unstaged by default.",
                json!({
                    "format": {"type": "string", "enum": ["stat", "unified"]},
                    "scope": {"type": "string", "enum": ["unstaged", "staged"]},
                    "max_output": {"type": "integer", "minimum": 12, "maximum": 20000}
                }),
                &[],
            ),
            tool(
                "git_log",
                "Show recent commits.",
                json!({"n": {"type": "integer"}}),
                &[],
            ),
            tool(
                "git_branch",
                "Show the current branch and local branches.",
                json!({}),
                &[],
            ),
            tool(
                "git_show",
                "Show a commit summary.",
                json!({"ref": {"type": "string"}}),
                &[],
            ),
            tool(
                "git_stage",
                "Stage workspace files.",
                json!({"paths": {"type": "array", "items": {"type": "string"}}}),
                &["paths"],
            ),
            tool(
                "git_unstage",
                "Unstage workspace files.",
                json!({"paths": {"type": "array", "items": {"type": "string"}}}),
                &["paths"],
            ),
            tool(
                "git_commit",
                "Create a commit from staged changes.",
                p(&[("message", "string")]),
                &["message"],
            ),
            tool(
                "env_info",
                "Show workspace, model and policy settings.",
                json!({}),
                &[],
            ),
            tool(
                "http_request",
                "Send an HTTP request with method, headers and JSON or raw body.",
                json!({"url": {"type": "string"}, "method": {"type": "string"}, "headers": {"type": "object"}, "body": {"type": "string"}, "json": {}}),
                &["url"],
            ),
            tool(
                "web_fetch",
                "Fetch an http/https URL and strip HTML to text.",
                p(&[("url", "string")]),
                &["url"],
            ),
            tool(
                "browser_open",
                "Disabled: headless browser requests cannot yet be restricted to safe egress; use web_fetch for allowlisted URLs.",
                json!({"url": {"type": "string"}}),
                &["url"],
            ),
            tool(
                "web_search",
                "Search the web via DuckDuckGo Instant Answer.",
                p(&[("query", "string")]),
                &["query"],
            ),
            tool(
                "mcp_tools",
                "List tools from configured MCP servers.",
                json!({"server": {"type": "string"}}),
                &[],
            ),
            tool(
                "mcp_call",
                "Call a tool on a configured MCP server. Needs approval.",
                json!({"server": {"type": "string"}, "tool": {"type": "string"}, "arguments": {"type": "object"}}),
                &["server", "tool"],
            ),
            tool(
                "lsp_definition",
                "Find a symbol definition via configured LSP server.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}}),
                &["path", "line", "character"],
            ),
            tool(
                "lsp_references",
                "Find symbol references via configured LSP server.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}}),
                &["path", "line", "character"],
            ),
            tool(
                "lsp_symbols",
                "List document/workspace symbols via configured LSP server.",
                json!({"path": {"type": "string"}, "query": {"type": "string"}}),
                &[],
            ),
            tool(
                "lsp_workspace_symbols",
                "Search workspace symbols by name via a configured LSP server.",
                json!({"query": {"type": "string"}, "server": {"type": "string"}}),
                &["query"],
            ),
            tool(
                "lsp_hover",
                "Hover docs for a symbol via configured LSP server.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}}),
                &["path", "line", "character"],
            ),
            tool(
                "lsp_completion",
                "Completion candidates at a position via configured LSP server.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}}),
                &["path", "line", "character"],
            ),
            tool(
                "lsp_diagnostics",
                "Pull diagnostics for a file via configured LSP server.",
                json!({"path": {"type": "string"}}),
                &["path"],
            ),
            tool(
                "lsp_code_actions",
                "List LSP code actions for a range. Actions may include edits for apply_workspace_edit.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}, "end_line": {"type": "integer"}, "end_character": {"type": "integer"}, "diagnostics": {"type": "array", "items": {"type": "object"}}}),
                &["path", "line", "character"],
            ),
            tool(
                "lsp_rename",
                "Compute a workspace edit for renaming a symbol. Does not apply edits.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}, "new_name": {"type": "string"}}),
                &["path", "line", "character", "new_name"],
            ),
            tool(
                "lsp_formatting",
                "Format a file through the configured LSP server and apply the edits.",
                json!({"path": {"type": "string"}, "tab_size": {"type": "integer"}, "insert_spaces": {"type": "boolean"}}),
                &["path"],
            ),
            tool(
                "lsp_apply_code_action",
                "Apply the first preferred LSP code action (or match a title) and its edits.",
                json!({"path": {"type": "string"}, "line": {"type": "integer"}, "character": {"type": "integer"}, "title": {"type": "string"}}),
                &["path", "line", "character"],
            ),
            tool(
                "apply_workspace_edit",
                "Apply a LSP WorkspaceEdit (changes or documentChanges) to workspace files.",
                json!({"edit": {"type": "object"}}),
                &["edit"],
            ),
            tool(
                "semantic_search",
                "Rank workspace files by query terms and return matching snippets.",
                json!({"query": {"type": "string"}, "limit": {"type": "integer"}}),
                &["query"],
            ),
            tool(
                "parallel",
                "Run several read-only child agents concurrently.",
                json!({"prompts": {"type": "array", "items": {"type": "string"}}, "limit": {"type": "integer"}}),
                &["prompts"],
            ),
            tool(
                "run_background",
                "Start a shell command in the background. Returns an id and log path.",
                p(&[("command", "string")]),
                &["command"],
            ),
            tool(
                "process_output",
                "Read a background process status and log output.",
                json!({"id": {"type": "string"}, "tail": {"type": "integer"}}),
                &["id"],
            ),
            tool(
                "process_wait",
                "Wait up to timeout_ms (default 10000, maximum 60000) for a background process to exit; tail controls returned log bytes (default 20000, maximum 50000). Timeout leaves the process running.",
                json!({"id": {"type": "string"}, "timeout_ms": {"type": "integer", "minimum": 1, "maximum": 60000}, "tail": {"type": "integer", "minimum": 0, "maximum": 50000}}),
                &["id"],
            ),
            tool(
                "process_list",
                "List background processes in this session.",
                json!({}),
                &[],
            ),
            tool(
                "process_kill",
                "Stop a background process by id.",
                p(&[("id", "string")]),
                &["id"],
            ),
            tool(
                "multi_edit",
                "Apply several exact text replacements to one file atomically.",
                json!({
                    "path": {"type": "string"},
                    "edits": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "old": {"type": "string"},
                                "new": {"type": "string"}
                            },
                            "required": ["old", "new"]
                        }
                    }
                }),
                &["path", "edits"],
            ),
            tool(
                "todo",
                "Read or replace the workspace todo list. Omit items to read.",
                json!({
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": {"type": "string"},
                                "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                            },
                            "required": ["content"]
                        }
                    }
                }),
                &[],
            ),
            tool(
                "delegate",
                "Run a child agent for a subtask. isolate=true gives it a git worktree with write access.",
                json!({"prompt": {"type": "string"}, "isolate": {"type": "boolean"}}),
                &["prompt"],
            ),
        ]
    }

    pub async fn execute(&self, name: &str, args: &Value) -> Result<String> {
        if name.starts_with("mcp__") {
            if self.mcp_call_denied(args) {
                return Err(anyhow!("MCP tool denied by mcp_call policy"));
            }
            let (server, tool) = self
                .mcp_target(name)
                .await
                .ok_or_else(|| anyhow!("unknown MCP tool: {name}"))?;
            return self
                .integrations
                .mcp_call(
                    &self.config,
                    &json!({"server": server, "tool": tool, "arguments": args}),
                )
                .await;
        }
        match name {
            "json_validate" => validate_json_argument(str_arg(args, "json")?),
            "list_skills" => {
                let skills = load_workspace_skills(&self.workspace);
                if skills.is_empty() {
                    Ok("no workspace skills found".into())
                } else {
                    Ok(skills
                        .iter()
                        .map(|(name, body)| {
                            let summary = body
                                .lines()
                                .find(|line| !line.trim().is_empty())
                                .unwrap_or("");
                            format!("{name}: {}", cap(summary, 240))
                        })
                        .collect::<Vec<_>>()
                        .join("\n"))
                }
            }
            "read_skill" => Ok(read_workspace_skill(
                &self.workspace,
                str_arg(args, "name")?,
            )?),
            "read_file" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                let start_line = optional_bounded_u64(args, "start_line", 1, u64::MAX)?;
                let line_count = optional_bounded_u64(args, "line_count", 1, 1000)?;
                let ranged = args.get("start_line").is_some() || args.get("line_count").is_some();
                read_file_bounded(
                    &path,
                    start_line.unwrap_or(1),
                    line_count.unwrap_or(200),
                    ranged,
                )
                .await
            }
            "read_many" => {
                let paths = args
                    .get("paths")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("paths must be an array"))?;
                let mut out = String::new();
                for p in paths {
                    let Some(rel) = p.as_str() else { continue };
                    let path = self.safe_path(rel)?;
                    out.push_str(&format!("--- {rel} ---\n"));
                    out.push_str(&cap(&tokio::fs::read_to_string(&path).await?, 6000));
                    out.push('\n');
                }
                Ok(cap(&out, 24000))
            }
            "write_file" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                self.ensure_parent(&path).await?;
                let content = str_arg(args, "content")?;
                self.atomic_write(&path, content.as_bytes()).await?;
                Ok(format!("wrote {}", path.display()))
            }
            "append_file" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                self.ensure_parent(&path).await?;
                let mut file = tokio::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .await?;
                use tokio::io::AsyncWriteExt;
                file.write_all(str_arg(args, "text")?.as_bytes()).await?;
                Ok(format!("appended to {}", path.display()))
            }
            "edit_file" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                let old = str_arg(args, "old")?;
                let new = str_arg(args, "new")?;
                let text = tokio::fs::read_to_string(&path).await?;
                let Some(pos) = text.find(old) else {
                    return Err(anyhow!("old text not found"));
                };
                let mut out = String::with_capacity(text.len() + new.len());
                out.push_str(&text[..pos]);
                out.push_str(new);
                out.push_str(&text[pos + old.len()..]);
                self.atomic_write(&path, out.as_bytes()).await?;
                Ok(format!("edited {}", path.display()))
            }
            "create_dir" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                tokio::fs::create_dir_all(&path).await?;
                Ok(format!("created {}", path.display()))
            }
            "delete_file" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                tokio::fs::remove_file(&path).await?;
                Ok(format!("deleted {}", path.display()))
            }
            "copy_file" => {
                let src = self.safe_path(str_arg(args, "src")?)?;
                let dst = self.safe_path(str_arg(args, "dst")?)?;
                self.ensure_parent(&dst).await?;
                tokio::fs::copy(&src, &dst).await?;
                Ok(format!("copied -> {}", dst.display()))
            }
            "move_file" => {
                let src = self.safe_path(str_arg(args, "src")?)?;
                let dst = self.safe_path(str_arg(args, "dst")?)?;
                self.ensure_parent(&dst).await?;
                tokio::fs::rename(&src, &dst).await?;
                Ok(format!("moved -> {}", dst.display()))
            }
            "list_files" => {
                let rel = opt_str(args, "path").unwrap_or(".");
                let dir = self.safe_path(rel)?;
                let mut rd = tokio::fs::read_dir(&dir).await?;
                let mut names = Vec::new();
                while let Some(entry) = rd.next_entry().await? {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    names.push(if entry.file_type().await?.is_dir() {
                        format!("{name}/")
                    } else {
                        name
                    });
                }
                names.sort();
                Ok(names.join("\n"))
            }
            "search" => {
                let pattern = str_arg(args, "pattern")?;
                let root = self.safe_path(opt_str(args, "path").unwrap_or("."))?;
                let mut hits = Vec::new();
                if root.is_file() {
                    let base = root.parent().unwrap_or(&root);
                    search_file(base, &root, pattern, &mut hits);
                } else {
                    walk(&root, &root, pattern, &mut hits, 0);
                }
                hits.truncate(200);
                Ok(if hits.is_empty() {
                    "no matches".into()
                } else {
                    hits.join("\n")
                })
            }
            "file_info" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                let meta = tokio::fs::metadata(&path).await?;
                Ok(format!(
                    "path: {}\nbytes: {}\ndir: {}",
                    path.display(),
                    meta.len(),
                    meta.is_dir()
                ))
            }
            "run_command" => {
                let cmd = str_arg(args, "command")?;
                let timeout = Duration::from_secs(self.config.command_timeout_secs.max(1));
                let out = self
                    .execute_shell_script(
                        cmd,
                        timeout,
                        format!("command timed out after {}s", timeout.as_secs()),
                    )
                    .await?;
                let mut s = format!("exit code: {}\n", out.exit_code);
                s.push_str(&out.stdout);
                s.push_str(&out.stderr);
                Ok(cap(&s, 20000))
            }
            "git_worktree" => {
                let action = str_arg(args, "action")?;
                match action {
                    "list" => self.git(&["worktree", "list", "--porcelain"]).await,
                    "add" => {
                        let path = self.safe_path(str_arg(args, "path")?)?;
                        let path = path.to_string_lossy().to_string();
                        match opt_str(args, "branch") {
                            Some(branch) => {
                                self.git(&["worktree", "add", &path, "-b", branch]).await
                            }
                            None => self.git(&["worktree", "add", &path]).await,
                        }
                    }
                    "remove" => {
                        let path = self.safe_path(str_arg(args, "path")?)?;
                        let path = path.to_string_lossy().to_string();
                        self.git(&["worktree", "remove", &path, "--force"]).await
                    }
                    "adopt" => self.adopt_worktree(str_arg(args, "branch")?).await,
                    other => Err(anyhow!("unknown worktree action: {other}")),
                }
            }
            "remember" => {
                let text = str_arg(args, "text")?.trim();
                if text.is_empty() {
                    return Err(anyhow!("text required"));
                }
                self.safe_path(".dcode/memory.md")?;
                let (lines, added) = dcode_core::append_project_memory(&self.workspace, text)?;
                if !added {
                    return Ok("already remembered".to_string());
                }
                Ok(format!("remembered ({lines} lines)"))
            }
            "check" => {
                let steps = check_commands(&self.workspace);
                if steps.is_empty() {
                    return Err(anyhow!("no check commands detected"));
                }
                let mut reports = Vec::new();
                for (name, command) in steps {
                    let out = self
                        .execute_shell_script(
                            command,
                            Duration::from_secs(300),
                            "timed out after 300s".into(),
                        )
                        .await;
                    let (passed, text) = match out {
                        Ok(out) => {
                            let mut text = out.stdout;
                            text.push_str(&out.stderr);
                            (out.exit_code == 0, text)
                        }
                        Err(error) => (false, error.to_string()),
                    };
                    reports.push(json!({
                        "name": name,
                        "command": command,
                        "passed": passed,
                        "output": cap(text.trim(), 4000)
                    }));
                }
                let passed = reports.iter().all(|report| report["passed"] == true);
                Ok(json!({"passed": passed, "steps": reports}).to_string())
            }
            "apply_patch" => {
                let patch = str_arg(args, "patch")?;
                self.git_stdin(&["apply", "--check", "-"], patch.as_bytes())
                    .await?;
                self.git_stdin(&["apply", "-"], patch.as_bytes()).await?;
                Ok("applied patch".to_string())
            }
            "run_tests" => {
                let command = match opt_str(args, "command") {
                    Some(command) => command.to_string(),
                    None => detect_test_command(&self.workspace)
                        .ok_or_else(|| anyhow!("no test command detected"))?
                        .to_string(),
                };
                let timeout = args
                    .get("timeout")
                    .and_then(Value::as_u64)
                    .unwrap_or(180)
                    .clamp(5, 900);
                let out = self
                    .execute_shell_script(
                        &command,
                        Duration::from_secs(timeout),
                        format!("tests timed out after {timeout}s"),
                    )
                    .await?;
                let mut text = out.stdout.clone();
                text.push_str(&out.stderr);
                Ok(json!({
                    "command": command,
                    "exit_code": out.exit_code,
                    "passed": out.exit_code == 0,
                    "output": cap(text.trim(), 8000)
                })
                .to_string())
            }
            "git_status" => self.git(&["status", "--short"]).await,
            "git_diff" => {
                let format = optional_string(args, "format", "stat")?;
                let scope = optional_string(args, "scope", "unstaged")?;
                if !matches!(format, "stat" | "unified") {
                    return Err(anyhow!("format must be stat or unified"));
                }
                if !matches!(scope, "staged" | "unstaged") {
                    return Err(anyhow!("scope must be staged or unstaged"));
                }
                let max_output =
                    optional_bounded_u64(args, "max_output", 12, 20000)?.unwrap_or(10000) as usize;
                let mut command_args = vec![
                    "diff".to_string(),
                    "--no-ext-diff".into(),
                    "--no-textconv".into(),
                ];
                if scope == "staged" {
                    command_args.push("--cached".into());
                }
                if format == "stat" {
                    command_args.push("--stat".into());
                }
                if !self.config.sandbox_commands
                    && installed_shell_runner(&self.workspace).is_some()
                {
                    let mut script = String::from("GIT_OPTIONAL_LOCKS=0 git");
                    for arg in &command_args {
                        script.push(' ');
                        script.push_str(&shell_quote_argument(arg));
                    }
                    let out = self
                        .execute_shell_script_at(
                            &self.workspace,
                            &script,
                            Duration::from_secs(30),
                            format!("git {} timed out after 30 seconds", command_args.join(" ")),
                        )
                        .await?;
                    let mut text = out.stdout;
                    if !out.stderr.is_empty() {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(&out.stderr);
                    }
                    if out.exit_code != 0 {
                        return Err(anyhow!(
                            "git {} failed (exit {}): {}",
                            command_args.join(" "),
                            out.exit_code,
                            text.trim()
                        ));
                    }
                    if text.trim().is_empty() {
                        text = "(clean)".into();
                    }
                    if text.len() > max_output {
                        let marker = " [truncated]";
                        let mut keep = max_output.saturating_sub(marker.len());
                        while keep > 0 && !text.is_char_boundary(keep) {
                            keep -= 1;
                        }
                        text.truncate(keep);
                        text.push_str(marker);
                    }
                    return Ok(text);
                }
                let mut command = tokio::process::Command::new("git");
                command
                    .args(&command_args)
                    .current_dir(&self.workspace)
                    .env("GIT_OPTIONAL_LOCKS", "0")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                let mut child = command.spawn()?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| anyhow!("git stdout unavailable"))?;
                let stderr = child
                    .stderr
                    .take()
                    .ok_or_else(|| anyhow!("git stderr unavailable"))?;
                let (cap_tx, mut cap_rx) = tokio::sync::oneshot::channel();
                let out_task = tokio::spawn(read_capped_stream(stdout, max_output, Some(cap_tx)));
                let err_task = tokio::spawn(read_capped_stream(stderr, max_output, None));
                let mut capped = false;
                let status = tokio::select! {
                    result = tokio::time::timeout(Duration::from_secs(30), child.wait()) => {
                        match result {
                            Ok(status) => status?,
                            Err(_) => {
                                let _ = child.kill().await;
                                child.wait().await?;
                                return Err(anyhow!("git {} timed out after 30 seconds", command_args.join(" ")));
                            }
                        }
                    },
                    result = &mut cap_rx => {
                        if result.is_ok() {
                            match child.try_wait()? {
                                Some(status) => status,
                                None => {
                                    child.kill().await?;
                                    capped = true;
                                    child.wait().await?
                                }
                            }
                        } else {
                            match tokio::time::timeout(Duration::from_secs(30), child.wait()).await {
                                Ok(status) => status?,
                                Err(_) => {
                                    let _ = child.kill().await;
                                    child.wait().await?;
                                    return Err(anyhow!("git {} timed out after 30 seconds", command_args.join(" ")));
                                }
                            }
                        }
                    }
                };
                let (out, out_truncated) = out_task.await??;
                let (err, err_truncated) = err_task.await??;
                let mut text = out;
                if !err.is_empty() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&err);
                }
                let truncated = out_truncated || err_truncated;
                if !status.success() && !capped {
                    return Err(anyhow!(
                        "git {} failed ({}): {}{}",
                        command_args.join(" "),
                        status,
                        text,
                        if truncated {
                            " [diagnostic truncated]"
                        } else {
                            ""
                        }
                    ));
                }
                let mut truncated = truncated;
                if text.len() > max_output {
                    truncated = true;
                }
                if text.trim().is_empty() {
                    text = "(clean)".into();
                }
                if truncated {
                    let marker = " [truncated]";
                    let keep = max_output - marker.len();
                    while text.len() > keep {
                        text.pop();
                    }
                    text.push_str(marker);
                }
                Ok(text)
            }
            "git_log" => {
                let n = args
                    .get("n")
                    .and_then(Value::as_u64)
                    .unwrap_or(10)
                    .clamp(1, 100);
                self.git_argv(vec!["log".into(), "--oneline".into(), format!("-n{n}")])
                    .await
            }
            "git_branch" => {
                let mut out = String::from("current: ");
                out.push_str(&self.git(&["branch", "--show-current"]).await?);
                out.push_str("\nbranches:\n");
                out.push_str(
                    &self
                        .git(&["branch", "--list", "--format=%(refname:short)"])
                        .await?,
                );
                Ok(cap(&out, 10000))
            }
            "git_show" => {
                let reference = opt_str(args, "ref").unwrap_or("HEAD");
                if reference.contains(' ') {
                    return Err(anyhow!("invalid ref"));
                }
                self.git_argv(vec![
                    "show".into(),
                    "--stat".into(),
                    "--oneline".into(),
                    reference.into(),
                ])
                .await
            }
            "git_stage" | "git_unstage" => {
                let paths = args
                    .get("paths")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("paths must be an array"))?;
                let mut argv: Vec<String> = if name == "git_stage" {
                    vec!["add".into(), "--".into()]
                } else {
                    vec!["restore".into(), "--staged".into(), "--".into()]
                };
                for value in paths {
                    let rel = value
                        .as_str()
                        .ok_or_else(|| anyhow!("path must be a string"))?;
                    self.safe_path(rel)?;
                    argv.push(rel.to_string());
                }
                if argv.len() == 2 || (name == "git_unstage" && argv.len() == 3) {
                    return Err(anyhow!("no paths given"));
                }
                self.git_argv(argv).await
            }
            "git_commit" => {
                let message = str_arg(args, "message")?;
                if message.trim().is_empty() {
                    return Err(anyhow!("commit message is empty"));
                }
                self.git_argv(vec!["commit".into(), "-m".into(), message.into()])
                    .await
            }
            "web_fetch" => self.integrations.web_fetch(&self.config, args).await,
            "http_request" => self.integrations.http_request(&self.config, args).await,
            "browser_open" => self.integrations.browser_open(&self.config, args).await,
            "web_search" => self.integrations.web_search(args).await,
            "mcp_tools" | "mcp_call" => {
                if self.mcp_call_denied(args) {
                    Err(anyhow!("MCP tool denied by mcp_call policy"))
                } else if name == "mcp_tools" {
                    self.integrations.mcp_tools(&self.config, args).await
                } else {
                    self.integrations.mcp_call(&self.config, args).await
                }
            }
            "lsp_definition" => self.integrations.lsp_definition(&self.config, args).await,
            "lsp_references" => self.integrations.lsp_references(&self.config, args).await,
            "lsp_symbols" => self.integrations.lsp_symbols(&self.config, args).await,
            "lsp_workspace_symbols" => {
                self.integrations
                    .lsp_workspace_symbols(&self.config, args)
                    .await
            }
            "lsp_hover" => self.integrations.lsp_hover(&self.config, args).await,
            "lsp_completion" => self.integrations.lsp_completion(&self.config, args).await,
            "lsp_diagnostics" => self.integrations.lsp_diagnostics(&self.config, args).await,
            "lsp_code_actions" => self.integrations.lsp_code_actions(&self.config, args).await,
            "lsp_rename" => self.integrations.lsp_rename(&self.config, args).await,
            "lsp_formatting" => self.integrations.lsp_formatting(&self.config, args).await,
            "lsp_apply_code_action" => {
                self.integrations
                    .lsp_apply_code_action(&self.config, args)
                    .await
            }
            "apply_workspace_edit" => {
                self.integrations
                    .apply_workspace_edit(&self.config, args)
                    .await
            }
            "semantic_search" => self.integrations.semantic_search(&self.config, args).await,
            "run_background" => {
                let cmd = str_arg(args, "command")?;
                let dir = background_log_directory(&self.workspace)?;
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_millis())
                    .unwrap_or(0);
                let (id, log, log_file) = create_background_log(&dir, millis).await?;
                let mut process = if self.config.sandbox_commands {
                    require_command_sandbox()?;
                    let ws = self.workspace.to_string_lossy().into_owned();
                    let args = vec![
                        "--ro-bind".into(),
                        "/".into(),
                        "/".into(),
                        "--tmpfs".into(),
                        "/tmp".into(),
                        "--dev".into(),
                        "/dev".into(),
                        "--proc".into(),
                        "/proc".into(),
                        "--bind".into(),
                        ws.clone(),
                        ws.clone(),
                        "--unshare-all".into(),
                        "--die-with-parent".into(),
                        "--chdir".into(),
                        ws,
                        "sh".into(),
                        "-c".into(),
                        cmd.into(),
                    ];
                    spawn_process(
                        "/usr/bin/bwrap",
                        &args,
                        &HashMap::new(),
                        &self.workspace,
                        ProcessMode::Background,
                    )
                    .await?
                } else {
                    spawn_shell_process(cmd, &self.workspace, ProcessMode::Background).await?
                };
                let stdin = process.stdin.take();
                let log_file = Arc::new(Mutex::new(log_file));
                let log_truncated = Arc::new(AtomicBool::new(false));
                let log_failed = Arc::new(AtomicBool::new(false));
                let mut output_tasks = vec![tokio::spawn(copy_process_output(
                    process.stdout,
                    log_file.clone(),
                    log_truncated.clone(),
                    log_failed.clone(),
                ))];
                if let Some(stderr) = process.stderr {
                    output_tasks.push(tokio::spawn(copy_process_output(
                        stderr,
                        log_file,
                        log_truncated.clone(),
                        log_failed.clone(),
                    )));
                }
                self.processes.lock().await.insert(
                    id.clone(),
                    Background {
                        control: process.control,
                        _stdin: stdin,
                        log: log.clone(),
                        log_truncated,
                        log_failed,
                        command: cmd.to_string(),
                        started: Instant::now(),
                        output_tasks,
                    },
                );
                Ok(json!({"id": id, "log": log.display().to_string()}).to_string())
            }
            "process_output" => {
                let id = str_arg(args, "id")?;
                let mut map = self.processes.lock().await;
                let Some(bg) = map.get_mut(id) else {
                    return Err(anyhow!("no background process: {id}"));
                };
                let status = bg.control.try_wait().await?;
                let state = match status {
                    Some(code) => format!("exited {code}"),
                    None => "running".into(),
                };
                let log = bg.log.clone();
                let started = bg.started.elapsed().as_secs();
                let log_truncated = bg.log_truncated.clone();
                let log_failed = bg.log_failed.clone();
                drop(map);
                let tail = args
                    .get("tail")
                    .and_then(Value::as_u64)
                    .unwrap_or(20_000)
                    .min(50_000) as usize;
                let mut text = String::new();
                if log_truncated.load(Ordering::Relaxed) {
                    text.push_str("[earlier process output truncated after 1 MiB]\n");
                }
                if log_failed.load(Ordering::Relaxed) {
                    text.push_str("[process output log write failed; output may be incomplete]\n");
                }
                text.push_str(&read_log_tail(&log, tail).await);
                Ok(cap(&format!("{id} · {state} · {started}s\n{text}"), 50_000))
            }
            "process_wait" => {
                let id = str_arg(args, "id")?;
                let timeout_ms = args
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(10_000)
                    .clamp(1, 60_000);
                let tail = args
                    .get("tail")
                    .and_then(Value::as_u64)
                    .unwrap_or(20_000)
                    .min(50_000) as usize;
                let started = Instant::now();
                let deadline = started + Duration::from_millis(timeout_ms);
                let (log, process_started, first_status, log_truncated, log_failed) = {
                    let mut map = self.processes.lock().await;
                    let Some(bg) = map.get_mut(id) else {
                        return Err(anyhow!("no background process: {id}"));
                    };
                    let first_status = bg.control.try_wait().await?;
                    (
                        bg.log.clone(),
                        bg.started,
                        first_status,
                        bg.log_truncated.clone(),
                        bg.log_failed.clone(),
                    )
                };
                let exit_code = if let Some(code) = first_status {
                    Some(code)
                } else {
                    loop {
                        let status = {
                            let mut map = self.processes.lock().await;
                            let Some(bg) = map.get_mut(id) else {
                                return Err(anyhow!("no background process: {id}"));
                            };
                            bg.control.try_wait().await?
                        };
                        if let Some(code) = status {
                            break Some(code);
                        }
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break None;
                        }
                        tokio::time::sleep(remaining.min(Duration::from_millis(100))).await;
                    }
                };
                if exit_code.is_some() {
                    let tasks = {
                        let mut map = self.processes.lock().await;
                        map.get_mut(id)
                            .map(|bg| std::mem::take(&mut bg.output_tasks))
                            .unwrap_or_default()
                    };
                    finish_process_output_tasks(tasks, deadline).await;
                }
                let elapsed_secs = process_started.elapsed().as_secs();
                let mut output = String::new();
                if log_truncated.load(Ordering::Relaxed) {
                    output.push_str("[earlier process output truncated after 1 MiB]\n");
                }
                if log_failed.load(Ordering::Relaxed) {
                    output
                        .push_str("[process output log write failed; output may be incomplete]\n");
                }
                output.push_str(&read_log_tail(&log, tail).await);
                let timed_out = exit_code.is_none();
                Ok(json!({
                    "id": id,
                    "state": if timed_out { "running" } else { "exited" },
                    "timed_out": timed_out,
                    "exit_code": exit_code,
                    "success": exit_code.map(|code| code == 0),
                    "waited_ms": started.elapsed().as_millis(),
                    "elapsed_secs": elapsed_secs,
                    "output": output,
                })
                .to_string())
            }
            "process_list" => {
                let mut map = self.processes.lock().await;
                if map.is_empty() {
                    return Ok("no background processes".into());
                }
                let mut out = String::new();
                for (id, bg) in map.iter_mut() {
                    let state = match bg.control.try_wait().await? {
                        Some(code) => format!("exited {code}"),
                        None => "running".into(),
                    };
                    out.push_str(&format!(
                        "{id} · {state} · {}s · {}\n",
                        bg.started.elapsed().as_secs(),
                        bg.command
                    ));
                }
                Ok(out.trim_end().to_string())
            }
            "process_kill" => {
                let id = str_arg(args, "id")?;
                let Some(mut bg) = self.processes.lock().await.remove(id) else {
                    return Err(anyhow!("no background process: {id}"));
                };
                bg.control.kill().await?;
                let _ = bg.control.wait().await;
                Ok(format!("killed {id}"))
            }
            "multi_edit" => {
                let path = self.safe_path(str_arg(args, "path")?)?;
                let edits = args
                    .get("edits")
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("edits must be an array"))?;
                let mut text = tokio::fs::read_to_string(&path).await?;
                for (index, edit) in edits.iter().enumerate() {
                    let old = edit.get("old").and_then(Value::as_str).unwrap_or("");
                    let new = edit.get("new").and_then(Value::as_str).unwrap_or("");
                    if old.is_empty() {
                        return Err(anyhow!("edit {index}: old text is empty"));
                    }
                    if !text.contains(old) {
                        return Err(anyhow!("edit {index}: old text not found"));
                    }
                    text = text.replacen(old, new, 1);
                }
                self.atomic_write(&path, text.as_bytes()).await?;
                Ok(format!(
                    "applied {} edits to {}",
                    edits.len(),
                    path.display()
                ))
            }
            "todo" => {
                let path = self.safe_path(".dcode/todos.json")?;
                if let Some(items) = args.get("items").and_then(Value::as_array) {
                    let clean: Vec<Value> = items
                        .iter()
                        .filter_map(|item| {
                            let content = item.get("content").and_then(Value::as_str)?.trim();
                            if content.is_empty() {
                                return None;
                            }
                            let status = match item.get("status").and_then(Value::as_str) {
                                Some("completed") => "completed",
                                Some("in_progress") => "in_progress",
                                _ => "pending",
                            };
                            Some(json!({"content": content, "status": status}))
                        })
                        .collect();
                    self.ensure_parent(&path).await?;
                    let body = serde_json::to_string_pretty(&json!({"items": clean}))?;
                    self.atomic_write(&path, body.as_bytes()).await?;
                    Ok(format!("todo list updated ({} items)", clean.len()))
                } else {
                    match tokio::fs::read_to_string(&path).await {
                        Ok(text) => {
                            let value: Value = serde_json::from_str(&text)
                                .unwrap_or_else(|_| json!({"items": []}));
                            let items = value
                                .get("items")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            Ok(render_todos(&items))
                        }
                        Err(_) => Ok("no todos".into()),
                    }
                }
            }
            "env_info" => Ok(format!(
                "workspace: {}\nmodel: {}\nauto_approve: {}\ndenied: {:?}",
                self.workspace.display(),
                self.config.model,
                self.config.auto_approve,
                self.config.denied
            )),
            other => Err(anyhow!("unknown tool: {other}")),
        }
    }

    async fn git(&self, args: &[&str]) -> Result<String> {
        self.git_argv(args.iter().map(|s| s.to_string()).collect())
            .await
    }

    async fn git_argv(&self, args: Vec<String>) -> Result<String> {
        if !self.config.sandbox_commands && installed_shell_runner(&self.workspace).is_some() {
            let script = std::iter::once("git".to_string())
                .chain(args.iter().map(|arg| shell_quote_argument(arg)))
                .collect::<Vec<_>>()
                .join(" ");
            let out = self
                .execute_shell_script_at(
                    &self.workspace,
                    &script,
                    Duration::from_secs(60),
                    format!("git {} timed out after 60 seconds", args.join(" ")),
                )
                .await?;
            let mut text = out.stdout;
            text.push_str(&out.stderr);
            if out.exit_code != 0 {
                return Err(anyhow!(
                    "git {} failed (exit {}): {}",
                    args.join(" "),
                    out.exit_code,
                    text.trim()
                ));
            }
            return Ok(cap(
                if text.trim().is_empty() {
                    "(clean)"
                } else {
                    &text
                },
                10000,
            ));
        }
        let out = tokio::process::Command::new("git")
            .args(&args)
            .current_dir(&self.workspace)
            .output()
            .await?;
        let status = out.status;
        let mut s = String::new();
        s.push_str(&String::from_utf8_lossy(&out.stdout));
        s.push_str(&String::from_utf8_lossy(&out.stderr));
        if !status.success() {
            return Err(anyhow!(
                "git {} failed ({}): {}",
                args.join(" "),
                status,
                s.trim()
            ));
        }
        Ok(cap(if s.trim().is_empty() { "(clean)" } else { &s }, 10000))
    }

    async fn git_stdin(&self, args: &[&str], input: &[u8]) -> Result<String> {
        if !self.config.sandbox_commands && installed_shell_runner(&self.workspace).is_some() {
            let sequence = BACKGROUND_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let input_path = self.workspace.join(format!(
                ".dcode-git-input-{}-{sequence}.patch",
                std::process::id()
            ));
            tokio::fs::write(&input_path, input).await?;
            let input_path = input_path.to_string_lossy().into_owned();
            let script =
                std::iter::once("git".to_string())
                    .chain(args.iter().map(|arg| {
                        shell_quote_argument(if *arg == "-" { &input_path } else { arg })
                    }))
                    .collect::<Vec<_>>()
                    .join(" ");
            let result = self
                .execute_shell_script_at(
                    &self.workspace,
                    &script,
                    Duration::from_secs(60),
                    format!("git {} timed out after 60 seconds", args.join(" ")),
                )
                .await;
            let _ = tokio::fs::remove_file(&input_path).await;
            let out = result?;
            let mut text = out.stdout;
            text.push_str(&out.stderr);
            if out.exit_code != 0 {
                return Err(anyhow!("git {}: {}", args.join(" "), text.trim()));
            }
            return Ok(cap(text.trim(), 4000).to_string());
        }
        use tokio::io::AsyncWriteExt;
        let mut child = tokio::process::Command::new("git")
            .args(args)
            .current_dir(&self.workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input).await?;
        }
        let out = child.wait_with_output().await?;
        let mut s = String::from_utf8_lossy(&out.stdout).to_string();
        s.push_str(&String::from_utf8_lossy(&out.stderr));
        if !out.status.success() {
            return Err(anyhow!("git {}: {}", args.join(" "), s.trim()));
        }
        Ok(cap(s.trim(), 4000).to_string())
    }

    async fn checked_git_at(&self, cwd: &Path, args: Vec<String>) -> Result<String> {
        if !self.config.sandbox_commands && installed_shell_runner(&self.workspace).is_some() {
            let script = std::iter::once("git".to_string())
                .chain(args.iter().map(|arg| shell_quote_argument(arg)))
                .collect::<Vec<_>>()
                .join(" ");
            let out = self
                .execute_shell_script_at(
                    cwd,
                    &script,
                    Duration::from_secs(60),
                    format!("git {} timed out after 60 seconds", args.join(" ")),
                )
                .await?;
            let mut text = out.stdout;
            text.push_str(&out.stderr);
            if out.exit_code != 0 {
                return Err(anyhow!("git {}: {}", args.join(" "), text.trim()));
            }
            return Ok(text.trim().to_string());
        }
        let out = tokio::process::Command::new("git")
            .args(&args)
            .current_dir(cwd)
            .output()
            .await?;
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        if !out.status.success() {
            return Err(anyhow!("git {}: {}", args.join(" "), text.trim()));
        }
        Ok(text.trim().to_string())
    }

    async fn adopt_worktree(&self, branch: &str) -> Result<String> {
        let id = branch
            .strip_prefix("dcode/agent-")
            .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| anyhow!("only DCode delegate branches can be adopted"))?;
        let workspace = self.workspace.canonicalize()?;
        let repo_root = PathBuf::from(
            self.checked_git_at(
                &workspace,
                vec!["rev-parse".into(), "--show-toplevel".into()],
            )
            .await?,
        )
        .canonicalize()?;
        let worktrees_dir = repo_root.join(".dcode").join("worktrees");
        let worktrees_dir = worktrees_dir.canonicalize()?;
        if !worktrees_dir.starts_with(&repo_root) || workspace.starts_with(&worktrees_dir) {
            return Err(anyhow!("adoption must run from the parent worktree"));
        }
        let metadata_dir = repo_root.join(".dcode").join("delegates").canonicalize()?;
        if !metadata_dir.starts_with(&repo_root) {
            return Err(anyhow!("delegate metadata path escapes the repository"));
        }
        let metadata_path = metadata_dir.join(format!("{id}.json"));
        let metadata_path = metadata_path.canonicalize()?;
        if metadata_path.parent() != Some(metadata_dir.as_path()) {
            return Err(anyhow!("delegate metadata path is invalid"));
        }
        let metadata: Value = serde_json::from_slice(&tokio::fs::read(&metadata_path).await?)?;
        if metadata.get("version").and_then(Value::as_u64) != Some(1)
            || metadata.get("branch").and_then(Value::as_str) != Some(branch)
            || metadata.get("worktree").and_then(Value::as_str)
                != Some(format!(".dcode/worktrees/{id}").as_str())
        {
            return Err(anyhow!(
                "delegate metadata does not match the requested branch"
            ));
        }
        let base = metadata
            .get("base")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("delegate metadata has no base commit"))?;
        if !matches!(base.len(), 40 | 64) || !base.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(anyhow!("delegate metadata has an invalid base commit"));
        }
        let worktree = worktrees_dir.join(id).canonicalize()?;
        if !worktree.starts_with(&worktrees_dir) {
            return Err(anyhow!(
                "delegate worktree path escapes its managed directory"
            ));
        }
        let parent_head = self
            .checked_git_at(&workspace, vec!["rev-parse".into(), "HEAD".into()])
            .await?;
        if parent_head != base {
            return Err(anyhow!(
                "parent HEAD changed since delegation (expected {base}, found {parent_head}); review or recreate the delegate"
            ));
        }
        let parent_status = self
            .checked_git_at(
                &workspace,
                vec![
                    "status".into(),
                    "--porcelain=v1".into(),
                    "--untracked-files=all".into(),
                ],
            )
            .await?;
        if parent_status
            .lines()
            .any(|line| !is_delegate_artifact_status(line))
        {
            return Err(anyhow!("parent worktree must be clean before adoption"));
        }
        let worktree_list = self
            .checked_git_at(
                &workspace,
                vec!["worktree".into(), "list".into(), "--porcelain".into()],
            )
            .await?;
        let expected_path = format!("worktree {}", worktree.display());
        let registered = worktree_list.split("\n\n").any(|block| {
            block.lines().any(|line| line == expected_path)
                && block
                    .lines()
                    .any(|line| line == format!("branch refs/heads/{branch}"))
        });
        if !registered {
            return Err(anyhow!(
                "branch is not checked out in its recorded DCode worktree"
            ));
        }
        let actual_branch = self
            .checked_git_at(
                &worktree,
                vec![
                    "symbolic-ref".into(),
                    "--quiet".into(),
                    "--short".into(),
                    "HEAD".into(),
                ],
            )
            .await?;
        if actual_branch != branch {
            return Err(anyhow!(
                "delegate worktree is checked out on a different branch"
            ));
        }
        self.checked_git_at(
            &worktree,
            vec![
                "merge-base".into(),
                "--is-ancestor".into(),
                base.into(),
                "HEAD".into(),
            ],
        )
        .await?;
        self.checked_git_at(&worktree, vec!["add".into(), "-A".into()])
            .await?;
        let patch = self
            .checked_git_at_bytes(
                &worktree,
                vec![
                    "diff".into(),
                    "--binary".into(),
                    "--full-index".into(),
                    base.into(),
                ],
            )
            .await?;
        if patch.is_empty() {
            return Ok("delegate has no changes to adopt; parent is unchanged".into());
        }
        let stat = self
            .git_stdin(&["apply", "--stat", "--binary", "-"], &patch)
            .await?;
        self.git_stdin(&["apply", "--index", "--binary", "-"], &patch)
            .await?;
        Ok(format!(
            "adopted and staged delegate changes (not committed); review with git diff --cached. Worktree retained.\n{stat}"
        ))
    }

    async fn checked_git_at_bytes(&self, cwd: &Path, args: Vec<String>) -> Result<Vec<u8>> {
        if !self.config.sandbox_commands && installed_shell_runner(&self.workspace).is_some() {
            let script = std::iter::once("git".to_string())
                .chain(args.iter().map(|arg| shell_quote_argument(arg)))
                .collect::<Vec<_>>()
                .join(" ");
            let out = self
                .execute_shell_script_at(
                    cwd,
                    &script,
                    Duration::from_secs(60),
                    format!("git {} timed out after 60 seconds", args.join(" ")),
                )
                .await?;
            if out.exit_code != 0 {
                return Err(anyhow!("git {}: {}", args.join(" "), out.stderr.trim()));
            }
            return Ok(out.stdout.into_bytes());
        }
        let out = tokio::process::Command::new("git")
            .args(&args)
            .current_dir(cwd)
            .output()
            .await?;
        if !out.status.success() {
            return Err(anyhow!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(out.stdout)
    }

    /// Write via temp file + rename: a crash mid-write cannot truncate the target.
    async fn atomic_write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.ensure_parent(path).await?;
        let existing_permissions = match tokio::fs::metadata(path).await {
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let file_name = path
            .file_name()
            .ok_or_else(|| anyhow!("write path has no file name: {}", path.display()))?
            .to_string_lossy();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut staged = None;
        for _ in 0..128 {
            let sequence = ATOMIC_WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temp = parent.join(format!(
                ".{file_name}.dcode-tmp-{}-{sequence}",
                std::process::id()
            ));
            match tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .await
            {
                Ok(file) => {
                    staged = Some((temp, file));
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        let (temp, mut file) = staged.ok_or_else(|| {
            anyhow!(
                "could not allocate a unique temporary file beside {}",
                path.display()
            )
        })?;
        if let Err(error) = file.write_all(bytes).await {
            drop(file);
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(error.into());
        }
        drop(file);
        if let Some(permissions) = existing_permissions {
            if let Err(error) = tokio::fs::set_permissions(&temp, permissions).await {
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(error.into());
            }
        }
        if let Err(error) = tokio::fs::rename(&temp, path).await {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(error.into());
        }
        Ok(())
    }

    async fn ensure_parent(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        Ok(())
    }

    pub fn safe_path(&self, rel: &str) -> Result<PathBuf> {
        let root = self.workspace.canonicalize()?;
        let p = if Path::new(rel).is_absolute() {
            PathBuf::from(rel)
        } else {
            root.join(rel)
        };
        let p = normalize(&p);
        if !p.starts_with(&root) {
            return Err(anyhow!("path escapes workspace: {rel}"));
        }
        // Canonicalize the nearest existing ancestor as well as the workspace root.
        // This catches symlinks even when the requested leaf has not been created.
        let mut ancestor = p.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| anyhow!("path escapes workspace: {rel}"))?;
        }
        let resolved = ancestor.canonicalize()?;
        if !resolved.starts_with(&root) {
            return Err(anyhow!("path escapes workspace: {rel}"));
        }
        // Reject symlink aliases even when they resolve back inside the workspace.
        let mut cursor = root.clone();
        if let Ok(relative) = p.strip_prefix(&root) {
            for component in relative.components() {
                cursor.push(component.as_os_str());
                if std::fs::symlink_metadata(&cursor)
                    .map(|meta| meta.file_type().is_symlink())
                    .unwrap_or(false)
                {
                    return Err(anyhow!("symlink path is not allowed: {rel}"));
                }
            }
        }
        // Return the lexical path so internal symlink paths preserve behavior.
        Ok(p)
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s),
            Component::Prefix(p) => out.push(p.as_os_str()),
        }
    }
    out
}

fn is_delegate_artifact_status(line: &str) -> bool {
    let Some(path) = line.strip_prefix("?? ") else {
        return false;
    };
    let metadata_id = path
        .strip_prefix(".dcode/delegates/")
        .and_then(|name| name.strip_suffix(".json"));
    let worktree_id = path
        .strip_prefix(".dcode/worktrees/")
        .map(|name| name.strip_suffix('/').unwrap_or(name));
    [metadata_id, worktree_id]
        .into_iter()
        .flatten()
        .any(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

fn walk(root: &Path, dir: &Path, pattern: &str, hits: &mut Vec<String>, depth: usize) {
    if depth > 8 || hits.len() >= 200 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let p = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk(root, &p, pattern, hits, depth + 1);
        } else if file_type.is_file() {
            search_file(root, &p, pattern, hits);
        }
    }
}

fn search_file(root: &Path, path: &Path, pattern: &str, hits: &mut Vec<String>) {
    if hits.len() >= 200 {
        return;
    }
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !metadata.file_type().is_file() {
        return;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if name.starts_with('.') || name == "target" {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for (index, line) in text.lines().enumerate() {
        if line.contains(pattern) {
            let relative = path.strip_prefix(root).unwrap_or(path);
            hits.push(format!(
                "{}:{}: {}",
                relative.display(),
                index + 1,
                line.trim()
            ));
            if hits.len() >= 200 {
                return;
            }
        }
    }
}

const JSON_VALIDATE_INPUT_LIMIT: usize = 1024 * 1024;

fn validate_json_argument(input: &str) -> Result<String> {
    if input.len() > JSON_VALIDATE_INPUT_LIMIT {
        return Err(anyhow!("JSON input exceeds the 1 MiB limit"));
    }
    let value: Value = serde_json::from_str(input).map_err(|error| {
        anyhow!(
            "invalid JSON at line {}, column {}",
            error.line(),
            error.column()
        )
    })?;
    serde_json::to_string_pretty(&value).map_err(Into::into)
}

fn p(fields: &[(&str, &str)]) -> Value {
    let mut props = serde_json::Map::new();
    for (name, kind) in fields {
        props.insert((*name).to_string(), json!({"type": kind}));
    }
    Value::Object(props)
}

fn tool(name: &str, desc: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": desc,
            "parameters": {"type": "object", "properties": props, "required": required}
        }
    })
}

fn mcp_tool_alias(server: &str, tool: &str) -> String {
    format!(
        "mcp__{}_{}__{}_{}",
        slug(server, 12),
        short_hash(server),
        slug(tool, 22),
        short_hash(tool)
    )
}

fn slug(value: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut separator = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            separator = false;
        } else if !out.is_empty() && !separator {
            out.push('_');
            separator = true;
        }
    }
    let slug = out
        .trim_matches('_')
        .chars()
        .take(limit)
        .collect::<String>();
    if slug.is_empty() {
        "tool".into()
    } else {
        slug
    }
}

fn short_hash(value: &str) -> String {
    let hash = value.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    format!("{hash:08x}")
}

fn mcp_function_schema(alias: &str, mcp_tool: &McpTool) -> Value {
    let detail = format!(
        "MCP tool {}/{}. {}",
        mcp_tool.server, mcp_tool.name, mcp_tool.description
    );
    let mut parameters = mcp_tool.input_schema.clone();
    if let Some(schema) = parameters.as_object_mut() {
        schema.entry("type").or_insert(json!("object"));
    }
    json!({
        "type": "function",
        "function": {
            "name": alias,
            "description": truncate_chars(&detail, 1000),
            "parameters": parameters
        }
    })
}

fn truncate_chars(value: &str, limit: usize) -> String {
    match value.char_indices().nth(limit) {
        Some((index, _)) => format!("{}... [truncated]", &value[..index]),
        None => value.to_string(),
    }
}

const TOOL_OUTPUT_LIMIT: usize = 20_000;
fn optional_bounded_u64(args: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let number = value
        .as_u64()
        .ok_or_else(|| anyhow!("{key} must be an unsigned integer"))?;
    if number < min || number > max {
        return Err(anyhow!("{key} must be between {min} and {max}"));
    }
    Ok(Some(number))
}
fn optional_string<'a>(args: &'a Value, key: &str, default: &'a str) -> Result<&'a str> {
    match args.get(key) {
        None => Ok(default),
        Some(v) => v.as_str().ok_or_else(|| anyhow!("{key} must be a string")),
    }
}
async fn read_capped_stream<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
    cap_tx: Option<tokio::sync::oneshot::Sender<()>>,
) -> Result<(String, bool)> {
    let mut bytes = Vec::with_capacity(limit.min(8192));
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    let mut cap_tx = cap_tx;
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        let room = limit.saturating_sub(bytes.len());
        let take = room.min(n);
        bytes.extend_from_slice(&chunk[..take]);
        if take < n {
            truncated = true;
            if let Some(tx) = cap_tx.take() {
                let _ = tx.send(());
            }
        }
    }
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text.to_owned(),
        Err(error) if error.error_len().is_some() => {
            return Err(anyhow!("stream output is not valid UTF-8"));
        }
        Err(error) if truncated => {
            String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
        }
        Err(_) => return Err(anyhow!("stream output is not valid UTF-8")),
    };
    let mut text = text;
    if text.len() > limit {
        let mut end = limit;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    Ok((text, truncated))
}
async fn read_file_bounded(
    path: &Path,
    start_line: u64,
    line_count: u64,
    ranged: bool,
) -> Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let first = if ranged { start_line } else { 1 };
    let last = if ranged {
        first.saturating_add(line_count).saturating_sub(1)
    } else {
        u64::MAX
    };
    let mut out = Vec::with_capacity(TOOL_OUTPUT_LIMIT);
    let mut chunk = [0u8; 8192];
    let mut line = 1u64;
    let mut line_start = true;
    let mut truncated = false;
    loop {
        let n = file.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        for &byte in &chunk[..n] {
            if line >= first && line <= last {
                if ranged && line_start {
                    let prefix = format!("{line}: ");
                    for b in prefix.bytes() {
                        if out.len() < TOOL_OUTPUT_LIMIT {
                            out.push(b)
                        } else {
                            truncated = true;
                        }
                    }
                    line_start = false;
                }
                if out.len() < TOOL_OUTPUT_LIMIT {
                    out.push(byte);
                } else {
                    truncated = true;
                }
            }
            if byte == b'\n' {
                line = line.saturating_add(1);
                line_start = true;
                if ranged && line > last {
                    break;
                }
            }
        }
        if (ranged && line > last) || truncated {
            break;
        }
    }
    if let Err(error) = std::str::from_utf8(&out) {
        if error.error_len().is_some() {
            return Err(anyhow!("file is not valid UTF-8"));
        }
        if truncated {
            out.truncate(error.valid_up_to());
        } else {
            return Err(anyhow!("file is not valid UTF-8"));
        }
    }
    let mut result = String::from_utf8(out)?;
    if ranged && result.ends_with('\n') {
        result.pop();
    }
    if truncated {
        let marker = " [truncated]";
        let marker = &marker[..marker.len().min(TOOL_OUTPUT_LIMIT)];
        let keep = TOOL_OUTPUT_LIMIT - marker.len();
        while result.len() > keep {
            result.pop();
        }
        result.push_str(marker);
    }
    Ok(result)
}
fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing string argument: {key}"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn check_commands(root: &Path) -> Vec<(&'static str, &'static str)> {
    if root.join("Cargo.toml").exists() {
        vec![
            ("fmt", "cargo fmt --all -- --check"),
            (
                "clippy",
                "cargo clippy --workspace --all-targets -q -- -D warnings",
            ),
            ("test", "cargo test --workspace -q"),
        ]
    } else if root.join("package.json").exists() {
        vec![
            ("lint", "npm run lint --if-present"),
            ("test", "npm test --silent"),
        ]
    } else if root.join("go.mod").exists() {
        vec![
            ("fmt", "test -z \"$(gofmt -l .)\""),
            ("vet", "go vet ./..."),
            ("test", "go test ./..."),
        ]
    } else if root.join("pyproject.toml").exists() || root.join("setup.py").exists() {
        vec![
            ("compile", "python3 -m compileall -q ."),
            ("test", "python3 -m pytest -q"),
        ]
    } else if root.join("Makefile").exists() {
        vec![("test", "make test")]
    } else {
        Vec::new()
    }
}

fn detect_test_command(root: &Path) -> Option<&'static str> {
    if root.join("Cargo.toml").exists() {
        Some("cargo test --workspace -q")
    } else if root.join("package.json").exists() {
        Some("npm test --silent")
    } else if root.join("go.mod").exists() {
        Some("go test ./...")
    } else if root.join("pyproject.toml").exists() || root.join("setup.py").exists() {
        Some("python3 -m pytest -q")
    } else if root.join("Makefile").exists() {
        Some("make test")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_validate_registry_schema() {
        let schema = ToolRegistry::schemas()
            .into_iter()
            .find(|v| v["function"]["name"] == "json_validate")
            .unwrap();
        assert_eq!(
            schema["function"]["parameters"]["properties"]["json"]["type"],
            "string"
        );
        assert_eq!(
            schema["function"]["parameters"]["properties"]["json"]["maxLength"],
            JSON_VALIDATE_INPUT_LIMIT
        );
        assert_eq!(
            schema["function"]["parameters"]["required"],
            json!(["json"])
        );
    }
    #[test]
    fn json_validate_pretty_formats_valid_input() {
        assert_eq!(
            validate_json_argument(r#"{"a":1,"b":[true]}"#).unwrap(),
            "{\n  \"a\": 1,\n  \"b\": [\n    true\n  ]\n}"
        );
    }
    #[test]
    fn json_validate_invalid_reports_location_without_echo() {
        let error = validate_json_argument("{\n  \"private-marker\": nope\n}")
            .unwrap_err()
            .to_string();
        assert!(error.contains("line 2") && error.contains("column"));
        assert!(!error.contains("private-marker") && !error.contains("nope"));
    }
    #[test]
    fn json_validate_enforces_one_mib_cap() {
        assert!(
            validate_json_argument(&(" ".repeat(JSON_VALIDATE_INPUT_LIMIT - 2) + "0 ")).is_ok()
        );
        assert!(
            validate_json_argument(&(" ".repeat(JSON_VALIDATE_INPUT_LIMIT - 1) + "0 "))
                .unwrap_err()
                .to_string()
                .contains("1 MiB limit")
        );
    }
    #[tokio::test]
    async fn json_validate_dispatch_does_not_change_workspace() {
        let workspace = init_git_workspace();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());
        let before = std::process::Command::new("git")
            .args(["status", "--porcelain=v1", "--untracked-files=all"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .stdout;
        assert!(registry
            .execute("json_validate", &json!({"json":"[1,2]"}))
            .await
            .is_ok());
        let after = std::process::Command::new("git")
            .args(["status", "--porcelain=v1", "--untracked-files=all"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .stdout;
        assert_eq!(before, after);
        std::fs::remove_dir_all(workspace).unwrap();
    }

    fn init_git_workspace() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_git_diff_{stamp}"));
        std::fs::create_dir_all(&workspace).unwrap();
        for args in [
            vec!["init"],
            vec!["config", "user.email", "test@example.invalid"],
            vec!["config", "user.name", "Test"],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&workspace)
                .status()
                .unwrap();
            assert!(status.success());
        }
        std::fs::write(workspace.join("sample.txt"), "base\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "sample.txt"])
            .current_dir(&workspace)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-m", "base"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .status
            .success());
        workspace
    }

    #[tokio::test]
    async fn git_argv_reports_nonzero_exit_as_an_error() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace =
            std::env::temp_dir().join(format!("dcode_git_nonzero_{}_{stamp}", std::process::id()));
        std::fs::create_dir_all(&workspace).unwrap();
        let registry = ToolRegistry::new(
            workspace.clone(),
            Config {
                sandbox_commands: true,
                ..Config::default()
            },
        );

        let result = registry.git_argv(vec!["log".into()]).await;
        std::fs::remove_dir_all(&workspace).unwrap();

        assert!(
            result.is_err(),
            "git log outside a repository should not be returned as successful tool output: {result:?}"
        );
    }

    #[tokio::test]
    async fn git_diff_supports_stat_unified_staged_unstaged_cap_and_is_read_only() {
        let workspace = init_git_workspace();
        let clean_registry = ToolRegistry::new(workspace.clone(), Config::default());
        let clean = clean_registry
            .execute("git_diff", &json!({"max_output":12}))
            .await
            .unwrap();
        assert_eq!(clean, "(clean)");
        assert!(!clean.contains("truncated"));
        std::fs::write(workspace.join("sample.txt"), "base\nstaged line\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "sample.txt"])
            .current_dir(&workspace)
            .status()
            .unwrap()
            .success());
        std::fs::write(
            workspace.join("sample.txt"),
            "base\nstaged line\nunstaged line\n",
        )
        .unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());
        let before = std::process::Command::new("git")
            .args(["status", "--porcelain=v1", "--untracked-files=all"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .stdout;
        let default = registry.execute("git_diff", &json!({})).await.unwrap();
        assert!(default.contains("|"));
        let unstaged = registry
            .execute("git_diff", &json!({"format":"unified", "scope":"unstaged"}))
            .await
            .unwrap();
        assert!(unstaged.contains("+unstaged line"));
        assert!(!unstaged.contains("+staged line"));
        let staged = registry
            .execute("git_diff", &json!({"format":"unified", "scope":"staged"}))
            .await
            .unwrap();
        assert!(staged.contains("+staged line"));
        assert!(!staged.contains("+unstaged line"));
        let capped = registry
            .execute("git_diff", &json!({"format":"unified", "max_output":32}))
            .await
            .unwrap();
        assert!(capped.len() <= 32);
        assert!(registry
            .execute("git_diff", &json!({"format":"invalid"}))
            .await
            .is_err());
        assert!(registry
            .execute("git_diff", &json!({"scope":"invalid"}))
            .await
            .is_err());
        for bad in [
            json!(null),
            json!("32"),
            json!(-1),
            json!(0),
            json!(11),
            json!(20001),
        ] {
            assert!(registry
                .execute("git_diff", &json!({"max_output":bad}))
                .await
                .is_err());
        }
        for bad in [json!(null), json!(1)] {
            assert!(registry
                .execute("git_diff", &json!({"format":bad}))
                .await
                .is_err());
        }
        let after = std::process::Command::new("git")
            .args(["status", "--porcelain=v1", "--untracked-files=all"])
            .current_dir(&workspace)
            .output()
            .unwrap()
            .stdout;
        assert_eq!(before, after);
        let _ = std::fs::remove_dir_all(workspace);
    }

    #[tokio::test]
    async fn bounded_readers_handle_utf8_exact_caps_and_truncation() {
        let dir = std::env::temp_dir().join(format!(
            "dcode_read_file_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("text.txt");
        std::fs::write(&file, "x".repeat(TOOL_OUTPUT_LIMIT)).unwrap();
        let exact = read_file_bounded(&file, 1, 1000, false).await.unwrap();
        assert_eq!(exact.len(), TOOL_OUTPUT_LIMIT);
        assert!(!exact.ends_with("[truncated]"));
        std::fs::write(&file, "x".repeat(TOOL_OUTPUT_LIMIT + 1)).unwrap();
        let capped = read_file_bounded(&file, 1, 1000, false).await.unwrap();
        assert!(capped.len() <= TOOL_OUTPUT_LIMIT);
        assert!(capped.ends_with("[truncated]"));
        std::fs::write(&file, [b'a', 0xff]).unwrap();
        assert!(read_file_bounded(&file, 1, 1000, false).await.is_err());
        std::fs::write(&file, [b'a', 0xe2]).unwrap();
        assert!(read_file_bounded(&file, 1, 1000, false).await.is_err());
        let mut partial_at_cap = vec![b'x'; TOOL_OUTPUT_LIMIT];
        partial_at_cap.extend_from_slice(&[0xe2, 0x82, b'z']);
        std::fs::write(&file, partial_at_cap).unwrap();
        let truncated_utf8 = read_file_bounded(&file, 1, 1000, false).await.unwrap();
        assert!(truncated_utf8.ends_with("[truncated]"));
        let (stream, was_truncated) = read_capped_stream(&b"abc"[..], 3, None).await.unwrap();
        assert_eq!(stream, "abc");
        assert!(!was_truncated);
        let (stream, was_truncated) = read_capped_stream(&b"abcd"[..], 3, None).await.unwrap();
        assert_eq!(stream, "abc");
        assert!(was_truncated);
        assert!(read_capped_stream(&[0xff][..], 4, None).await.is_err());
        assert!(read_capped_stream(&[b'a', 0xe2][..], 4, None)
            .await
            .is_err());
        let (stream, was_truncated) = read_capped_stream(&[b'a', 0xe2, 0x82, 0xac][..], 2, None)
            .await
            .unwrap();
        assert_eq!(stream, "a");
        assert!(was_truncated);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn large_git_diff_returns_bounded_truncated_result() {
        let workspace = init_git_workspace();
        std::fs::write(
            workspace.join("sample.txt"),
            format!("{}\n", "large diff line".repeat(5000)),
        )
        .unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());
        for max_output in [12, 13, 32] {
            let diff = registry
                .execute(
                    "git_diff",
                    &json!({"format":"unified", "max_output":max_output}),
                )
                .await
                .unwrap();
            assert!(diff.len() <= max_output);
            assert!(diff.ends_with(" [truncated]"));
        }
        // Both streams may end on a valid UTF-8 boundary individually while their
        // concatenation exceeds the cap; final trimming must remain character-safe.
        let utf8_workspace = init_git_workspace();
        std::fs::write(utf8_workspace.join("utf8.txt"), "é".repeat(100)).unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "-N", "utf8.txt"])
            .current_dir(&utf8_workspace)
            .status()
            .unwrap()
            .success());
        let utf8_registry = ToolRegistry::new(utf8_workspace.clone(), Config::default());
        let utf8_diff = utf8_registry
            .execute("git_diff", &json!({"format":"unified", "max_output":15}))
            .await
            .unwrap();
        assert!(utf8_diff.len() <= 15);
        assert!(utf8_diff.ends_with(" [truncated]"));
        assert!(std::str::from_utf8(utf8_diff.as_bytes()).is_ok());
        assert!(utf8_registry
            .execute("git_diff", &json!({"max_output":11}))
            .await
            .is_err());
        let _ = std::fs::remove_dir_all(utf8_workspace);
        let _ = std::fs::remove_dir_all(workspace);
    }

    #[test]
    fn git_diff_schema_exposes_bounded_options() {
        let schema = ToolRegistry::schemas()
            .into_iter()
            .find(|schema| schema["function"]["name"] == "git_diff")
            .unwrap();
        let parameters = &schema["function"]["parameters"];
        assert_eq!(
            parameters["properties"]["format"]["enum"],
            json!(["stat", "unified"])
        );
        assert_eq!(
            parameters["properties"]["scope"]["enum"],
            json!(["unstaged", "staged"])
        );
        assert_eq!(parameters["properties"]["max_output"]["maximum"], 20000);
        assert_eq!(parameters["properties"]["max_output"]["minimum"], 12);
    }

    #[test]
    fn mcp_aliases_are_provider_safe_and_disambiguated() {
        let first = mcp_tool_alias("Local MCP", "search tickets");
        let second = mcp_tool_alias("Local-MCP", "search tickets");
        assert!(first.len() <= 64);
        assert!(first
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'));
        assert_ne!(first, second);

        let registry = ToolRegistry::new(PathBuf::from("."), Config::default());
        assert_eq!(registry.risk(&first), Risk::Destructive);
    }

    #[test]
    fn background_process_start_and_kill_remain_approval_gated() {
        let registry = ToolRegistry::new(PathBuf::from("."), Config::default());
        assert_eq!(registry.risk("run_background"), Risk::Destructive);
        assert_eq!(registry.risk("process_kill"), Risk::Destructive);
    }

    #[test]
    fn only_numeric_delegate_artifacts_are_ignored_for_parent_cleanliness() {
        assert!(is_delegate_artifact_status("?? .dcode/worktrees/123/"));
        assert!(is_delegate_artifact_status("?? .dcode/delegates/123.json"));
        assert!(!is_delegate_artifact_status("?? .dcode/worktrees/notes/"));
        assert!(!is_delegate_artifact_status("?? README.md"));
        assert!(!is_delegate_artifact_status(" M source.rs"));
    }

    #[test]
    fn parallel_safe_allowlist_excludes_side_effects_and_remote_tools() {
        let registry = ToolRegistry::new(PathBuf::from("."), Config::default());
        for name in ["read_file", "read_many", "list_files", "git_status"] {
            assert!(registry.is_parallel_safe(name), "{name}");
        }
        assert_eq!(registry.risk("process_wait"), Risk::Safe);
        assert!(!registry.may_modify_workspace("process_wait", &json!({"id": "bg-test"})));
        for name in [
            "write_file",
            "delete_file",
            "run_command",
            "process_wait",
            "run_tests",
            "check",
            "semantic_search",
            "web_fetch",
            "mcp_call",
            "mcp__server__tool",
            "unknown",
        ] {
            assert!(!registry.is_parallel_safe(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn write_file_preserves_existing_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_write_permissions_{stamp}"));
        std::fs::create_dir_all(&workspace).unwrap();
        let path = workspace.join("restricted.txt");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());

        registry
            .execute(
                "write_file",
                &json!({"path": "restricted.txt", "content": "replacement"}),
            )
            .await
            .unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "replacement");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn process_wait_schema_exposes_optional_bounded_tail() {
        let schema = ToolRegistry::schemas()
            .into_iter()
            .find(|schema| schema["function"]["name"] == "process_wait")
            .expect("process_wait schema");
        let parameters = &schema["function"]["parameters"];
        assert_eq!(parameters["required"], json!(["id"]));
        assert_eq!(parameters["properties"]["tail"]["minimum"], 0);
        assert_eq!(parameters["properties"]["tail"]["maximum"], 50_000);
    }

    #[test]
    fn read_file_schema_exposes_bounded_one_based_ranges() {
        let schema = ToolRegistry::schemas()
            .into_iter()
            .find(|schema| schema["function"]["name"] == "read_file")
            .expect("read_file schema");
        let parameters = &schema["function"]["parameters"];
        assert_eq!(parameters["required"], json!(["path"]));
        assert_eq!(parameters["properties"]["start_line"]["minimum"], 1);
        assert_eq!(parameters["properties"]["line_count"]["minimum"], 1);
        assert_eq!(parameters["properties"]["line_count"]["maximum"], 1000);
    }

    #[tokio::test]
    async fn read_file_supports_line_ranges_and_rejects_invalid_bounds() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_read_range_{stamp}"));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("sample.txt"), "alpha\nbeta\ngamma\ndelta\n").unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());

        assert_eq!(
            registry
                .execute("read_file", &json!({"path":"sample.txt"}))
                .await
                .unwrap(),
            "alpha\nbeta\ngamma\ndelta\n"
        );
        assert_eq!(
            registry
                .execute(
                    "read_file",
                    &json!({"path":"sample.txt", "start_line":2, "line_count":2})
                )
                .await
                .unwrap(),
            "2: beta\n3: gamma"
        );
        assert_eq!(
            registry
                .execute("read_file", &json!({"path":"sample.txt", "start_line":4}))
                .await
                .unwrap(),
            "4: delta"
        );
        assert_eq!(
            registry
                .execute("read_file", &json!({"path":"sample.txt", "start_line":99}))
                .await
                .unwrap(),
            ""
        );
        assert!(registry
            .execute("read_file", &json!({"path":"sample.txt", "start_line":0}))
            .await
            .is_err());
        assert!(registry
            .execute(
                "read_file",
                &json!({"path":"sample.txt", "line_count":1001})
            )
            .await
            .is_err());
        for bad in [json!(null), json!("2"), json!(-1), json!(0)] {
            assert!(registry
                .execute("read_file", &json!({"path":"sample.txt", "start_line":bad}))
                .await
                .is_err());
        }
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[tokio::test]
    async fn workspace_skills_are_model_readable_without_following_file_symlinks() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_skill_tool_{stamp}"));
        let skills = workspace.join(".dcode/skills");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(
            skills.join("review café.md"),
            "Check every diff.\nInspect tests.",
        )
        .unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());

        assert!(registry.is_parallel_safe("list_skills"));
        assert!(registry.is_parallel_safe("read_skill"));
        assert!(!registry.may_modify_workspace("read_skill", &json!({"name": "review café"})));
        let listed = registry.execute("list_skills", &json!({})).await.unwrap();
        assert!(listed.contains("review café: Check every diff."));
        let body = registry
            .execute("read_skill", &json!({"name": "review café"}))
            .await
            .unwrap();
        assert!(body.contains("Inspect tests."));
        assert!(registry
            .execute("read_skill", &json!({"name": "../outside"}))
            .await
            .is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let external = workspace.join("external.md");
            std::fs::write(&external, "outside content").unwrap();
            symlink(&external, skills.join("linked.md")).unwrap();
            assert!(registry
                .execute("read_skill", &json!({"name": "linked"}))
                .await
                .is_err());
            assert!(!registry
                .execute("list_skills", &json!({}))
                .await
                .unwrap()
                .contains("linked"));
        }

        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[tokio::test]
    async fn run_command_timeout_stops_the_managed_subprocess() {
        let workspace = std::env::temp_dir().join(format!(
            "dcode_timeout_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&workspace).unwrap();
        let config = Config {
            workspace: workspace.clone(),
            command_timeout_secs: 1,
            ..Config::default()
        };
        let registry = ToolRegistry::new(workspace.clone(), config);

        let result = registry
            .execute(
                "run_command",
                &json!({"command": "(sleep 2; touch should-not-exist) & wait"}),
            )
            .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("command timed out"));
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(!workspace.join("should-not-exist").exists());
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[test]
    fn mcp_function_schema_preserves_input_schema_and_identity() {
        let tool = McpTool {
            server: "issue-tracker".into(),
            name: "search_issues".into(),
            description: "Search project issues.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"]
            }),
        };
        let schema = mcp_function_schema("mcp__issue_tracker__search_issues", &tool);
        assert_eq!(schema["function"]["parameters"]["required"][0], "query");
        assert!(schema["function"]["description"]
            .as_str()
            .unwrap()
            .contains("issue-tracker/search_issues"));
    }

    #[test]
    fn mcp_description_truncation_keeps_unicode_boundaries() {
        let text = "é".repeat(1001);
        let truncated = truncate_chars(&text, 1000);
        assert!(truncated.starts_with(&"é".repeat(1000)));
        assert!(truncated.ends_with("... [truncated]"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn mcp_discovery_follows_tools_list_next_cursor() {
        let workspace = std::env::temp_dir().join(format!(
            "dcode_mcp_pagination_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&workspace).unwrap();
        let script = r#"
read -r initialize || exit 1
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"test","version":"1"}}}'
read -r initialized || exit 2
read -r first_page || exit 3
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"first_page_tool","description":"first page","inputSchema":{"type":"object","properties":{}}}],"nextCursor":"page-2"}}'
read -r second_page || exit 4
case "$second_page" in *'"cursor":"page-2"'*) ;; *) exit 5 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"second_page_tool","description":"second page","inputSchema":{"type":"object","properties":{}}}]}}'
"#;
        let config = Config {
            workspace: workspace.clone(),
            mcp_servers: vec![dcode_core::McpServerConfig {
                name: "paged".into(),
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: HashMap::new(),
            }],
            ..Config::default()
        };
        let registry = ToolRegistry::new(workspace.clone(), config);

        let (schemas, errors) = registry.mcp_schemas().await;
        assert!(errors.is_empty(), "MCP errors: {errors:?}");
        let names: Vec<_> = schemas
            .iter()
            .filter_map(|schema| schema["function"]["name"].as_str())
            .collect();
        assert!(names.iter().any(|name| name.contains("_first_page_tool_")));
        assert!(names.iter().any(|name| name.contains("_second_page_tool_")));
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn malformed_mcp_tools_list_is_reported_not_silently_empty() {
        let workspace = std::env::temp_dir().join(format!(
            "dcode_mcp_malformed_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&workspace).unwrap();
        let script = r#"
read -r initialize || exit 1
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"test","version":"1"}}}'
read -r initialized || exit 2
read -r tools_list || exit 3
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'
"#;
        let config = Config {
            workspace: workspace.clone(),
            mcp_servers: vec![dcode_core::McpServerConfig {
                name: "malformed".into(),
                command: "sh".into(),
                args: vec!["-c".into(), script.into()],
                env: HashMap::new(),
            }],
            ..Config::default()
        };
        let registry = ToolRegistry::new(workspace.clone(), config);

        let (schemas, errors) = registry.mcp_schemas().await;
        assert!(schemas.is_empty());
        assert_eq!(errors.len(), 1, "MCP errors: {errors:?}");
        assert!(errors[0].contains("missing a tools array"));
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[tokio::test]
    async fn unavailable_mcp_server_is_reported_without_failing_discovery() {
        let config = Config {
            mcp_servers: vec![dcode_core::McpServerConfig {
                name: "unavailable".into(),
                command: "dcode-command-that-does-not-exist-9f31".into(),
                args: Vec::new(),
                env: HashMap::new(),
            }],
            ..Config::default()
        };
        let registry = ToolRegistry::new(PathBuf::from("."), config);
        let (schemas, errors) = registry.mcp_schemas().await;
        assert!(schemas.is_empty());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("unavailable"));
    }

    #[tokio::test]
    async fn denied_mcp_call_skips_server_discovery() {
        let config = Config {
            denied: vec!["mcp_call".into()],
            mcp_servers: vec![dcode_core::McpServerConfig {
                name: "must-not-start".into(),
                command: "dcode-command-that-does-not-exist-9f31".into(),
                args: Vec::new(),
                env: HashMap::new(),
            }],
            ..Config::default()
        };
        let registry = ToolRegistry::new(PathBuf::from("."), config);
        let (schemas, errors) = registry.mcp_schemas().await;
        assert!(schemas.is_empty());
        assert_eq!(errors, vec!["MCP discovery skipped by mcp_call policy"]);
        let error = registry.execute("mcp_tools", &json!({})).await.unwrap_err();
        assert!(error.to_string().contains("mcp_call policy"));
    }

    #[test]
    fn denied_mcp_call_permission_blocks_discovery() {
        let config = Config {
            permissions: vec![dcode_core::PermissionRule {
                action: "deny".into(),
                tool: Some("mcp_call".into()),
                ..Default::default()
            }],
            ..Config::default()
        };
        let registry = ToolRegistry::new(PathBuf::from("."), config);
        assert!(registry.mcp_call_denied(&json!({})));
    }

    fn make_temp_path_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dcode-safe-path-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn paths_cannot_escape_workspace_and_normal_paths_work() {
        let tmp = make_temp_path_root();
        let workspace = tmp.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());
        assert_eq!(
            registry.safe_path("a/../b.rs").unwrap(),
            workspace.join("b.rs")
        );
        assert_eq!(
            registry.safe_path("nested/new.txt").unwrap(),
            workspace.join("nested/new.txt")
        );
        assert!(registry.safe_path("../../etc/passwd").is_err());
        assert!(registry
            .safe_path(tmp.join("outside").to_str().unwrap())
            .is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_rejected_even_for_uncreated_targets() {
        use std::os::unix::fs::symlink;
        let tmp = make_temp_path_root();
        let workspace = tmp.join("workspace");
        let outside = tmp.join("outside");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, workspace.join("escape")).unwrap();
        let registry = ToolRegistry::new(workspace.clone(), Config::default());
        assert!(registry.safe_path("escape/not-created/file.txt").is_err());
        assert!(registry.safe_path("escape").is_err());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn todo_render_marks_status() {
        let items = vec![
            json!({"content": "read code", "status": "completed"}),
            json!({"content": "write patch", "status": "in_progress"}),
            json!({"content": "run tests", "status": "pending"}),
        ];
        assert_eq!(
            render_todos(&items),
            "- [x] read code\n- [~] write patch\n- [ ] run tests"
        );
        assert_eq!(render_todos(&[]), "no todos");
    }

    #[test]
    fn workspace_mutation_classifier_covers_edits_and_delegate_adoption() {
        let registry = ToolRegistry::new(PathBuf::from("."), Config::default());
        for name in [
            "write_file",
            "apply_patch",
            "apply_workspace_edit",
            "lsp_formatting",
            "run_command",
            "run_tests",
            "check",
            "mcp__server__mutate",
        ] {
            assert!(registry.may_modify_workspace(name, &json!({})), "{name}");
        }
        assert!(registry.may_modify_workspace("git_worktree", &json!({"action": "adopt"})));
        assert!(!registry.may_modify_workspace("git_worktree", &json!({"action": "list"})));
        for name in ["read_file", "todo", "remember"] {
            assert!(!registry.may_modify_workspace(name, &json!({})), "{name}");
        }
    }

    #[tokio::test]
    async fn applies_unified_patch() {
        let root = std::env::temp_dir().join(format!("dcode_patch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.rs");
        std::fs::write(&file, "fn old() {}\n").unwrap();
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-fn old() {}\n+fn new() {}\n";
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let out = registry
            .execute("apply_patch", &json!({"patch": patch}))
            .await
            .unwrap();
        assert_eq!(out, "applied patch");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn new() {}\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn applies_workspace_edit() {
        let root = std::env::temp_dir().join(format!("dcode_edit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.rs");
        std::fs::write(&file, "fn old() {}\n").unwrap();
        let uri = format!("file://{}", file.display());
        let edit = json!({
            "changes": {
                uri: [{
                    "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 6}},
                    "newText": "new"
                }]
            }
        });
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let out = registry
            .execute("apply_workspace_edit", &json!({"edit": edit}))
            .await
            .unwrap();
        assert!(out.contains("1 edits"), "output: {out}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn new() {}\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn remember_appends_once() {
        let root = std::env::temp_dir().join(format!("dcode_mem_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let first = registry
            .execute("remember", &json!({"text": "prefer small diffs"}))
            .await
            .unwrap();
        assert!(first.starts_with("remembered"));
        let second = registry
            .execute("remember", &json!({"text": "prefer small diffs"}))
            .await
            .unwrap();
        assert_eq!(second, "already remembered");
        assert_eq!(
            std::fs::read_to_string(root.join(".dcode/memory.md")).unwrap(),
            "prefer small diffs\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn check_commands_follow_manifest() {
        let root = std::env::temp_dir().join(format!("dcode_check_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        let steps = check_commands(&root);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[2].1, "cargo test --workspace -q");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn http_request_posts_json() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
            req
        });
        let root = std::env::temp_dir().join(format!("dcode_http_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            web_allow_hosts: vec!["127.0.0.1".to_string()],
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let out = registry
            .execute(
                "http_request",
                &json!({"url": format!("http://127.0.0.1:{port}/x"), "method": "POST", "json": {"a": 1}}),
            )
            .await
            .unwrap();
        assert!(out.contains("status: 200"), "{out}");
        assert!(out.ends_with("ok"), "{out}");
        let req = server.await.unwrap();
        assert!(req.contains("\"a\":1"), "{req}");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn managed_delegate_fixture() -> (PathBuf, PathBuf, String, String) {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
            .to_string();
        let root = std::env::temp_dir().join(format!("dcode_adopt_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "a@b.c"],
            vec!["config", "user.name", "a"],
        ] {
            assert!(std::process::Command::new("git")
                .args(&args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(root.join("source.txt"), "base\n").unwrap();
        std::fs::write(root.join("obsolete.txt"), "remove me\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-qm", "initial"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let base = String::from_utf8(
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();
        let branch = format!("dcode/agent-{id}");
        let worktree = root.join(".dcode").join("worktrees").join(&id);
        assert!(std::process::Command::new("git")
            .args([
                "worktree",
                "add",
                "-q",
                &worktree.to_string_lossy(),
                "-b",
                &branch
            ])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let metadata_dir = root.join(".dcode").join("delegates");
        std::fs::create_dir_all(&metadata_dir).unwrap();
        std::fs::write(
            metadata_dir.join(format!("{id}.json")),
            serde_json::to_vec(&json!({
                "version": 1,
                "branch": branch,
                "worktree": format!(".dcode/worktrees/{id}"),
                "base": base,
            }))
            .unwrap(),
        )
        .unwrap();
        (root, worktree, branch, base)
    }

    #[tokio::test]
    async fn worktree_add_list_remove() {
        let root = std::env::temp_dir().join(format!("dcode_wt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "a@b.c"],
            vec!["config", "user.name", "a"],
        ] {
            assert!(std::process::Command::new("git")
                .args(&args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(root.join("f"), "hi").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "f"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-qm", "init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        registry
            .execute(
                "git_worktree",
                &json!({"action": "add", "path": ".dcode/wt", "branch": "wt"}),
            )
            .await
            .unwrap();
        assert!(root.join(".dcode/wt/f").exists());
        let list = registry
            .execute("git_worktree", &json!({"action": "list"}))
            .await
            .unwrap();
        assert!(list.contains("wt"));
        registry
            .execute(
                "git_worktree",
                &json!({"action": "remove", "path": ".dcode/wt"}),
            )
            .await
            .unwrap();
        assert!(!root.join(".dcode/wt/f").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn adopt_delegate_stages_complete_diff_without_committing() {
        let (root, worktree, branch, base) = managed_delegate_fixture();
        std::fs::write(worktree.join("source.txt"), "delegate edit\n").unwrap();
        std::fs::write(worktree.join("new.txt"), "new file\n").unwrap();
        std::fs::write(worktree.join("binary.bin"), [0, 1, 127, 128, 255]).unwrap();
        std::fs::remove_file(worktree.join("obsolete.txt")).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let result = registry
            .execute(
                "git_worktree",
                &json!({"action": "adopt", "branch": branch}),
            )
            .await
            .unwrap();
        assert!(result.contains("not committed"), "{result}");
        assert!(result.contains("source.txt"), "{result}");
        assert_eq!(
            std::fs::read_to_string(root.join("source.txt")).unwrap(),
            "delegate edit\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("new.txt")).unwrap(),
            "new file\n"
        );
        assert_eq!(
            std::fs::read(root.join("binary.bin")).unwrap(),
            [0, 1, 127, 128, 255]
        );
        assert!(!root.join("obsolete.txt").exists());
        let head = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), base);
        assert!(worktree.exists(), "adoption must retain the child worktree");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn adopt_delegate_refuses_dirty_parent_and_stale_base() {
        let (root, worktree, branch, _) = managed_delegate_fixture();
        std::fs::write(worktree.join("source.txt"), "delegate edit\n").unwrap();
        std::fs::write(root.join("local.txt"), "keep local\n").unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let error = registry
            .execute(
                "git_worktree",
                &json!({"action": "adopt", "branch": branch}),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("parent worktree must be clean"), "{error}");
        assert_eq!(
            std::fs::read_to_string(root.join("source.txt")).unwrap(),
            "base\n"
        );
        let _ = std::fs::remove_dir_all(&root);

        let (root, worktree, branch, _) = managed_delegate_fixture();
        std::fs::write(worktree.join("source.txt"), "delegate edit\n").unwrap();
        std::fs::write(root.join("later.txt"), "parent advanced\n").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "later.txt"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-qm", "parent advanced"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let error = registry
            .execute(
                "git_worktree",
                &json!({"action": "adopt", "branch": branch}),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("parent HEAD changed since delegation"),
            "{error}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("source.txt")).unwrap(),
            "base\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn adopt_delegate_rejects_unmanaged_branch_name() {
        let (root, _worktree, _branch, _) = managed_delegate_fixture();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let error = registry
            .execute(
                "git_worktree",
                &json!({"action": "adopt", "branch": "main"}),
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("only DCode delegate branches"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn run_tests_reports_exit_code() {
        let root = std::env::temp_dir().join(format!("dcode_tests_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let out = registry
            .execute("run_tests", &json!({"command": "printf hello"}))
            .await
            .unwrap();
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["exit_code"], 0);
        assert!(report["output"].as_str().unwrap().contains("hello"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn background_process_runs_and_outputs() {
        let root = std::env::temp_dir().join(format!("dcode_bg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let registry = ToolRegistry::new(root.clone(), config);
        let started = registry
            .execute(
                "run_background",
                &json!({"command": "printf hello; sleep 0.05"}),
            )
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let output = registry
            .execute("process_output", &json!({"id": id}))
            .await
            .unwrap();
        assert!(output.contains("hello"), "output: {output}");
        assert!(output.contains("exited"), "output: {output}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_background_rejects_symlinked_metadata_directory() {
        use std::os::unix::fs::symlink;

        let root = make_temp_path_root();
        let outside = root.with_file_name(format!(
            "dcode_bg_external_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join(".dcode")).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );

        let result = registry
            .execute("run_background", &json!({"command": "printf leaked"}))
            .await;
        let external_process_directory_was_created = outside.join("processes").exists();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);

        assert!(
            !external_process_directory_was_created,
            "background log directory was created outside the workspace"
        );
        assert!(
            result.is_err(),
            "symlinked metadata directory must be rejected"
        );
    }

    #[test]
    fn background_ids_are_unique_within_the_same_millisecond() {
        let first = background_id_at(1234);
        let second = background_id_at(1234);
        assert_ne!(first, second);
    }

    #[tokio::test]
    async fn background_log_collision_does_not_truncate_existing_file() {
        let root = make_temp_path_root();
        let existing = root.join("bg-123-456-7.log");
        std::fs::write(&existing, b"preexisting user log").unwrap();

        let result = create_background_log_at(&root, "bg-123-456-7").await;
        let contents = std::fs::read(&existing).unwrap();
        let rejected_collision = matches!(
            result,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists
        );
        let _ = std::fs::remove_dir_all(&root);

        assert!(rejected_collision, "existing log path must not be reopened");
        assert_eq!(contents, b"preexisting user log");
    }

    #[tokio::test]
    async fn background_log_allocator_retries_collision_without_truncating() {
        let root = make_temp_path_root();
        let collision_id = "bg-collision";
        let retry_id = "bg-retry";
        let existing = root.join(format!("{collision_id}.log"));
        std::fs::write(&existing, b"preexisting user log").unwrap();
        let mut ids = [collision_id, retry_id].into_iter();

        let result = create_background_log_with(&root, || ids.next().unwrap().to_string()).await;
        let contents = std::fs::read(&existing).unwrap();
        let allocated = result
            .as_ref()
            .ok()
            .map(|(id, log, _)| (id.clone(), log.exists()));
        drop(result);
        let _ = std::fs::remove_dir_all(&root);

        let (id, retry_log_exists) = allocated.expect("allocator should retry the collision");
        assert_eq!(id, retry_id);
        assert!(retry_log_exists, "retry must create a fresh log file");
        assert_eq!(contents, b"preexisting user log");
    }

    #[tokio::test]
    async fn process_wait_reports_exit_and_log_output() {
        let root = std::env::temp_dir().join(format!("dcode_wait_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute(
                "run_background",
                &json!({"command": "printf done; sleep 0.05"}),
            )
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let waited = registry
            .execute("process_wait", &json!({"id": id, "timeout_ms": 2_000}))
            .await
            .unwrap();
        let report: Value = serde_json::from_str(&waited).unwrap();
        assert_eq!(report["state"], "exited");
        assert_eq!(report["timed_out"], false);
        assert_eq!(report["exit_code"], 0);
        assert_eq!(report["success"], true);
        assert!(report["output"].as_str().unwrap().contains("done"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_wait_respects_deadline_when_descendant_keeps_pipe_open() {
        let root =
            std::env::temp_dir().join(format!("dcode_wait_inherited_pipe_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute(
                "run_background",
                &json!({"command":"sleep 30 & echo $! > child.pid; printf parent-output; exit 0"}),
            )
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let waited = tokio::time::timeout(
            Duration::from_millis(1_500),
            registry.execute("process_wait", &json!({"id":id,"timeout_ms":300})),
        )
        .await;

        if let Ok(pid) = std::fs::read_to_string(root.join("child.pid")) {
            let _ = std::process::Command::new("kill").arg(pid.trim()).status();
        }
        let waited = waited
            .expect("process_wait must not wait for an inherited pipe indefinitely")
            .unwrap();
        let report: Value = serde_json::from_str(&waited).unwrap();
        assert_eq!(report["state"], "exited");
        assert_eq!(report["exit_code"], 0);
        assert!(report["output"].as_str().unwrap().contains("parent-output"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn process_wait_returns_requested_log_tail() {
        let root = std::env::temp_dir().join(format!("dcode_wait_tail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute(
                "run_background",
                &json!({"command": "printf START; head -c 30000 /dev/zero | tr '\\000' x; printf END"}),
            )
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let waited = registry
            .execute(
                "process_wait",
                &json!({"id": id, "timeout_ms": 2_000, "tail": 32}),
            )
            .await
            .unwrap();
        let report: Value = serde_json::from_str(&waited).unwrap();
        let output = report["output"].as_str().unwrap();
        assert!(output.ends_with("END"));
        assert!(!output.contains("START"));
        assert!(output.len() <= 32);

        let capped_started = registry
            .execute(
                "run_background",
                &json!({"command": "head -c 60000 /dev/zero | tr '\\000' x; printf END"}),
            )
            .await
            .unwrap();
        let capped_id = serde_json::from_str::<Value>(&capped_started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let capped_waited = registry
            .execute(
                "process_wait",
                &json!({"id": capped_id, "timeout_ms": 2_000, "tail": 60_000}),
            )
            .await
            .unwrap();
        let capped_report: Value = serde_json::from_str(&capped_waited).unwrap();
        let capped_output = capped_report["output"].as_str().unwrap();
        assert_eq!(capped_output.len(), 50_000);
        assert!(capped_output.ends_with("END"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn process_wait_keeps_exit_result_if_kill_removes_process() {
        let root = std::env::temp_dir().join(format!("dcode_wait_kill_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = std::sync::Arc::new(ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        ));
        let started = registry
            .execute("run_background", &json!({"command": "printf raced"}))
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let mut output = String::new();
        for _ in 0..100 {
            output = registry
                .execute("process_output", &json!({"id": id}))
                .await
                .unwrap();
            if output.contains("exited") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(output.contains("exited"), "output: {output}");

        let guard = registry.processes.lock().await;
        let wait_registry = std::sync::Arc::clone(&registry);
        let wait_id = id.clone();
        let (wait_started_tx, wait_started_rx) = tokio::sync::oneshot::channel();
        let wait_task = tokio::spawn(async move {
            let _ = wait_started_tx.send(());
            wait_registry
                .execute("process_wait", &json!({"id": wait_id, "timeout_ms": 2_000}))
                .await
        });
        wait_started_rx.await.unwrap();
        tokio::task::yield_now().await;

        let kill_registry = std::sync::Arc::clone(&registry);
        let kill_id = id.clone();
        let (kill_started_tx, kill_started_rx) = tokio::sync::oneshot::channel();
        let kill_task = tokio::spawn(async move {
            let _ = kill_started_tx.send(());
            kill_registry
                .execute("process_kill", &json!({"id": kill_id}))
                .await
        });
        kill_started_rx.await.unwrap();
        tokio::task::yield_now().await;
        drop(guard);

        let waited = wait_task.await.unwrap().unwrap();
        let _ = kill_task.await.unwrap();
        let report: Value = serde_json::from_str(&waited).unwrap();
        assert_eq!(report["state"], "exited");
        assert!(report["output"].as_str().unwrap().contains("raced"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn process_wait_timeout_leaves_process_running_for_later_wait() {
        let root = std::env::temp_dir().join(format!("dcode_wait_timeout_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute(
                "run_background",
                &json!({"command": "sleep 0.3; printf after-timeout"}),
            )
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let first = registry
            .execute("process_wait", &json!({"id": id, "timeout_ms": 1}))
            .await
            .unwrap();
        let first: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(first["state"], "running");
        assert_eq!(first["timed_out"], true);
        let second = registry
            .execute("process_wait", &json!({"id": id, "timeout_ms": 2_000}))
            .await
            .unwrap();
        let second: Value = serde_json::from_str(&second).unwrap();
        assert_eq!(second["state"], "exited");
        assert!(second["output"].as_str().unwrap().contains("after-timeout"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn cancelling_process_wait_does_not_kill_the_child() {
        let root = std::env::temp_dir().join(format!("dcode_wait_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute("run_background", &json!({"command": "exec sleep 2"}))
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let args = json!({"id": id, "timeout_ms": 30_000});
        let wait = registry.execute("process_wait", &args);
        assert!(tokio::time::timeout(Duration::from_millis(50), wait)
            .await
            .is_err());
        let output = registry
            .execute("process_output", &json!({"id": id}))
            .await
            .unwrap();
        assert!(output.contains("running"), "output: {output}");
        registry
            .execute("process_kill", &json!({"id": id}))
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_kill_terminates_background_command_descendants() {
        let root = std::env::temp_dir().join(format!("dcode_kill_tree_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let marker = root.join("child-ran-after-kill");
        let pid_file = root.join("child.pid");
        let command = format!(
            "(sleep 0.5; printf leaked > {}) & echo $! > {}; wait",
            shell_quote_argument(&marker.to_string_lossy()),
            shell_quote_argument(&pid_file.to_string_lossy())
        );
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute("run_background", &json!({"command":command}))
            .await
            .unwrap();
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        for _ in 0..100 {
            if pid_file.is_file() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(pid_file.is_file(), "background child did not start");

        registry
            .execute("process_kill", &json!({"id":id}))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;

        assert!(
            !marker.exists(),
            "a descendant continued running after process_kill and wrote its marker"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn background_process_log_size_is_bounded_and_keeps_recent_output() {
        let root = std::env::temp_dir().join(format!("dcode_log_limit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );
        let started = registry
            .execute(
                "run_background",
                &json!({"command":"yes x | head -c 2097152"}),
            )
            .await
            .unwrap();
        let started: Value = serde_json::from_str(&started).unwrap();
        let id = started["id"].as_str().unwrap();
        let log_path = PathBuf::from(started["log"].as_str().unwrap());
        let waited = registry
            .execute(
                "process_wait",
                &json!({"id":id,"timeout_ms":30000,"tail":1000}),
            )
            .await
            .unwrap();
        let waited: Value = serde_json::from_str(&waited).unwrap();

        assert_eq!(waited["state"], "exited", "{waited}");
        let length = std::fs::metadata(&log_path).unwrap().len();
        assert!(
            length <= MAX_BACKGROUND_LOG_BYTES,
            "background log grew to {length} bytes"
        );
        assert!(
            waited["output"]
                .as_str()
                .unwrap()
                .contains("earlier process output truncated after 1 MiB"),
            "truncation was not reported to the caller"
        );
        let log = std::fs::read_to_string(&log_path).unwrap();
        assert!(log.ends_with("x\n"), "log did not retain the latest output");
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_pipe_is_drained_after_log_write_failure() {
        let (mut writer, reader) = tokio::io::duplex(16);
        let log_file = tokio::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .await
            .unwrap();
        let output = Arc::new(Mutex::new(log_file));
        let truncated = Arc::new(AtomicBool::new(false));
        let log_failed = Arc::new(AtomicBool::new(false));
        let copier = tokio::spawn(copy_process_output(
            Box::new(reader),
            output,
            truncated,
            log_failed.clone(),
        ));
        let data = vec![b'x'; 64 * 1024];

        let result = tokio::time::timeout(Duration::from_secs(1), writer.write_all(&data)).await;
        assert!(
            result.is_ok(),
            "log write failure stopped draining the child pipe"
        );
        assert!(
            result.unwrap().is_ok(),
            "log write error closed the output pipe"
        );
        drop(writer);
        copier.await.unwrap();
        assert!(log_failed.load(Ordering::Relaxed));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn background_process_log_directory_and_file_are_private() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("dcode_log_private_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let directory = background_log_directory(&root).unwrap();
        let (log, file) = create_background_log_at(&directory, "private-test")
            .await
            .unwrap();
        drop(file);

        assert_eq!(
            std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&log).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn log_tail_preserves_unicode_boundaries() {
        assert_eq!(tail_text("aé中", 4), "é中");
        let root = std::env::temp_dir().join(format!("dcode_log_tail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let log = root.join("process.log");
        tokio::fs::write(&log, "aé中").await.unwrap();
        assert_eq!(read_log_tail(&log, 4).await, "é中");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_workspace_finds_seeded_text() {
        let root = std::env::temp_dir().join(format!("dcode_search_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "fn needle() {}\n").unwrap();
        let out = search_workspace(&root, "needle", 5);
        assert!(out.contains("src/lib.rs"), "search output: {out}");
        assert!(out.contains("needle"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn search_finds_matches_when_path_is_a_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_search_file_{stamp}"));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("file.txt"), "needle\nother\n").unwrap();
        let registry = ToolRegistry::new(
            workspace.clone(),
            Config {
                workspace: workspace.clone(),
                ..Config::default()
            },
        );

        let output = registry
            .execute("search", &json!({"pattern":"needle","path":"file.txt"}))
            .await;
        let _ = std::fs::remove_dir_all(&workspace);

        assert_eq!(output.unwrap(), "file.txt:1: needle");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn search_does_not_follow_symlinked_files_or_directories_outside_workspace() {
        use std::os::unix::fs::symlink;

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("dcode_search_symlink_{stamp}"));
        let workspace = base.join("workspace");
        let outside = base.join("outside");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "DcodeSymlinkUnique marker\n").unwrap();
        symlink(&outside, workspace.join("linked-dir")).unwrap();
        symlink(
            outside.join("secret.txt"),
            workspace.join("linked-file.txt"),
        )
        .unwrap();

        let registry = ToolRegistry::new(
            workspace.clone(),
            Config {
                workspace,
                ..Config::default()
            },
        );
        let output = registry
            .execute("search", &json!({"pattern":"DcodeSymlinkUnique"}))
            .await
            .unwrap();

        assert_eq!(output, "no matches", "search output: {output}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn atomic_write_preserves_unrelated_legacy_temp_named_file() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_atomic_temp_collision_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("notes.txt");
        let legacy_temp = target.with_extension(format!("dcode-tmp-{}", std::process::id()));
        std::fs::write(&target, b"old destination").unwrap();
        std::fs::write(&legacy_temp, b"unrelated user data").unwrap();
        let registry = ToolRegistry::new(
            root.clone(),
            Config {
                workspace: root.clone(),
                ..Config::default()
            },
        );

        registry
            .atomic_write(&target, b"new destination")
            .await
            .unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new destination");
        assert_eq!(
            std::fs::read(&legacy_temp).unwrap(),
            b"unrelated user data",
            "atomic write must not truncate or consume an unrelated sibling file"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    struct RecordingRunner(std::sync::Mutex<Vec<String>>);
    impl ShellRunner for RecordingRunner {
        fn run(&self, _workspace: &Path, script: &str, _timeout: Duration) -> Result<ShellResult> {
            self.0.lock().unwrap().push(script.to_string());
            Ok(ShellResult {
                exit_code: 0,
                stdout: "injected".into(),
                stderr: String::new(),
            })
        }
    }

    #[tokio::test]
    async fn injected_runner_handles_foreground_command_check_and_tests() {
        struct Reset(i64);
        impl Drop for Reset {
            fn drop(&mut self) {
                let _ = unregister_workspace_shell_runner(self.0);
            }
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_injected_shell_{stamp}"));
        let owner = i64::try_from(stamp % i64::MAX as u128).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
        )
        .unwrap();
        let runner = Arc::new(RecordingRunner(std::sync::Mutex::new(Vec::new())));
        register_workspace_shell_runner(&root, owner, runner.clone()).unwrap();
        let _reset = Reset(owner);
        let registry = ToolRegistry::new(root.clone(), Config::default());
        let command_output = registry
            .execute("run_command", &json!({"command":"echo command"}))
            .await
            .unwrap();
        assert!(command_output.contains("injected"));
        let check_output: Value =
            serde_json::from_str(&registry.execute("check", &json!({})).await.unwrap()).unwrap();
        assert_eq!(check_output["passed"], true);
        let test_output: Value = serde_json::from_str(
            &registry
                .execute("run_tests", &json!({"command":"echo tests"}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(test_output["passed"], true);
        let scripts = runner.0.lock().unwrap();
        assert!(scripts.contains(&"echo command".to_string()));
        assert!(scripts.contains(&"echo tests".to_string()));
        assert_eq!(scripts.len(), 5); // command + three Cargo checks + explicit test
        drop(scripts);
        drop(registry);
        let _ = std::fs::remove_dir_all(root);
    }

    struct CapturingSpawner {
        working_directories: Arc<std::sync::Mutex<Vec<PathBuf>>>,
    }

    struct SuccessfulControl;

    #[async_trait::async_trait]
    impl dcode_rpc::ProcessControl for SuccessfulControl {
        async fn try_wait(&mut self) -> Result<Option<i32>> {
            Ok(Some(7))
        }

        async fn kill(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl dcode_rpc::ProcessSpawner for CapturingSpawner {
        async fn spawn(
            &self,
            _program: &str,
            _args: &[String],
            _env: &HashMap<String, String>,
            cwd: &Path,
            _mode: ProcessMode,
        ) -> Result<dcode_rpc::SpawnedProcess> {
            self.working_directories
                .lock()
                .unwrap()
                .push(cwd.to_path_buf());
            let (mut writer, stdout) = tokio::io::duplex(64);
            writer.write_all(b"from registered backend").await?;
            drop(writer);
            Ok(dcode_rpc::SpawnedProcess {
                stdin: None,
                stdout: Box::new(stdout),
                stderr: None,
                control: Box::new(SuccessfulControl),
            })
        }
    }

    #[tokio::test]
    async fn captured_process_uses_registered_backend_for_nested_worktree() {
        struct Unregister(i64);
        impl Drop for Unregister {
            fn drop(&mut self) {
                let _ = dcode_rpc::unregister_workspace_process_spawner(self.0);
            }
        }

        let owner = 3_000_000 + i64::from(std::process::id());
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let workspace = std::env::temp_dir().join(format!("dcode_capture_workspace_{stamp}"));
        let nested = workspace.join(".dcode/worktrees/agent");
        std::fs::create_dir_all(&nested).unwrap();
        let working_directories = Arc::new(std::sync::Mutex::new(Vec::new()));
        let spawner = Arc::new(CapturingSpawner {
            working_directories: working_directories.clone(),
        });
        let _unregister = Unregister(owner);
        dcode_rpc::register_workspace_process_spawner(&workspace, owner, spawner).unwrap();

        let result = capture_process_output("git", &["status".into()], &nested)
            .await
            .unwrap();

        assert_eq!(result.exit_code, 7);
        assert_eq!(result.stdout, b"from registered backend");
        assert!(result.stderr.is_empty());
        assert_eq!(
            &*working_directories.lock().unwrap(),
            std::slice::from_ref(&nested)
        );
        std::fs::remove_dir_all(workspace).unwrap();
    }
}
type WorkspaceShellRunnerRegistration = (i64, Arc<dyn ShellRunner>);
type WorkspaceShellRunnerMap = HashMap<OsString, Vec<WorkspaceShellRunnerRegistration>>;

static WORKSPACE_SHELL_RUNNERS: OnceLock<RwLock<WorkspaceShellRunnerMap>> = OnceLock::new();
