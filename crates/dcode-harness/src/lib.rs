use anyhow::Result;
use dcode_agent::Agent;
use dcode_client::ScriptedTransport;
use dcode_core::{AgentEvent, AutoApprover, Config, StreamResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

#[derive(Debug, Deserialize)]
pub struct Case {
    pub name: String,
    pub prompt: String,
    pub script: Vec<StreamResult>,
    #[serde(default)]
    pub expect_text_contains: Option<String>,
    #[serde(default)]
    pub expect_tools: Vec<String>,
    #[serde(default)]
    pub expect_files: HashMap<String, String>,
    #[serde(default)]
    pub seed_files: HashMap<String, String>,
    #[serde(default)]
    pub expect_error: bool,
    #[serde(default)]
    pub expect_no_tools: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Suite {
    pub cases: Vec<Case>,
}

#[derive(Debug, Serialize)]
pub struct CaseResult {
    pub name: String,
    pub passed: bool,
    pub attempts: usize,
    pub duration_ms: u128,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub pass_rate: f64,
    pub duration_ms: u128,
    pub results: Vec<CaseResult>,
}

#[derive(Clone, Debug, Default)]
pub struct HarnessOptions {
    pub filters: Vec<String>,
    pub jobs: usize,
    pub retries: usize,
    pub only_failed: bool,
}

pub async fn run_suite(suite: Suite, base: &Config, options: &HarnessOptions) -> Result<Report> {
    let started = Instant::now();
    let filters: Vec<String> = options
        .filters
        .iter()
        .map(|f| f.to_ascii_lowercase())
        .collect();
    let cases: Vec<Case> = suite
        .cases
        .into_iter()
        .filter(|case| {
            if filters.is_empty() {
                return true;
            }
            let name = case.name.to_ascii_lowercase();
            filters.iter().any(|f| name.contains(f))
        })
        .collect();

    let jobs = options.jobs.max(1);
    let mut pending = cases.into_iter();
    let mut running = JoinSet::new();
    for _ in 0..jobs {
        if let Some(case) = pending.next() {
            running.spawn(run_with_retry(case, base.clone(), options.retries));
        }
    }

    let mut results = Vec::new();
    while let Some(joined) = running.join_next().await {
        match joined {
            Ok(result) => {
                if options.only_failed && result.passed {
                    continue;
                }
                results.push(result);
            }
            Err(e) => results.push(CaseResult {
                name: "worker".into(),
                passed: false,
                attempts: 0,
                duration_ms: 0,
                reason: format!("worker failed: {e}"),
            }),
        }
        if let Some(case) = pending.next() {
            running.spawn(run_with_retry(case, base.clone(), options.retries));
        }
    }
    results.sort_by(|a, b| a.name.cmp(&b.name));

    let total = results.len();
    let passed = results.iter().filter(|r| r.passed).count();
    Ok(Report {
        total,
        passed,
        failed: total - passed,
        pass_rate: if total == 0 {
            0.0
        } else {
            (passed as f64 / total as f64) * 100.0
        },
        duration_ms: started.elapsed().as_millis(),
        results,
    })
}

async fn run_with_retry(case: Case, base: Config, retries: usize) -> CaseResult {
    let mut last = None;
    for attempt in 1..=retries.saturating_add(1) {
        let started = Instant::now();
        let mut result = run_case(&case, &base).await;
        result.attempts = attempt;
        result.duration_ms = started.elapsed().as_millis();
        if result.passed || attempt > retries {
            return result;
        }
        last = Some(result.reason);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    CaseResult {
        name: case.name,
        passed: false,
        attempts: retries + 1,
        duration_ms: 0,
        reason: last.unwrap_or_else(|| "no attempts".into()),
    }
}

async fn run_case(case: &Case, base: &Config) -> CaseResult {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "dcode-harness-{stamp}-{}",
        case.name.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
    ));
    run_case_at(case, base, &root).await
}

async fn run_case_at(case: &Case, base: &Config, root: &Path) -> CaseResult {
    if let Err(error) = prepare_seed_files(root, &case.seed_files).await {
        let _ = tokio::fs::remove_dir_all(root).await;
        return CaseResult {
            name: case.name.clone(),
            passed: false,
            attempts: 1,
            duration_ms: 0,
            reason: format!("failed to prepare seed files: {error}"),
        };
    }

    let mut config = base.clone();
    config.workspace = root.to_path_buf();
    config.auto_approve = true;
    config.api_key = "harness".into();
    config.persist_sessions = false;

    let (tx, mut rx) = mpsc::unbounded_channel();
    let transport = Box::new(ScriptedTransport::new(case.script.clone()));
    let mut agent = Agent::new(config, transport, Arc::new(AutoApprover), tx);
    let outcome = agent.run(&case.prompt).await;
    drop(agent);

    let mut tool_names = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let AgentEvent::ToolStart { name, .. } = event {
            tool_names.push(name);
        }
    }

    let mut reasons = Vec::new();
    let failed = outcome.is_err();
    if failed != case.expect_error {
        reasons.push(format!(
            "error mismatch: got {failed}, expected {}",
            case.expect_error
        ));
    }
    if let Some(expected) = &case.expect_text_contains {
        let text = outcome.as_deref().unwrap_or("");
        if !text.contains(expected) {
            reasons.push(format!("text missing {expected:?}"));
        }
    }
    for expected in &case.expect_tools {
        if !tool_names.iter().any(|n| n == expected) {
            reasons.push(format!("tool {expected} not called"));
        }
    }
    for unexpected in &case.expect_no_tools {
        if tool_names.iter().any(|n| n == unexpected) {
            reasons.push(format!("tool {unexpected} was called"));
        }
    }
    for (rel, expected) in &case.expect_files {
        match tokio::fs::read_to_string(root.join(rel)).await {
            Ok(actual) if &actual == expected => {}
            Ok(actual) => reasons.push(format!(
                "file {rel} mismatch: got {:?}, expected {:?}",
                diagnostic_preview(&actual, 60),
                diagnostic_preview(expected, 60)
            )),
            Err(e) => reasons.push(format!("file {rel} missing: {e}")),
        }
    }

    let _ = tokio::fs::remove_dir_all(root).await;
    CaseResult {
        name: case.name.clone(),
        passed: reasons.is_empty(),
        attempts: 1,
        duration_ms: 0,
        reason: reasons.join("; "),
    }
}

