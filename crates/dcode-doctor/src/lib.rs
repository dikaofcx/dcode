//! Local environment diagnostics. No prompts or network; briefly writes and
//! removes a workspace probe file to test writability.

use dcode_telemetry::TelemetryReport;
use serde::Serialize;
use std::path::{Path, PathBuf};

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

fn present(binary: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| executable_file(&dir.join(binary))))
        .unwrap_or(false)
}

pub fn check(workspace: &Path) -> DoctorReport {
    let dcode_dir = workspace.join(".dcode");
    let dir_existed = dcode_dir.exists();
    let probe = dcode_dir.join(format!(".doctor-{}", std::process::id()));
    let probe_created = !probe.exists()
        && std::fs::create_dir_all(&dcode_dir).is_ok()
        && std::fs::write(&probe, b"ok").is_ok();
    let writable = probe_created;
    if probe_created {
        let _ = std::fs::remove_file(&probe);
    }
    if !dir_existed {
        let _ = std::fs::remove_dir(&dcode_dir);
    }
    let telemetry =
        dcode_telemetry::summarize(workspace).unwrap_or_else(|_| TelemetryReport::default());
    DoctorReport {
        workspace: workspace.to_path_buf(),
        writable,
        git: present("git"),
        bwrap: present("bwrap"),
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
    fn ignores_files_without_execute_permission() {
        use std::os::unix::fs::PermissionsExt;

        let path = std::env::temp_dir().join(format!(
            "dcode-doctor-non-executable-{}",
            std::process::id()
        ));
        std::fs::write(&path, b"not executable").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert!(!executable_file(&path));

        std::fs::remove_file(path).unwrap();
    }
}
