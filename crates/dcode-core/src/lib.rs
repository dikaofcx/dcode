pub mod opencode;
pub mod rewind;
pub mod settings;
pub mod shared_provider;

pub use settings::{HookConfig, LspServerConfig, McpServerConfig, PermissionRule, ResolvedModel};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static NEXT_TEMP_FILE_ID: AtomicU64 = AtomicU64::new(1);
static PORTABLE_FILE_LOCKS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

#[derive(Clone, Debug)]
pub struct Config {
    pub model: String,
    pub base_url: String,
    pub api_key: String,
    pub workspace: PathBuf,
    pub auto_approve: bool,
    pub denied: Vec<String>,
    pub max_steps: usize,
    pub max_chars: usize,
    pub command_timeout_secs: u64,
    pub allow_commands: Vec<String>,
    pub instructions: String,
    pub persist_sessions: bool,
    pub mcp_servers: Vec<McpServerConfig>,
    pub lsp_servers: Vec<LspServerConfig>,
    pub permissions: Vec<PermissionRule>,
    pub hooks: Vec<HookConfig>,
    pub web_allow_hosts: Vec<String>,
    pub summarize: bool,
    pub protocol: String,
    pub vision_model: Option<ResolvedModel>,
    pub plan_mode: bool,
    pub sandbox_commands: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "gpt-4o-mini".into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            workspace: std::path::PathBuf::from("."),
            auto_approve: false,
            denied: Vec::new(),
            max_steps: 12,
            max_chars: 24_000,
            command_timeout_secs: 120,
            allow_commands: Vec::new(),
            instructions: String::new(),
            persist_sessions: true,
            mcp_servers: Vec::new(),
            lsp_servers: Vec::new(),
            permissions: Vec::new(),
            hooks: Vec::new(),
            web_allow_hosts: Vec::new(),
            summarize: true,
            protocol: "openai".into(),
            vision_model: None,
            plan_mode: false,
            sandbox_commands: false,
        }
    }
}

impl Config {
    pub fn is_denied(&self, tool: &str) -> bool {
        self.denied.iter().any(|d| d == tool)
    }

    /// Explicit permission rule: `Some(true)` allow without prompt,
    /// `Some(false)` deny, `None` no rule (fall back to approval flow).
    pub fn permission(&self, tool: &str, args: &serde_json::Value) -> Option<bool> {
        let paths: Vec<&str> = ["path", "src", "dst"]
            .iter()
            .filter_map(|key| args.get(*key).and_then(serde_json::Value::as_str))
            .collect();
        let command = args.get("command").and_then(serde_json::Value::as_str);
        for rule in &self.permissions {
            let action = rule.action.eq_ignore_ascii_case("allow");
            if !action && !rule.action.eq_ignore_ascii_case("deny") {
                continue;
            }
            if let Some(expected) = &rule.tool {
                if expected != "*" && expected != tool {
                    continue;
                }
            }
            if let Some(expected) = &rule.path {
                let hit = paths.iter().any(|p| {
                    if let Some(prefix) = expected.strip_suffix("**") {
                        p.starts_with(prefix)
                    } else {
                        p == expected
                    }
                });
                if !hit {
                    continue;
                }
            }
            if let Some(expected) = &rule.command {
                let hit = command
                    .map(|c| {
                        if expected == "*" {
                            true
                        } else if let Some(prefix) = expected.strip_suffix("*") {
                            c.strip_prefix(prefix)
                                .map(|suffix| {
                                    prefix.ends_with(char::is_whitespace)
                                        || suffix.is_empty()
                                        || suffix.starts_with(char::is_whitespace)
                                })
                                .unwrap_or(false)
                        } else {
                            c == expected
                        }
                    })
                    .unwrap_or(false);
                if !hit {
                    continue;
                }
            }
            return Some(action);
        }
        None
    }
}

