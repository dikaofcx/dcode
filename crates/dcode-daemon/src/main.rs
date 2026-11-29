//! Headless JSONL session server.
//!
//! One request per line on stdin, one response per line on stdout. This is the
//! integration surface for editors, scripts and other agents; the TUI is not
//! required.

use anyhow::Result;
use async_trait::async_trait;
use dcode_core::{opencode, settings, AgentEvent, Approval, Approver, Config, Usage};
use dcode_sdk::{CommandOutcome, Session, SessionBuilder};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::sync::{mpsc, oneshot};

fn config_from_env() -> Config {
    let workspace = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let loaded = settings::load(&workspace).unwrap_or_default();
    let model_override = std::env::var("DCODE_MODEL").ok();
    let mut config = Config {
        workspace,
        ..Config::default()
    };
    apply_saved_settings(&mut config, &loaded);
    let saved_model_config = apply_saved_model(&mut config, &loaded, model_override.as_deref());
    if !saved_model_config {
        if let Ok(Some(oc)) = opencode::load() {
            let reference = model_override
                .as_deref()
                .unwrap_or(oc.default_model.as_str());
            let (model, base_url, api_key) = oc.resolve(reference);
            config.model = model;
            config.base_url = base_url;
            config.api_key = api_key;
        }
        if let Some(model) = model_override {
            config.model = model;
        }
    }
    if let Ok(value) = std::env::var("DCODE_AUTO_APPROVE") {
        config.auto_approve = value == "1" || value.eq_ignore_ascii_case("true");
    }
    if let Ok(base) = std::env::var("DCODE_BASE_URL") {
        config.base_url = base;
    }
    if let Ok(key) = std::env::var("DCODE_API_KEY") {
        config.api_key = key;
    }
    if let Ok(protocol) = std::env::var("DCODE_PROTOCOL") {
        apply_protocol_override(&mut config, Some(&protocol));
    }
    config
}

fn apply_saved_settings(config: &mut Config, loaded: &settings::Settings) {
    config.instructions = loaded.instructions.join("\n\n");
    config.auto_approve = loaded.auto_approve.unwrap_or(config.auto_approve);
    config.persist_sessions = loaded.save_sessions.unwrap_or(config.persist_sessions);
    config.max_steps = loaded.max_steps.unwrap_or(config.max_steps);
    config.max_chars = loaded.max_chars.unwrap_or(config.max_chars);
    config.command_timeout_secs = loaded
        .command_timeout_secs
        .unwrap_or(config.command_timeout_secs);
    config.allow_commands.clone_from(&loaded.allow_commands);
    config.mcp_servers.clone_from(&loaded.mcp_servers);
    config.lsp_servers.clone_from(&loaded.lsp_servers);
    config.permissions.clone_from(&loaded.permissions);
    config.hooks.clone_from(&loaded.hooks);
    config.web_allow_hosts.clone_from(&loaded.web_allow_hosts);
    config.summarize = loaded.summarize.unwrap_or(config.summarize);
    config.plan_mode = loaded.plan_mode.unwrap_or(config.plan_mode);
    config.sandbox_commands = loaded.sandbox_commands.unwrap_or(config.sandbox_commands);
}

fn apply_saved_model(
    config: &mut Config,
    loaded: &settings::Settings,
    model_override: Option<&str>,
) -> bool {
    let has_saved_model_config = loaded.model.is_some()
        || loaded.default_provider.is_some()
        || loaded.base_url.is_some()
        || loaded.api_key.is_some()
        || loaded.api_key_env.is_some()
        || loaded.protocol.is_some()
        || !loaded.providers.is_empty();
    if !has_saved_model_config {
        return false;
    }
    let reference = model_override
        .or(loaded.model.as_deref())
        .unwrap_or(&config.model);
    let resolved = loaded.resolve_model(reference);
    config.model = resolved.model;
    if let Some(base_url) = resolved.base_url {
        config.base_url = base_url;
    }
    if let Some(api_key) = resolved.api_key {
        config.api_key = api_key;
    }
    if let Some(protocol) = resolved.protocol {
        config.protocol = protocol;
    }
    true
}

fn apply_protocol_override(config: &mut Config, protocol: Option<&str>) {
    if let Some(protocol) = protocol
        .map(str::trim)
        .filter(|protocol| !protocol.is_empty())
    {
        config.protocol = protocol.to_string();
    }
}

struct ApprovalRequest {
    description: String,
    key: Option<String>,
    reply: oneshot::Sender<Approval>,
}

