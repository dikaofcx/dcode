use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, OnceLock, RwLock};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::{Child, Command};
use tokio::time::{sleep, Duration};

pub type BoxAsyncRead = Box<dyn AsyncRead + Send + Unpin>;
pub type BoxAsyncWrite = Box<dyn AsyncWrite + Send + Unpin>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessMode {
    /// Full-duplex stdin/stdout for MCP or LSP JSON-RPC.
    Stdio,
    /// Null stdin and separately captured stdout/stderr for a background shell job.
    Background,
}

#[async_trait]
pub trait ProcessControl: Send {
    /// Returns `None` while running and the exit code (or -1 when unavailable) after exit.
    async fn try_wait(&mut self) -> Result<Option<i32>>;

    async fn kill(&mut self) -> Result<()>;

    async fn wait(&mut self) -> Result<i32> {
        loop {
            if let Some(code) = self.try_wait().await? {
                return Ok(code);
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
}

pub struct SpawnedProcess {
    pub stdin: Option<BoxAsyncWrite>,
    pub stdout: BoxAsyncRead,
    pub stderr: Option<BoxAsyncRead>,
    pub control: Box<dyn ProcessControl>,
}

#[async_trait]
pub trait ProcessSpawner: Send + Sync {
    async fn spawn(
        &self,
        program: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: &Path,
        mode: ProcessMode,
    ) -> Result<SpawnedProcess>;

    async fn spawn_shell(
        &self,
        script: &str,
        cwd: &Path,
        mode: ProcessMode,
    ) -> Result<SpawnedProcess> {
        let (program, args) = host_shell_argv(script);
        self.spawn(&program, &args, &HashMap::new(), cwd, mode)
            .await
    }
}

type WorkspaceSpawnerRegistration = (i64, Arc<dyn ProcessSpawner>);
type WorkspaceSpawnerMap = HashMap<OsString, Vec<WorkspaceSpawnerRegistration>>;

static PROCESS_SPAWNER: OnceLock<RwLock<Option<Arc<dyn ProcessSpawner>>>> = OnceLock::new();
static WORKSPACE_PROCESS_SPAWNERS: OnceLock<RwLock<WorkspaceSpawnerMap>> = OnceLock::new();

/// Install or clear the process backend used by RPC and background-process tools.
pub fn set_process_spawner(spawner: Option<Arc<dyn ProcessSpawner>>) {
    *PROCESS_SPAWNER
        .get_or_init(|| RwLock::new(None))
        .write()
        .expect("process spawner lock poisoned") = spawner;
}

/// Register a process backend for one exact workspace and owning session.
pub fn register_workspace_process_spawner(
    workspace: &Path,
    owner: i64,
    spawner: Arc<dyn ProcessSpawner>,
) -> Result<()> {
    let mut workspaces = WORKSPACE_PROCESS_SPAWNERS
        .get_or_init(|| RwLock::new(HashMap::new()))
        .write()
        .map_err(|_| anyhow!("workspace process spawner registry lock was poisoned"))?;
    let registrations = workspaces
        .entry(workspace.as_os_str().to_os_string())
        .or_default();
    registrations.retain(|(registered_owner, _)| *registered_owner != owner);
    registrations.push((owner, spawner));
    Ok(())
}

/// Remove a session's workspace-specific process backend without disturbing others.
pub fn unregister_workspace_process_spawner(owner: i64) -> Result<()> {
    let Some(registry) = WORKSPACE_PROCESS_SPAWNERS.get() else {
        return Ok(());
    };
    let mut workspaces = registry
        .write()
        .map_err(|_| anyhow!("workspace process spawner registry lock was poisoned"))?;
    workspaces.retain(|_, registrations| {
        registrations.retain(|(registered_owner, _)| *registered_owner != owner);
        !registrations.is_empty()
    });
    Ok(())
}

fn installed_process_spawner(cwd: &Path) -> Option<Arc<dyn ProcessSpawner>> {
    let workspace_spawner = WORKSPACE_PROCESS_SPAWNERS.get().and_then(|registry| {
        registry.read().ok().and_then(|workspaces| {
            workspaces
                .iter()
                .filter(|(workspace, _)| cwd.starts_with(Path::new(workspace)))
                .max_by_key(|(workspace, _)| Path::new(workspace).components().count())
                .and_then(|(_, registrations)| registrations.last())
                .map(|(_, spawner)| spawner.clone())
        })
    });
    if workspace_spawner.is_some() {
        return workspace_spawner;
    }
    PROCESS_SPAWNER
        .get()
        .and_then(|lock| lock.read().ok().and_then(|spawner| spawner.clone()))
}

fn host_shell_argv(script: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd.exe".into(), vec!["/C".into(), script.into()])
    } else {
        ("sh".into(), vec!["-c".into(), script.into()])
    }
}

pub async fn spawn_process(
    program: &str,
    args: &[String],
    env: &HashMap<String, String>,
    cwd: &Path,
    mode: ProcessMode,
) -> Result<SpawnedProcess> {
    if let Some(spawner) = installed_process_spawner(cwd) {
        return spawner.spawn(program, args, env, cwd, mode).await;
    }
    LocalProcessSpawner
        .spawn(program, args, env, cwd, mode)
        .await
}

pub async fn spawn_shell_process(
    script: &str,
    cwd: &Path,
    mode: ProcessMode,
) -> Result<SpawnedProcess> {
    if let Some(spawner) = installed_process_spawner(cwd) {
        return spawner.spawn_shell(script, cwd, mode).await;
    }
    LocalProcessSpawner.spawn_shell(script, cwd, mode).await
}

struct LocalProcessSpawner;

#[async_trait]
impl ProcessSpawner for LocalProcessSpawner {
    async fn spawn(
        &self,
        program: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: &Path,
        mode: ProcessMode,
    ) -> Result<SpawnedProcess> {
        let mut command = Command::new(program);
        command
            .args(args)
            .envs(env.iter())
            .current_dir(cwd)
            .stdout(Stdio::piped())
            .kill_on_drop(mode == ProcessMode::Stdio);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        match mode {
            ProcessMode::Stdio => {
                command.stdin(Stdio::piped()).stderr(Stdio::null());
            }
            ProcessMode::Background => {
                command.stdin(Stdio::null()).stderr(Stdio::piped());
            }
        }
        let mut child = command.spawn()?;
        let stdin = match mode {
            ProcessMode::Stdio => Some(Box::new(
                child
                    .stdin
                    .take()
                    .ok_or_else(|| anyhow!("process stdin unavailable"))?,
            ) as BoxAsyncWrite),
            ProcessMode::Background => None,
        };
        let stdout = Box::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("process stdout unavailable"))?,
        ) as BoxAsyncRead;
        let stderr = if mode == ProcessMode::Background {
            Some(Box::new(
                child
                    .stderr
                    .take()
                    .ok_or_else(|| anyhow!("process stderr unavailable"))?,
            ) as BoxAsyncRead)
        } else {
            None
        };
        Ok(SpawnedProcess {
            stdin,
            stdout,
            stderr,
            control: Box::new(LocalProcessControl {
                child,
                kill_process_tree: true,
            }),
        })
    }
}

