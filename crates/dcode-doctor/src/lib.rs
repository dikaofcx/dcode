//! Read-only environment diagnostics. No prompts, no network, no writes outside
//! the workspace probe file.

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

fn present(binary: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let candidate = dir.join(binary);
                candidate.is_file()
            })
        })
        .unwrap_or(false)
}

pub fn check(workspace: &Path) -> DoctorReport {
    let probe = workspace
        .join(".dcode")
        .join(format!(".doctor-{}", std::process::id()));
    let writable = std::fs::create_dir_all(probe.parent().unwrap_or(Path::new("."))).is_ok()
        && std::fs::write(&probe, b"ok").is_ok();
    let _ = std::fs::remove_file(&probe);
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
        assert!(report.tools >= 39);
        assert!(report.git);
    }
}