struct PendingApproval {
    reply: oneshot::Sender<Approval>,
    key: Option<String>,
}

enum PromptSignal {
    AgentEvent(Option<AgentEvent>),
    Approval(Option<ApprovalRequest>),
}

enum PromptAction {
    Result(Result<String>),
    Input(std::io::Result<Option<String>>),
    Signal(PromptSignal),
}

/// Deny approvals by default; only prompt requests that opt in can wait for a client decision.
struct DaemonApprover {
    interactive: AtomicBool,
    requests: mpsc::UnboundedSender<ApprovalRequest>,
}

impl DaemonApprover {
    fn new(requests: mpsc::UnboundedSender<ApprovalRequest>) -> Self {
        Self {
            interactive: AtomicBool::new(false),
            requests,
        }
    }

    fn set_interactive(&self, enabled: bool) {
        self.interactive.store(enabled, Ordering::SeqCst);
    }
}

#[async_trait]
impl Approver for DaemonApprover {
    async fn approve(&self, description: &str) -> bool {
        self.approve_command(description, None).await == Approval::Once
    }

    async fn approve_command(&self, description: &str, key: Option<&str>) -> Approval {
        if !self.interactive.load(Ordering::SeqCst) {
            return Approval::Deny;
        }
        let (reply, response) = oneshot::channel();
        if self
            .requests
            .send(ApprovalRequest {
                description: description.to_string(),
                key: key.map(str::to_string),
                reply,
            })
            .is_err()
        {
            return Approval::Deny;
        }
        response.await.unwrap_or(Approval::Deny)
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let (approval_tx, mut approval_rx) = mpsc::unbounded_channel();
    let approver = Arc::new(DaemonApprover::new(approval_tx));
    let mut session = SessionBuilder::new(config_from_env())
        .approver(approver.clone())
        .open()?;
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut output = tokio::io::stdout();

    while let Some(line) = input.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => {
                write_json(
                    &mut output,
                    json!({"ok": false, "error": error.to_string()}),
                )
                .await?;
                continue;
            }
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        if request.get("ping").is_some() {
            write_json(&mut output, json!({"id": id, "ok": true, "pong": true})).await?;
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
            write_json(
                &mut output,
                json!({"id": id, "ok": true, "kind": kind, "text": text}),
            )
            .await?;
            if kind == "quit" {
                break;
            }
            continue;
        }
        if let Some(cancel) = request.get("cancel") {
            write_json(
                &mut output,
                json!({"id": id, "ok": false, "error": format!("no active prompt to cancel: {cancel}")}),
            )
            .await?;
            continue;
        }
        let Some(prompt) = request.get("prompt").and_then(Value::as_str) else {
            write_json(
                &mut output,
                json!({"id": id, "ok": false, "error": "prompt or slash required"}),
            )
            .await?;
            continue;
        };
        let stream = request
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let interactive = request
            .get("interactive_approval")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        run_prompt(
            &mut session,
            prompt,
            id,
            stream,
            interactive,
            &mut input,
            &mut output,
            &mut approval_rx,
            &approver,
        )
        .await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_prompt<W>(
    session: &mut Session,
    prompt: &str,
    id: Value,
    stream: bool,
    interactive: bool,
    input: &mut Lines<BufReader<tokio::io::Stdin>>,
    output: &mut W,
    approval_requests: &mut mpsc::UnboundedReceiver<ApprovalRequest>,
    approver: &DaemonApprover,
) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    approver.set_interactive(interactive);
    let cancel = session.canceller();
    let session_id = session.session_id().to_string();
    if stream || interactive {
        write_json(
            output,
            json!({
                "id": id,
                "ok": true,
                "accepted": true,
                "streaming": stream,
                "interactive_approval": interactive,
                "session_id": session_id,
            }),
        )
        .await?;
    }

    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let prompt_future = session.prompt_with_events(prompt, &event_tx);
    tokio::pin!(prompt_future);
    let mut pending_approvals: HashMap<String, PendingApproval> = HashMap::new();
    let mut next_approval = 1_u64;
    let mut input_open = stream || interactive;
    let mut approval_open = interactive;

    loop {
        let action = tokio::select! {
            biased;
            result = &mut prompt_future => PromptAction::Result(result),
            line = input.next_line(), if input_open => PromptAction::Input(line),
            signal = next_prompt_signal(&mut event_rx, approval_requests, approval_open) => {
                PromptAction::Signal(signal)
            }
        };
        match action {
            PromptAction::Result(result) => {
                while let Ok(event) = event_rx.try_recv() {
                    if stream {
                        write_json(output, json!({"id": id, "session_id": session_id, "event": event_value(event)})).await?;
                    }
                }
                approver.set_interactive(false);
                deny_pending_approvals(&mut pending_approvals, approval_requests);
                match result {
                    Ok(text) => {
                        write_json(output, json!({"id": id, "ok": true, "session_id": session_id, "text": text, "done": stream})).await?;
                    }
                    Err(error) => {
                        write_json(output, json!({"id": id, "ok": false, "session_id": session_id, "error": error.to_string(), "done": stream})).await?;
                    }
                }
                return Ok(());
            }
            PromptAction::Input(line) => match line? {
                Some(line) if line.trim().is_empty() => {}
                Some(line) => {
                    handle_prompt_line(
                        &line,
                        &id,
                        &session_id,
                        &cancel,
                        &mut pending_approvals,
                        output,
                    )
                    .await?;
                }
                None => {
                    input_open = false;
                    approval_open = false;
                    cancel.send_replace(true);
                    approver.set_interactive(false);
                    deny_pending_approvals(&mut pending_approvals, approval_requests);
                }
            },
            PromptAction::Signal(signal) => match signal {
                PromptSignal::AgentEvent(Some(event)) => {
                    if stream {
                        write_json(output, json!({"id": id, "session_id": session_id, "event": event_value(event)})).await?;
                    }
                }
                PromptSignal::AgentEvent(None) | PromptSignal::Approval(None) => {}
                PromptSignal::Approval(Some(request)) => {
                    let approval_id = format!("{}:approval:{}", id, next_approval);
                    next_approval += 1;
                    let ApprovalRequest {
                        description,
                        key,
                        reply,
                    } = request;
                    let choices = if key.as_deref().is_some_and(|value| !value.trim().is_empty()) {
                        vec!["once", "always", "deny"]
                    } else {
                        vec!["once", "deny"]
                    };
                    pending_approvals.insert(
                        approval_id.clone(),
                        PendingApproval {
                            reply,
                            key: key.clone(),
                        },
                    );
                    write_json(
                        output,
                        json!({
                            "id": id,
                            "session_id": session_id,
                            "event": {
                                "type": "approval_required",
                                "approval_id": approval_id,
                                "description": description,
                                "key": key,
                                "choices": choices,
                            }
                        }),
                    )
                    .await?;
                }
            },
        }
    }
}

fn event_value(event: AgentEvent) -> Value {
    match event {
        AgentEvent::Delta(text) => json!({"type": "delta", "text": text}),
        AgentEvent::Step(step) => json!({"type": "step", "step": step}),
        AgentEvent::ToolStart { name, args } => {
            json!({"type": "tool_start", "name": name, "args": args})
        }
        AgentEvent::ToolEnd { name, output, ok } => {
            json!({"type": "tool_end", "name": name, "ok": ok, "output": output})
        }
        AgentEvent::ApprovalRequired { description, key } => {
            json!({"type": "approval_required", "description": description, "key": key})
        }
        AgentEvent::Usage(usage) => usage_value(usage),
        AgentEvent::Notice(text) => json!({"type": "notice", "text": text}),
        AgentEvent::ModelChanged(model) => json!({"type": "model_changed", "model": model}),
        AgentEvent::Theme(theme) => json!({"type": "theme", "theme": theme}),
        AgentEvent::Done(text) => json!({"type": "done", "text": text}),
        AgentEvent::Error(text) => json!({"type": "error", "text": text}),
    }
}

fn usage_value(usage: Usage) -> Value {
    json!({
        "type": "usage",
        "prompt_tokens": usage.prompt_tokens,
        "completion_tokens": usage.completion_tokens,
        "calls": usage.calls,
    })
}

fn approval_for_decision(decision: &str, server_key: Option<&str>) -> Option<Approval> {
    match decision {
        "once" => Some(Approval::Once),
        "always" => server_key
            .filter(|key| !key.trim().is_empty())
            .map(|key| Approval::Always(key.to_string())),
        "deny" => Some(Approval::Deny),
        _ => None,
    }
}

async fn next_prompt_signal(
    events: &mut mpsc::UnboundedReceiver<AgentEvent>,
    approvals: &mut mpsc::UnboundedReceiver<ApprovalRequest>,
    approval_open: bool,
) -> PromptSignal {
    tokio::select! {
        biased;
        event = events.recv() => PromptSignal::AgentEvent(event),
        request = approvals.recv(), if approval_open => PromptSignal::Approval(request),
    }
}

fn deny_pending_approvals(
    pending: &mut HashMap<String, PendingApproval>,
    requests: &mut mpsc::UnboundedReceiver<ApprovalRequest>,
) {
    for (_, pending) in pending.drain() {
        let _ = pending.reply.send(Approval::Deny);
    }
    while let Ok(request) = requests.try_recv() {
        let _ = request.reply.send(Approval::Deny);
    }
}

async fn handle_prompt_line<W>(
    line: &str,
    prompt_id: &Value,
    session_id: &str,
    cancel: &tokio::sync::watch::Sender<bool>,
    pending_approvals: &mut HashMap<String, PendingApproval>,
    output: &mut W,
) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let request = match serde_json::from_str::<Value>(line) {
        Ok(request) => request,
        Err(error) => {
            write_json(output, json!({"ok": false, "error": error.to_string()})).await?;
            return Ok(());
        }
    };
    let response_id = request.get("id").cloned().unwrap_or(Value::Null);
    if request.get("approval_id").is_some() {
        let approval_id = request
            .get("approval_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let decision = request
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("");
        let pending_key = pending_approvals
            .get(approval_id)
            .map(|pending| pending.key.clone());
        match pending_key {
            None => {
                write_json(
                    output,
                    json!({"id": response_id, "ok": false, "error": "unknown or already answered approval_id"}),
                )
                .await?;
            }
            Some(key) => match approval_for_decision(decision, key.as_deref()) {
                Some(approval) => {
                    let pending = pending_approvals
                        .remove(approval_id)
                        .expect("pending approval was just checked");
                    let _ = pending.reply.send(approval);
                    write_json(
                        output,
                        json!({"id": response_id, "ok": true, "approval_id": approval_id}),
                    )
                    .await?;
                }
                None => {
                    write_json(
                        output,
                        json!({"id": response_id, "ok": false, "error": "decision must be once, deny, or always with a non-empty server-provided command key"}),
                    )
                    .await?;
                }
            },
        }
        return Ok(());
    }
    if let Some(target) = request.get("cancel") {
        if target == prompt_id
            || target
                .as_str()
                .is_some_and(|value| value == prompt_id.as_str().unwrap_or(""))
        {
            cancel.send_replace(true);
            write_json(
                output,
                json!({
                    "id": response_id,
                    "ok": true,
                    "cancel_requested": prompt_id,
                    "session_id": session_id,
                }),
            )
            .await?;
        } else {
            write_json(
                output,
                json!({
                    "id": response_id,
                    "ok": false,
                    "error": "cancel target does not match the active prompt",
                }),
            )
            .await?;
        }
        return Ok(());
    }
    if request.get("ping").is_some() {
        write_json(output, json!({"id": response_id, "ok": true, "pong": true})).await?;
    } else {
        write_json(
            output,
            json!({
                "id": response_id,
                "ok": false,
                "error": "session busy; only approval decisions, cancel, or ping are accepted during a prompt",
            }),
        )
        .await?;
    }
    Ok(())
}

async fn write_json<W>(output: &mut W, value: Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_vec(&value)?;
    line.push(b'\n');
    output.write_all(&line).await?;
    output.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_applies_saved_provider_settings_and_protocol_environment_override() {
        let loaded: settings::Settings = serde_json::from_value(json!({
            "model": "acme/agent-small",
            "providers": {
                "acme": {
                    "base_url": "https://provider.example/v1",
                    "api_key": "test-key",
                    "protocol": "anthropic",
                    "models": ["agent-small"]
                }
            },
            "auto_approve": true,
            "max_steps": 7,
            "save_sessions": false,
            "summarize": false,
            "sandbox_commands": true,
            "allow_commands": ["cargo test"],
            "permissions": [{"action": "deny", "tool": "run_command"}]
        }))
        .unwrap();
        let mut config = Config::default();

        apply_saved_settings(&mut config, &loaded);
        assert!(apply_saved_model(&mut config, &loaded, None));
        assert_eq!(config.model, "agent-small");
        assert_eq!(config.base_url, "https://provider.example/v1");
        assert_eq!(config.api_key, "test-key");
        assert_eq!(config.protocol, "anthropic");
        assert!(config.auto_approve);
        assert_eq!(config.max_steps, 7);
        assert!(!config.persist_sessions);
        assert!(!config.summarize);
        assert!(config.sandbox_commands);
        assert_eq!(config.allow_commands, vec!["cargo test"]);
        assert_eq!(config.permissions.len(), 1);

        apply_protocol_override(&mut config, Some("openai"));
        assert_eq!(config.protocol, "openai");
    }

    #[test]
    fn empty_saved_settings_leave_open_code_fallback_available() {
        let loaded = settings::Settings::default();
        let mut config = Config::default();
        apply_saved_settings(&mut config, &loaded);
        assert!(!apply_saved_model(&mut config, &loaded, None));
        assert_eq!(config.model, "gpt-4o-mini");
        assert_eq!(config.protocol, "openai");
    }

    #[tokio::test]
    async fn daemon_approver_denies_by_default_and_can_resolve_once() {
        let (requests, mut pending) = mpsc::unbounded_channel();
        let approver = Arc::new(DaemonApprover::new(requests));
        assert_eq!(
            approver.approve_command("write file", None).await,
            Approval::Deny
        );

        approver.set_interactive(true);
        let waiting_approver = approver.clone();
        let waiting = tokio::spawn(async move {
            waiting_approver
                .approve_command("run cargo test", Some("cargo test"))
                .await
        });
        let request = pending.recv().await.unwrap();
        assert_eq!(request.description, "run cargo test");
        assert_eq!(request.key.as_deref(), Some("cargo test"));
        request.reply.send(Approval::Once).unwrap();
        assert_eq!(waiting.await.unwrap(), Approval::Once);
    }

    #[test]
    fn always_approval_requires_a_nonempty_server_key() {
        assert_eq!(
            approval_for_decision("always", Some("cargo test")),
            Some(Approval::Always("cargo test".into()))
        );
        assert_eq!(approval_for_decision("always", None), None);
        assert_eq!(approval_for_decision("always", Some("  ")), None);
        assert_eq!(approval_for_decision("once", None), Some(Approval::Once));
    }

    #[tokio::test]
    async fn queued_tool_event_precedes_approval_signal() {
        let (event_tx, mut events) = mpsc::unbounded_channel();
        let (approval_tx, mut approvals) = mpsc::unbounded_channel();
        event_tx
            .send(AgentEvent::ToolStart {
                name: "run_command".into(),
                args: "cargo test".into(),
            })
            .unwrap();
        let (reply, _response) = oneshot::channel();
        approval_tx
            .send(ApprovalRequest {
                description: "run cargo test".into(),
                key: Some("cargo test".into()),
                reply,
            })
            .unwrap();

        assert!(matches!(
            next_prompt_signal(&mut events, &mut approvals, true).await,
            PromptSignal::AgentEvent(Some(AgentEvent::ToolStart { .. }))
        ));
        assert!(matches!(
            next_prompt_signal(&mut events, &mut approvals, true).await,
            PromptSignal::Approval(Some(_))
        ));
    }

    #[tokio::test]
    async fn always_response_uses_server_key_instead_of_client_key() {
        let (reply, response) = oneshot::channel();
        let mut pending = HashMap::new();
        pending.insert(
            "p1:approval:1".into(),
            PendingApproval {
                reply,
                key: Some("cargo test".into()),
            },
        );
        let (cancel, _cancelled) = tokio::sync::watch::channel(false);
        let mut output = tokio::io::sink();
        handle_prompt_line(
            r#"{"id":"a1","approval_id":"p1:approval:1","decision":"always","key":""}"#,
            &json!("p1"),
            "session",
            &cancel,
            &mut pending,
            &mut output,
        )
        .await
        .unwrap();

        assert_eq!(
            response.await.unwrap(),
            Approval::Always("cargo test".into())
        );
    }

    #[test]
    fn every_agent_event_has_a_stable_json_type() {
        let values = [
            event_value(AgentEvent::Step(2)),
            event_value(AgentEvent::ToolStart {
                name: "read_file".into(),
                args: "{}".into(),
            }),
            event_value(AgentEvent::ToolEnd {
                name: "read_file".into(),
                output: "ok".into(),
                ok: true,
            }),
            event_value(AgentEvent::Usage(Usage::default())),
            event_value(AgentEvent::Done("finished".into())),
        ];
        let types: Vec<&str> = values
            .iter()
            .map(|value| value["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            vec!["step", "tool_start", "tool_end", "usage", "done"]
        );
    }
}