fn diagnostic_preview(text: &str, max_bytes: usize) -> &str {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

async fn prepare_seed_files(root: &Path, seed_files: &HashMap<String, String>) -> Result<()> {
    tokio::fs::create_dir_all(root).await?;
    let root = tokio::fs::canonicalize(root).await?;
    let mut validated = Vec::with_capacity(seed_files.len());

    // Validate every destination before creating any seeded file.
    for (rel, content) in seed_files {
        let relative = Path::new(rel);
        if relative.is_absolute()
            || relative.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            anyhow::bail!("seed path {rel:?} must be relative and contain no traversal components");
        }

        let target = root.join(relative);
        let mut existing = target.as_path();
        while !tokio::fs::try_exists(existing).await? {
            existing = existing
                .parent()
                .ok_or_else(|| anyhow::anyhow!("seed path {rel:?} has no existing ancestor"))?;
        }
        let resolved_ancestor = tokio::fs::canonicalize(existing).await?;
        let suffix = target.strip_prefix(existing)?;
        let resolved_target = resolved_ancestor.join(suffix);
        if !resolved_target.starts_with(&root) {
            anyhow::bail!("seed path {rel:?} resolves outside the harness workspace");
        }
        validated.push((target, content));
    }

    for (target, content) in validated {
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(target, content).await?;
    }
    Ok(())
}