/// A held advisory lock. On Android filesystems that reject OS locks, this
/// falls back to a process-local guard while retaining the lock file handle.
pub struct FileLock {
    _file: std::fs::File,
    portable_key: Option<PathBuf>,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if let Some(key) = self.portable_key.take() {
            if let Some(locks) = PORTABLE_FILE_LOCKS.get() {
                if let Ok(mut locks) = locks.lock() {
                    locks.remove(&key);
                }
            }
        } else {
            // Explicitly unlock so a briefly inherited child descriptor cannot
            // prolong the advisory lock after this guard is dropped.
            let _ = self._file.unlock();
        }
    }
}

/// Try to acquire a file lock without waiting. `Ok(None)` means another owner
/// holds the lock; unsupported Android filesystem locks use a process-local guard.
pub fn try_acquire_file_lock(path: &Path) -> std::io::Result<Option<FileLock>> {
    try_acquire_file_lock_with(path, std::fs::File::try_lock, cfg!(target_os = "android"))
}

/// Lower-level lock acquisition used by workspace crates and deterministic regression tests.
#[doc(hidden)]
pub fn try_acquire_file_lock_with(
    path: &Path,
    try_os_lock: impl FnOnce(&std::fs::File) -> Result<(), std::fs::TryLockError>,
    portable_fallback: bool,
) -> std::io::Result<Option<FileLock>> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match try_os_lock(&file) {
        Ok(()) => Ok(Some(FileLock {
            _file: file,
            portable_key: None,
        })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error))
            if portable_fallback && is_unsupported_file_lock(&error) =>
        {
            let name = path.file_name().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "lock path has no filename",
                )
            })?;
            let key = parent.canonicalize()?.join(name);
            let registry = PORTABLE_FILE_LOCKS.get_or_init(|| Mutex::new(HashSet::new()));
            let mut locks = registry
                .lock()
                .map_err(|_| std::io::Error::other("portable file-lock registry was poisoned"))?;
            if locks.insert(key.clone()) {
                Ok(Some(FileLock {
                    _file: file,
                    portable_key: Some(key),
                }))
            } else {
                Ok(None)
            }
        }
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

fn is_unsupported_file_lock(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::Unsupported || error.raw_os_error() == Some(38)
}

/// Acquire a blocking advisory file lock, waiting until another owner releases it.
pub fn acquire_file_lock(path: &Path) -> std::io::Result<FileLock> {
    loop {
        if let Some(lock) = try_acquire_file_lock(path)? {
            return Ok(lock);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Replace a file through a unique sibling temporary file.
pub fn atomic_write_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    atomic_write_file_inner(path, contents, None)
}

#[cfg(unix)]
pub(crate) fn atomic_write_file_with_mode(
    path: &Path,
    contents: &[u8],
    mode: u32,
) -> std::io::Result<()> {
    atomic_write_file_inner(path, contents, Some(mode))
}

fn atomic_write_file_inner(path: &Path, contents: &[u8], mode: Option<u32>) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let (temporary, mut file) = loop {
        let id = NEXT_TEMP_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), id));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(contents)?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(mode & 0o777))?;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

/// Append one project-memory fact under a cross-process lock and atomically replace the file.
pub fn append_project_memory(workspace: &Path, text: &str) -> std::io::Result<(usize, bool)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "memory text cannot be empty",
        ));
    }
    let root = workspace.canonicalize()?;
    let directory = root.join(".dcode");
    if std::fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "project memory directory must not be a symlink",
        ));
    }
    std::fs::create_dir_all(&directory)?;
    let directory_meta = std::fs::symlink_metadata(&directory)?;
    if directory_meta.file_type().is_symlink()
        || !directory_meta.is_dir()
        || !directory.canonicalize()?.starts_with(&root)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "project memory directory is not a real directory inside the workspace",
        ));
    }
    let lock_path = directory.join("memory.lock");
    if std::fs::symlink_metadata(&lock_path).is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "project memory lock must not be a symlink",
        ));
    }
    let _lock = acquire_file_lock(&lock_path)?;
    let path = directory.join("memory.md");
    if std::fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "project memory file must not be a symlink",
        ));
    }
    let mut body = match std::fs::read_to_string(&path) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    if body.lines().any(|line| line.trim() == trimmed) {
        return Ok((body.lines().count(), false));
    }
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(trimmed);
    body.push('\n');
    atomic_write_file(&path, body.as_bytes())?;
    Ok((body.lines().count(), true))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StreamResult {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub calls: u64,
}

