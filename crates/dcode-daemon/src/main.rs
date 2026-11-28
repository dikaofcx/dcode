//! Headless JSONL session server.
//!
//! One request per line on stdin, one response per line on stdout. This is the
//! integration surface for editors, scripts and other agents; the TUI is not
//! required.

use anyhow::Result;
use dcode_core::{opencode, settings, Config};
use dcode_sdk::{CommandOutcome, SessionBuilder};
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::PathBuf;

fn config_from_env() -> Config {
    let workspace = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let loaded = settings::load(&workspace).unwrap_or_default();
    let persist_sessions = loaded.save_sessions.unwrap_or(true);
    let mut config = Config {
        workspace,
        instructions: loaded.instructions.join("\n\n"),
        auto_approve: std::env::var("DCODE_AUTO_APPROVE")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
        persist_sessions,
        ..Config::default()
    };
    if let Ok(Some(oc)) = opencode::load() {
        let reference = std::env::var("DCODE_MODEL").unwrap_or_else(|_| oc.default_model.clone());
        let (model, base_url, api_key) = oc.resolve(&reference);
        config.model = model;
        config.base_url = base_url;
        config.api_key = api_key;
    }
    if let Ok(model) = std::env::var("DCODE_MODEL") {
        config.model = model;
    }
    if let Ok(base) = std::env::var("DCODE_BASE_URL") {
        config.base_url = base;
    }
    if let Ok(key) = std::env::var("DCODE_API_KEY") {
        config.api_key = key;
    }
    config
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut session = SessionBuilder::new(config_from_env()).open()?;
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                println!("{}", json!({"ok": false, "error": error.to_string()}));
                continue;
            }
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        if request.get("ping").is_some() {
            println!("{}", json!({"id": id, "ok": true, "pong": true}));
            continue;
        }
        if let Some(command) = request.get("slash").and_then(Value::as_str) {
            let outcome = session.slash(command);
            let (kind, text) = match outcome {
                CommandOutcome::Handled(text) => ("handled", text),
                CommandOutcome::Model(text) | CommandOutcome::Retry(text) => ("prompt", text),
                CommandOutcome::Config => ("config", "config requested".into()),
                CommandOutcome::Harness(path) => ("harness", path),
                CommandOutcome::Theme(theme) => ("theme", theme),
                CommandOutcome::Quit => ("quit", "bye".into()),
                CommandOutcome::NotSlash => ("error", "not a slash command".into()),
            };
            println!(
                "{}",
                json!({"id": id, "ok": true, "kind": kind, "text": text})
            );
            if kind == "quit" {
                break;
            }
            continue;
        }
        let Some(prompt) = request.get("prompt").and_then(Value::as_str) else {
            println!(
                "{}",
                json!({"id": id, "ok": false, "error": "prompt or slash required"})
            );
            continue;
        };
        match session.prompt(prompt).await {
            Ok(text) => println!(
                "{}",
                json!({"id": id, "ok": true, "session_id": session.session_id(), "text": text})
            ),
            Err(error) => println!(
                "{}",
                json!({"id": id, "ok": false, "session_id": session.session_id(), "error": error.to_string()})
            ),
        }
    }
    Ok(())
}