struct LocalProcessControl {
    child: Child,
    kill_process_tree: bool,
}

#[async_trait]
impl ProcessControl for LocalProcessControl {
    async fn try_wait(&mut self) -> Result<Option<i32>> {
        Ok(self
            .child
            .try_wait()?
            .map(|status| status.code().unwrap_or(-1)))
    }

    async fn kill(&mut self) -> Result<()> {
        if self.kill_process_tree {
            if let Some(pid) = self.child.id() {
                #[cfg(unix)]
                {
                    // Managed processes are launched as a new process group. A
                    // negative PID targets the process and every descendant that
                    // remains in that group.
                    let result = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
                    if result == 0 {
                        return Ok(());
                    }
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::ESRCH) {
                        return Err(error.into());
                    }
                }
                #[cfg(windows)]
                {
                    let status = std::process::Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .status()?;
                    if status.success() {
                        return Ok(());
                    }
                    return Err(anyhow!("taskkill failed to stop process tree {pid}"));
                }
            }
        }
        self.child.kill().await?;
        Ok(())
    }

    async fn wait(&mut self) -> Result<i32> {
        Ok(self.child.wait().await?.code().unwrap_or(-1))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        installed_process_spawner, register_workspace_process_spawner, spawn_process,
        unregister_workspace_process_spawner, ProcessMode, ProcessSpawner, SpawnedProcess,
    };
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn local_stdio_process_keeps_bidirectional_pipes() {
        let mut process = spawn_process(
            "sh",
            &["-c".into(), "read value; printf 'got:%s' \"$value\"".into()],
            &HashMap::new(),
            Path::new("/tmp"),
            ProcessMode::Stdio,
        )
        .await
        .unwrap();
        use tokio::io::AsyncWriteExt;
        process
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"hello\n")
            .await
            .unwrap();
        process.stdin.take();
        let mut output = String::new();
        process.stdout.read_to_string(&mut output).await.unwrap();
        assert_eq!(output, "got:hello");
        assert_eq!(process.control.wait().await.unwrap(), 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn killing_stdio_process_stops_descendants() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_stdio_tree_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut process = spawn_process(
            "sh",
            &[
                "-c".into(),
                "(touch child-started; sleep 0.7; touch child-leaked) & wait".into(),
            ],
            &HashMap::new(),
            &root,
            ProcessMode::Stdio,
        )
        .await
        .unwrap();
        let started = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !root.join("child-started").exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok();
        let killed = process.control.kill().await;
        let waited =
            tokio::time::timeout(std::time::Duration::from_secs(2), process.control.wait()).await;
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        let leaked = root.join("child-leaked").exists();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(started, "stdio process did not start its child");
        assert!(killed.is_ok());
        assert!(waited.is_ok(), "stdio parent was not reaped");
        assert!(!leaked, "stdio descendant survived parent cleanup");
    }

    #[tokio::test]
    async fn background_process_exposes_both_output_streams_and_status() {
        let mut process = spawn_process(
            "sh",
            &["-c".into(), "printf out; printf err >&2".into()],
            &HashMap::new(),
            Path::new("/tmp"),
            ProcessMode::Background,
        )
        .await
        .unwrap();
        let mut stdout = String::new();
        process.stdout.read_to_string(&mut stdout).await.unwrap();
        let mut stderr = String::new();
        process
            .stderr
            .as_mut()
            .unwrap()
            .read_to_string(&mut stderr)
            .await
            .unwrap();
        assert_eq!(stdout, "out");
        assert_eq!(stderr, "err");
        assert_eq!(process.control.wait().await.unwrap(), 0);
    }

    struct TestSpawner;

    #[async_trait::async_trait]
    impl ProcessSpawner for TestSpawner {
        async fn spawn(
            &self,
            _program: &str,
            _args: &[String],
            _env: &HashMap<String, String>,
            _cwd: &Path,
            _mode: ProcessMode,
        ) -> anyhow::Result<SpawnedProcess> {
            unreachable!("routing regression test does not spawn a child")
        }
    }

    #[test]
    fn concurrent_sessions_keep_process_backends_bound_to_their_workspace() {
        let owner_a = 1_000_000 + i64::from(std::process::id());
        let owner_b = owner_a + 1;
        let workspace_a = PathBuf::from(format!("/tmp/dcode-project-a-{}", owner_a));
        let workspace_b = PathBuf::from(format!("/tmp/dcode-project-b-{}", owner_a));
        let spawner_a: Arc<dyn ProcessSpawner> = Arc::new(TestSpawner);
        let spawner_b: Arc<dyn ProcessSpawner> = Arc::new(TestSpawner);

        register_workspace_process_spawner(&workspace_a, owner_a, spawner_a.clone()).unwrap();
        register_workspace_process_spawner(&workspace_b, owner_b, spawner_b.clone()).unwrap();

        assert!(Arc::ptr_eq(
            &installed_process_spawner(&workspace_a).unwrap(),
            &spawner_a
        ));
        assert!(Arc::ptr_eq(
            &installed_process_spawner(&workspace_b).unwrap(),
            &spawner_b
        ));
        let nested = workspace_a
            .join(".dcode")
            .join("worktrees")
            .join("branch-a");
        let similarly_named = PathBuf::from(format!("{}-other", workspace_a.display()));
        assert!(Arc::ptr_eq(
            &installed_process_spawner(&nested).unwrap(),
            &spawner_a
        ));
        assert!(installed_process_spawner(&similarly_named).is_none());

        unregister_workspace_process_spawner(owner_a).unwrap();
        assert!(installed_process_spawner(&workspace_a).is_none());
        assert!(Arc::ptr_eq(
            &installed_process_spawner(&workspace_b).unwrap(),
            &spawner_b
        ));
        unregister_workspace_process_spawner(owner_b).unwrap();
        assert!(installed_process_spawner(&workspace_b).is_none());
    }
}