impl Usage {
    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens.saturating_add(self.completion_tokens)
    }

    pub fn add(&mut self, result: &StreamResult) {
        self.prompt_tokens = self.prompt_tokens.saturating_add(result.prompt_tokens);
        self.completion_tokens = self
            .completion_tokens
            .saturating_add(result.completion_tokens);
        self.calls = self.calls.saturating_add(1);
    }
}

/// Live updates from the agent to the CLI or TUI.
pub enum AgentEvent {
    Delta(String),
    Step(usize),
    ToolStart {
        name: String,
        args: String,
    },
    ToolEnd {
        name: String,
        output: String,
        ok: bool,
    },
    ApprovalRequired {
        description: String,
        key: Option<String>,
    },
    Usage(Usage),
    Notice(String),
    ModelChanged(String),
    Theme(String),
    Done(String),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Safe,
    Write,
    Destructive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Approval {
    Deny,
    Once,
    /// Remember this command prefix for the rest of the session.
    Always(String),
}

#[async_trait]
pub trait Approver: Send + Sync {
    async fn approve(&self, description: &str) -> bool;
    async fn approve_choice(&self, description: &str) -> Approval {
        if self.approve(description).await {
            Approval::Once
        } else {
            Approval::Deny
        }
    }
    async fn approve_command(&self, description: &str, _key: Option<&str>) -> Approval {
        self.approve_choice(description).await
    }
}

pub struct AutoApprover;

#[async_trait]
impl Approver for AutoApprover {
    async fn approve(&self, _description: &str) -> bool {
        true
    }
}

pub fn cap(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_string()
    } else {
        let mut end = n;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}... [truncated]", &s[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_keeps_short_text_and_truncates_long_text() {
        assert_eq!(cap("abc", 10), "abc");
        assert!(cap("abcdefghij", 3).starts_with("abc"));
    }

    #[test]
    fn cap_truncates_utf8_only_at_character_boundaries() {
        let text = format!("{}é", "a".repeat(799));
        assert_eq!(
            cap(&text, 800),
            format!("{}... [truncated]", "a".repeat(799))
        );
        assert_eq!(cap("é", 0), "... [truncated]");
    }

    #[test]
    fn usage_counters_saturate_without_wrapping_total_tokens() {
        let mut usage = Usage::default();
        usage.add(&StreamResult {
            prompt_tokens: u64::MAX - 2,
            completion_tokens: 10,
            ..StreamResult::default()
        });
        assert_eq!(usage.prompt_tokens, u64::MAX - 2);
        assert_eq!(usage.completion_tokens, 10);
        assert_eq!(usage.total_tokens(), u64::MAX);

        usage.add(&StreamResult {
            prompt_tokens: 10,
            completion_tokens: 10,
            ..StreamResult::default()
        });
        assert_eq!(usage.completion_tokens, 20);
        assert_eq!(usage.total_tokens(), u64::MAX);
        assert_eq!(usage.calls, 2);

        let external = Usage {
            prompt_tokens: u64::MAX,
            completion_tokens: u64::MAX,
            ..Usage::default()
        };
        assert_eq!(external.total_tokens(), u64::MAX);
    }

    #[test]
    fn concurrent_project_memory_appends_are_locked_and_deduplicated() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_memory_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let workers = (0..8)
            .map(|index| {
                let root = root.clone();
                std::thread::spawn(move || {
                    append_project_memory(&root, &format!("fact {index}")).unwrap()
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            assert!(worker.join().unwrap().1);
        }
        assert!(!append_project_memory(&root, "fact 3").unwrap().1);
        let memory = std::fs::read_to_string(root.join(".dcode/memory.md")).unwrap();
        assert_eq!(memory.lines().count(), 8);
        for index in 0..8 {
            assert!(memory.lines().any(|line| line == format!("fact {index}")));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unsupported_os_file_lock_uses_process_guard_and_releases_on_drop() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_enosys_lock_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("session.lock");
        let unsupported = |_: &std::fs::File| {
            Err(std::fs::TryLockError::Error(
                std::io::Error::from_raw_os_error(38),
            ))
        };

        let first = try_acquire_file_lock_with(&path, unsupported, true)
            .unwrap()
            .expect("first owner should receive the Android-compatible fallback");
        let second = try_acquire_file_lock_with(
            &path,
            |_| {
                Err(std::fs::TryLockError::Error(
                    std::io::Error::from_raw_os_error(38),
                ))
            },
            true,
        )
        .unwrap();
        assert!(second.is_none(), "a concurrent owner must be rejected");

        drop(first);
        let third = try_acquire_file_lock_with(
            &path,
            |_| {
                Err(std::fs::TryLockError::Error(
                    std::io::Error::from_raw_os_error(38),
                ))
            },
            true,
        )
        .unwrap();
        assert!(
            third.is_some(),
            "the lock must become available after release"
        );
        drop(third);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_lock_drop_unlocks_when_a_cloned_descriptor_survives() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_cloned_lock_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("session.lock");
        let first = try_acquire_file_lock(&path).unwrap().unwrap();
        let inherited_descriptor = first._file.try_clone().unwrap();

        drop(first);
        let second = try_acquire_file_lock(&path).unwrap();
        assert!(
            second.is_some(),
            "a cloned descriptor must not keep a dropped advisory lock held"
        );
        drop(second);
        drop(inherited_descriptor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_memory_rejects_symlink_directory_and_file() {
        use std::os::unix::fs::symlink;

        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_memory_symlink_{id}"));
        let outside = std::env::temp_dir().join(format!("dcode_memory_outside_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        symlink(&outside, root.join(".dcode")).unwrap();
        let error = append_project_memory(&root, "must not escape").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!outside.exists());

        std::fs::remove_file(root.join(".dcode")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir(root.join(".dcode")).unwrap();
        symlink(outside.join("memory.md"), root.join(".dcode/memory.md")).unwrap();
        let error = append_project_memory(&root, "must not follow symlink").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    fn rule(
        action: &str,
        tool: Option<&str>,
        path: Option<&str>,
        command: Option<&str>,
    ) -> crate::settings::PermissionRule {
        crate::settings::PermissionRule {
            action: action.into(),
            tool: tool.map(str::to_string),
            path: path.map(str::to_string),
            command: command.map(str::to_string),
        }
    }

    #[test]
    fn permission_denies_path_prefix() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("deny", Some("delete_file"), Some("secret/**"), None));
        assert_eq!(
            config.permission("delete_file", &serde_json::json!({"path":"secret/a.txt"})),
            Some(false)
        );
        assert_eq!(
            config.permission("delete_file", &serde_json::json!({"path":"public/a.txt"})),
            None
        );
    }

    #[test]
    fn permission_allows_command_prefix() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("cargo *")));
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo test"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"rm -rf x"})),
            None
        );
    }

    #[test]
    fn permission_command_without_wildcard_requires_exact_match() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("cargo")));
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo test"})),
            None
        );
    }

    #[test]
    fn permission_command_suffix_wildcard_respects_token_boundary() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("cargo*")));
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo test"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargoevil"})),
            None
        );
    }

    #[test]
    fn permission_command_star_space_matches_argument_commands() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("cargo *")));
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo test"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo"})),
            None
        );
    }

    #[test]
    fn permission_command_global_wildcard_matches_any_command() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("*")));
        assert_eq!(
            config.permission(
                "run_command",
                &serde_json::json!({"command":"anything at all"})
            ),
            Some(true)
        );
    }
}