pub fn load_suite(path: &PathBuf) -> Result<Suite> {
    let text = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn test_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "dcode-harness-test-{label}-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn seed_case(seed_files: HashMap<String, String>) -> Case {
        Case {
            name: "invalid-seed".into(),
            prompt: "test".into(),
            script: Vec::new(),
            expect_text_contains: None,
            expect_tools: Vec::new(),
            expect_files: HashMap::new(),
            seed_files,
            expect_error: false,
            expect_no_tools: Vec::new(),
        }
    }

    #[test]
    fn mismatch_diagnostic_preview_never_splits_utf8() {
        let crossing = format!("{}é", "a".repeat(59));
        assert_eq!(diagnostic_preview(&crossing, 60), &crossing[..59]);

        let boundary = format!("{}é", "a".repeat(60));
        assert_eq!(diagnostic_preview(&boundary, 60), &boundary[..60]);
    }

    #[tokio::test]
    async fn retry_count_is_additional_to_initial_attempt() {
        let case = Case {
            name: "retry-count".into(),
            prompt: "test".into(),
            script: Vec::new(),
            expect_text_contains: None,
            expect_tools: Vec::new(),
            expect_files: HashMap::new(),
            seed_files: HashMap::new(),
            expect_error: false,
            expect_no_tools: Vec::new(),
        };

        let result = run_with_retry(case, Config::default(), 1).await;
        assert!(!result.passed);
        assert_eq!(result.attempts, 2);
    }

    #[tokio::test]
    async fn rejects_traversal_seed_without_writing_outside_workspace() {
        let root = test_path("traversal");
        let outside = root.with_file_name(format!(
            "{}-outside",
            root.file_name().unwrap().to_string_lossy()
        ));
        let mut seeds = HashMap::new();
        seeds.insert(
            format!("../{}", outside.file_name().unwrap().to_string_lossy()),
            "should not write".into(),
        );
        seeds.insert("inside.txt".into(), "must not partially write".into());

        let error = prepare_seed_files(&root, &seeds).await.unwrap_err();
        assert!(error.to_string().contains("seed path"));
        assert!(!tokio::fs::try_exists(root.join("inside.txt"))
            .await
            .unwrap());
        assert!(!tokio::fs::try_exists(&outside).await.unwrap());
        let _ = tokio::fs::remove_dir_all(root).await;

        let mut case_seeds = HashMap::new();
        case_seeds.insert("../escape".into(), "no".into());
        let result = run_case(&seed_case(case_seeds), &Config::default()).await;
        assert!(!result.passed);
        assert!(result.reason.contains("failed to prepare seed files"));
    }

    #[tokio::test]
    async fn failed_seed_preparation_cleans_case_workspace() {
        let root = test_path("failed-seed-cleanup");
        let case = seed_case(HashMap::from([(
            String::from("../escape"),
            String::from("no"),
        )]));

        let result = run_case_at(&case, &Config::default(), &root).await;
        let workspace_left_behind = tokio::fs::try_exists(&root).await.unwrap();
        let _ = tokio::fs::remove_dir_all(&root).await;

        assert!(!result.passed);
        assert!(result.reason.contains("failed to prepare seed files"));
        assert!(
            !workspace_left_behind,
            "failed seed preparation must remove the temporary case workspace"
        );
    }

    #[tokio::test]
    async fn rejects_absolute_seed_path_without_writing_target() {
        let root = test_path("absolute");
        let outside = test_path("absolute-target");
        let mut seeds = HashMap::new();
        seeds.insert(
            outside.to_string_lossy().into_owned(),
            "should not write".into(),
        );

        let result = run_case(&seed_case(seeds), &Config::default()).await;
        assert!(!result.passed);
        assert!(result.reason.contains("failed to prepare seed files"));
        assert!(!tokio::fs::try_exists(&outside).await.unwrap());
        let _ = tokio::fs::remove_dir_all(root).await;
    }
}
