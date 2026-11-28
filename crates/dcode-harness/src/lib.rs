use anyhow::Result;
use dcode_agent::Agent;
use dcode_client::ScriptedTransport;
use dcode_core::{AgentEvent, AutoApprover, Config, StreamResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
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
    for attempt in 1..=retries.max(1) {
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
    let _ = tokio::fs::create_dir_all(&root).await;
    for (rel, content) in &case.seed_files {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let _ = tokio::fs::write(path, content).await;
    }

    let mut config = base.clone();
    config.workspace = root.clone();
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
                &actual[..actual.len().min(60)],
                &expected[..expected.len().min(60)]
            )),
            Err(e) => reasons.push(format!("file {rel} missing: {e}")),
        }
    }

    let _ = tokio::fs::remove_dir_all(&root).await;
    CaseResult {
        name: case.name.clone(),
        passed: reasons.is_empty(),
        attempts: 1,
        duration_ms: 0,
        reason: reasons.join("; "),
    }
}

pub fn load_suite(path: &PathBuf) -> Result<Suite> {
    let text = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}
