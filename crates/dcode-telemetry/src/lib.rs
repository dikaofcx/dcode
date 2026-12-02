//! Local-only session telemetry.
//!
//! Reads `.dcode/sessions/*.json` and returns aggregate usage. Nothing leaves
//! the workspace and nothing is uploaded.

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct TelemetryReport {
    pub sessions: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub calls: u64,
    pub models: BTreeMap<String, usize>,
    pub malformed: usize,
}

fn is_real_directory(path: &Path) -> Result<bool> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if metadata.file_type().is_symlink() {
        anyhow::bail!("refusing symlinked telemetry directory: {}", path.display());
    }
    if !metadata.is_dir() {
        anyhow::bail!("telemetry path is not a directory: {}", path.display());
    }
    Ok(true)
}

pub fn summarize(workspace: &Path) -> Result<TelemetryReport> {
    let mut report = TelemetryReport::default();
    let dcode_dir = workspace.join(".dcode");
    if !is_real_directory(&dcode_dir)? {
        return Ok(report);
    }
    let dir = dcode_dir.join("sessions");
    if !is_real_directory(&dir)? {
        return Ok(report);
    }
    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        if entry.path().extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if !entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            report.malformed += 1;
            continue;
        };
        report.sessions += 1;
        if let Some(model) = value.get("model").and_then(Value::as_str) {
            *report.models.entry(model.to_string()).or_default() += 1;
        }
        if let Some(usage) = value.get("usage") {
            report.prompt_tokens = report.prompt_tokens.saturating_add(
                usage
                    .get("prompt_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            );
            report.completion_tokens = report.completion_tokens.saturating_add(
                usage
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            );
            report.calls = report
                .calls
                .saturating_add(usage.get("calls").and_then(Value::as_u64).unwrap_or(0));
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_reads_sessions_and_skips_bad_json() {
        let root = std::env::temp_dir().join(format!("dcode_tel_{}", std::process::id()));
        let dir = root.join(".dcode").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.json"),
            r#"{"model":"m1","usage":{"prompt_tokens":3,"completion_tokens":4,"calls":2}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("b.json"),
            r#"{"model":"m1","usage":{"prompt_tokens":5,"completion_tokens":6,"calls":1}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        let report = summarize(&root).unwrap();
        assert_eq!(report.sessions, 2);
        assert_eq!(report.prompt_tokens, 8);
        assert_eq!(report.completion_tokens, 10);
        assert_eq!(report.calls, 3);
        assert_eq!(report.models.get("m1"), Some(&2));
        assert_eq!(report.malformed, 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn summarize_ignores_session_symlinks_outside_workspace() {
        use std::os::unix::fs::symlink;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_tel_symlink_{stamp}"));
        let dir = root.join(".dcode").join("sessions");
        let external = root.with_file_name(format!("dcode_tel_external_{stamp}.json"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &external,
            r#"{"model":"outside-secret-model","usage":{"prompt_tokens":37,"completion_tokens":4,"calls":2}}"#,
        )
        .unwrap();
        symlink(&external, dir.join("linked.json")).unwrap();

        let report = summarize(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&external);

        assert_eq!(report, TelemetryReport::default());
    }

    #[cfg(unix)]
    #[test]
    fn summarize_rejects_symlinked_sessions_directory() {
        use std::os::unix::fs::symlink;

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_tel_dir_symlink_{stamp}"));
        let external = root.with_file_name(format!("dcode_tel_external_dir_{stamp}"));
        std::fs::create_dir_all(root.join(".dcode")).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(external.join("outside.json"), r#"{"usage":{"calls":9}}"#).unwrap();
        symlink(&external, root.join(".dcode").join("sessions")).unwrap();

        let result = summarize(&root);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&external);

        assert!(result.is_err());
    }

    #[test]
    fn summarize_saturates_extreme_usage_totals() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_tel_overflow_{stamp}"));
        let dir = root.join(".dcode").join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let max = serde_json::json!({
            "usage": {
                "prompt_tokens": u64::MAX,
                "completion_tokens": u64::MAX,
                "calls": u64::MAX
            }
        });
        let one = serde_json::json!({
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "calls": 1}
        });
        std::fs::write(dir.join("max.json"), max.to_string()).unwrap();
        std::fs::write(dir.join("one.json"), one.to_string()).unwrap();

        let report = summarize(&root).unwrap();
        assert_eq!(report.prompt_tokens, u64::MAX);
        assert_eq!(report.completion_tokens, u64::MAX);
        assert_eq!(report.calls, u64::MAX);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn summarize_reports_sessions_path_io_errors() {
        let root = std::env::temp_dir().join(format!("dcode_tel_file_{}", std::process::id()));
        std::fs::create_dir_all(root.join(".dcode")).unwrap();
        std::fs::write(root.join(".dcode/sessions"), "not a directory").unwrap();
        assert!(summarize(&root).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
