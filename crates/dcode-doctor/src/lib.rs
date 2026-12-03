//! Local environment diagnostics. No prompts or network; briefly writes and
//! removes a workspace probe file to test writability.

use dcode_telemetry::TelemetryReport;
use serde::Serialize;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static PROBE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const SANDBOX_BWRAP_PATH: &str = "/usr/bin/bwrap";

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub workspace: PathBuf,
    pub writable: bool,
    pub git: bool,
    pub bwrap: bool,
    pub chrome: bool,
    pub rust_analyzer: bool,
    pub python: bool,
    pub tools: usize,
    pub sessions: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

fn executable_file(candidate: &Path) -> bool {
    if !candidate.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(candidate)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn present_in_path(paths: Option<&OsStr>, binary: &str) -> bool {
    paths
        .map(|paths| std::env::split_paths(paths).any(|dir| executable_file(&dir.join(binary))))
        .unwrap_or(false)
}

fn present(binary: &str) -> bool {
    present_in_path(std::env::var_os("PATH").as_deref(), binary)
}

fn sandbox_bwrap_available_at(path: &Path) -> bool {
    executable_file(path)
}

fn workspace_probe_path(workspace: &Path, process_id: u32, sequence: u64) -> PathBuf {
    workspace.join(format!(".dcode-doctor-{process_id}-{sequence}"))
}

fn workspace_is_writable_with_sequence(workspace: &Path, process_id: u32, sequence: u64) -> bool {
    if !workspace.is_dir() {
        return false;
    }
    use std::io::Write;
    let mut sequence = sequence;
    for _ in 0..16 {
        let probe = workspace_probe_path(workspace, process_id, sequence);
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let Some(next_sequence) = sequence.checked_add(1) else {
                    return false;
                };
                sequence = next_sequence;
                continue;
            }
            Err(_) => return false,
        };
        let writable = file.write_all(b"ok").is_ok();
        drop(file);
        let _ = std::fs::remove_file(probe);
        return writable;
    }
    false
}

fn workspace_is_writable(workspace: &Path) -> bool {
    if !workspace.is_dir() {
        return false;
    }
    let sequence = PROBE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    workspace_is_writable_with_sequence(workspace, std::process::id(), sequence)
}

pub fn check(workspace: &Path) -> DoctorReport {
    let writable = workspace_is_writable(workspace);
    let telemetry =
        dcode_telemetry::summarize(workspace).unwrap_or_else(|_| TelemetryReport::default());
    DoctorReport {
        workspace: workspace.to_path_buf(),
        writable,
        git: present("git"),
        bwrap: sandbox_bwrap_available_at(Path::new(SANDBOX_BWRAP_PATH)),
        chrome: present("google-chrome") || present("chromium") || present("chromium-browser"),
        rust_analyzer: present("rust-analyzer"),
        python: present("python3"),
        tools: dcode_tools::ToolRegistry::schemas().len(),
        sessions: telemetry.sessions,
        prompt_tokens: telemetry.prompt_tokens,
        completion_tokens: telemetry.completion_tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnose_current_workspace() {
        let report = check(Path::new("."));
        assert!(report.writable);
        assert!(report.tools >= 54);
        assert!(report.git);
    }

    #[test]
    fn check_on_new_workspace_does_not_leave_dcode_directory() {
        let workspace = std::env::temp_dir().join(format!(
            "dcode-doctor-clean-workspace-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&workspace);
        std::fs::create_dir_all(&workspace).unwrap();

        let report = check(&workspace);

        assert!(report.writable);
        assert!(!workspace.join(".dcode").exists());
        std::fs::remove_dir_all(workspace).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn bwrap_diagnostic_does_not_accept_a_path_alias_outside_the_sandbox_location() {
        use std::os::unix::fs::PermissionsExt;

        let root =
            std::env::temp_dir().join(format!("dcode-doctor-bwrap-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path_dir = root.join("path-bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        let alias = path_dir.join("bwrap");
        std::fs::write(&alias, b"test shim").unwrap();
        std::fs::set_permissions(&alias, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([path_dir.as_path()]).unwrap();

        assert!(present_in_path(Some(&path), "bwrap"));
        assert!(!sandbox_bwrap_available_at(&root.join("usr/bin/bwrap")));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn writable_probe_targets_workspace_root() {
        let workspace = Path::new("sample-workspace");
        let probe = workspace_probe_path(workspace, 4242, 1);
        let dcode = workspace.join(".dcode");
        assert_eq!(probe.parent(), Some(workspace));
        assert_ne!(probe.parent(), Some(dcode.as_path()));
    }

    #[test]
    fn stale_probe_file_does_not_make_writable_workspace_appear_read_only() {
        let workspace =
            std::env::temp_dir().join(format!("dcode-doctor-stale-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&workspace);
        std::fs::create_dir_all(&workspace).unwrap();
        let stale_probe = workspace_probe_path(&workspace, 4242, 0);
        let stale_contents = b"left by an interrupted prior doctor run";
        std::fs::write(&stale_probe, stale_contents).unwrap();

        let writable = workspace_is_writable_with_sequence(&workspace, 4242, 0);
        let preserved = std::fs::read(&stale_probe).ok();
        let _ = std::fs::remove_dir_all(&workspace);

        assert!(writable, "a stale probe-name collision should be skipped");
        assert_eq!(preserved.as_deref(), Some(stale_contents.as_slice()));
    }

    #[cfg(unix)]
    #[test]
    fn ignores_files_without_execute_permission() {
        use std::os::unix::fs::PermissionsExt;

        let path = std::env::temp_dir().join(format!(
            "dcode-doctor-non-executable-{}",
            std::process::id()
        ));
        std::fs::write(&path, b"not executable").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert!(!executable_file(&path));
        assert!(!sandbox_bwrap_available_at(&path));

        std::fs::remove_file(path).unwrap();
    }
}
