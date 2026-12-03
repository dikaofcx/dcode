use anyhow::{anyhow, Result};
use dcode_client::{transport_from_config, ApiProtocol, Transport};
use dcode_core::{cap, AgentEvent, Approval, Approver, Config, Risk, ToolCall, Usage};
use dcode_tools::{capture_process_output, shell_command, ToolRegistry};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::sync::{mpsc::UnboundedSender, watch};

const PARALLEL_TOOL_LIMIT: usize = 8;
const VERIFY_STEP_LIMIT: usize = 8;
const VERIFY_RUN_LIMIT: usize = 3;
const AUTO_REPAIR_LIMIT: usize = 1;

async fn run_concurrently<I, Fut, T>(futures: I) -> Vec<T>
where
    I: IntoIterator<Item = Fut>,
    Fut: Future<Output = T>,
{
    let mut pending = FuturesUnordered::new();
    let mut count = 0;
    for (index, future) in futures.into_iter().enumerate() {
        pending.push(async move { (index, future.await) });
        count += 1;
    }

    let mut results = std::iter::repeat_with(|| None)
        .take(count)
        .collect::<Vec<Option<T>>>();
    while let Some((index, result)) = pending.next().await {
        results[index] = Some(result);
    }
    results.into_iter().map(Option::unwrap).collect()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = *chunk.get(1).unwrap_or(&0) as u32;
        let c = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (a << 16) | (b << 8) | c;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub struct Agent {
    config: Config,
    transport: Box<dyn Transport>,
    tools: ToolRegistry,
    approver: Arc<dyn Approver>,
    events: UnboundedSender<AgentEvent>,
    history: Vec<Value>,
    usage: Usage,
    session_id: String,
    session_lock: std::sync::Mutex<Option<(String, SessionLock)>>,
    models: Vec<String>,
    recent_calls: Vec<String>,
    checkpoints: VecDeque<(String, Snapshot)>,
    rewind: Option<dcode_core::rewind::Turn>,
    read_files: HashMap<PathBuf, u64>,
    last_prompt: String,
    tools_used: usize,
    cancel: watch::Sender<bool>,
    prompts: std::collections::HashMap<String, String>,
    plan: Option<String>,
    base_system: String,
    goal: Option<String>,
    next_run_step_limit: Option<usize>,
    next_verify_runs: Option<usize>,
    parent_cancel: Option<watch::Receiver<bool>>,
}

struct ParallelToolCall {
    id: String,
    name: String,
    args: Value,
    display: String,
    label: String,
}

enum Snapshot {
    Existing(Vec<u8>),
    Missing,
    Unavailable,
}

type SessionLock = dcode_core::FileLock;

/// Result of a `/command` typed at the prompt.
pub enum SlashOutcome {
    NotSlash,
    Handled(String),
    Model(String),
    Quit,
    Config,
    Harness(String),
    Theme(String),
    Retry(String),
}

impl Agent {
    pub fn new(
        config: Config,
        transport: Box<dyn Transport>,
        approver: Arc<dyn Approver>,
        events: UnboundedSender<AgentEvent>,
    ) -> Self {
        let session_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos().to_string())
            .unwrap_or_else(|_| "0".into());
        let workspace = config.workspace.clone();
        let mut system = SYSTEM.to_string();
        if !config.instructions.is_empty() {
            system.push_str("\n\n");
            system.push_str(&config.instructions);
        }
        let skills = load_skills(&config.workspace);
        if !skills.is_empty() {
            system.push_str("\n\n## Available skills\n");
            for (name, body) in &skills {
                let summary = body
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");
                system.push_str(&format!("- {name}: {}\n", cap(summary, 160)));
            }
            system.push_str(
                "Use list_skills and read_skill to load relevant workflows before taking action.",
            );
        }
        let memory = load_memory(&config.workspace);
        if !memory.is_empty() {
            system.push_str("\n\n## Project memory\n");
            system.push_str(&memory);
        }
        let base_system = system.clone();
        let goal = load_goal(&config.workspace);
        if let Some(goal) = &goal {
            system.push_str(&goal_prompt(goal));
        }
        Self {
            config: config.clone(),
            transport,
            tools: ToolRegistry::new(workspace, config.clone()),
            approver,
            events,
            history: vec![json!({"role": "system", "content": system})],
            usage: Usage::default(),
            session_id,
            session_lock: std::sync::Mutex::new(None),
            models: Vec::new(),
            recent_calls: Vec::new(),
            checkpoints: VecDeque::new(),
            rewind: None,
            read_files: HashMap::new(),
            last_prompt: String::new(),
            tools_used: 0,
            cancel: watch::Sender::new(false),
            prompts: std::collections::HashMap::new(),
            plan: None,
            base_system,
            goal,
            next_run_step_limit: None,
            next_verify_runs: None,
            parent_cancel: None,
        }
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    /// Clone this handle into the TUI to abort a running request.
    pub fn canceller(&self) -> watch::Sender<bool> {
        self.cancel.clone()
    }

    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }

    async fn cancelled(&self, prompt: &str) -> Result<String> {
        let text = "cancelled by user".to_string();
        let _ = self.events.send(AgentEvent::Notice(text.clone()));
        let _ = self.events.send(AgentEvent::Done(text.clone()));
        if self.config.persist_sessions {
            let _ = self.save_session(prompt, &text).await;
        }
        Ok(text)
    }

    pub fn set_models(&mut self, models: Vec<String>) {
        self.models = models;
    }

    pub fn set_model(&mut self, model: &str, base_url: &str, api_key: &str, protocol: ApiProtocol) {
        self.config.model = model.to_string();
        self.config.base_url = base_url.to_string();
        self.config.api_key = api_key.to_string();
        self.config.protocol = protocol.to_string();
        self.transport.set_model(model);
        self.transport
            .set_credentials(&self.config.base_url, &self.config.api_key);
        self.transport.set_protocol(protocol);
        let _ = self
            .events
            .send(AgentEvent::ModelChanged(model.to_string()));
    }

    fn git_capture(&self, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&self.config.workspace)
            .output();
        match output {
            Ok(output) => {
                let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&output.stderr));
                text
            }
            Err(error) => format!("git error: {error}"),
        }
    }

    pub fn slash(&mut self, input: &str) -> SlashOutcome {
        use SlashOutcome::*;
        let Some(command) = input.strip_prefix('/') else {
            return NotSlash;
        };
        let mut parts = command.splitn(2, |c: char| c.is_whitespace());
        let name = parts.next().unwrap_or("").to_ascii_lowercase();
        let arg = parts.next().unwrap_or("").trim();

        match name.as_str() {
            "help" | "?" => Handled(HELP.into()),
            "clear" | "reset" => {
                self.history.truncate(1);
                Handled("history cleared".into())
            }
            "compact" => {
                for message in self.history.iter_mut().skip(2) {
                    if message.get("role").and_then(Value::as_str) != Some("tool") {
                        continue;
                    }
                    let content = message.get("content").and_then(Value::as_str).map(str::to_string);
                    let id = message.get("tool_call_id").cloned();
                    if let Some(c) = content {
                        if c.len() > 1500 {
                            *message = json!({
                                "role": "tool",
                                "tool_call_id": id.unwrap_or(Value::Null),
                                "content": cap(&c, 1500)
                            });
                        }
                    }
                }
                trim_history_to_limit(&mut self.history, self.config.max_chars);
                Handled(format!("context compacted · {} chars", history_size(&self.history)))
            }
            "model" => {
                if arg.is_empty() {
                    Handled(format!("model: {} · /model <id> to switch", self.config.model))
                } else {
                    Model(arg.to_string())
                }
            }
            "models" => {
                let list = if self.models.is_empty() {
                    self.config.model.clone()
                } else {
                    self.models.join("\n")
                };
                Handled(format!("models ({}):\n{list}", self.models.len()))
            }
            "sessions" => {
                let names = Self::list_sessions(&self.config.workspace).unwrap_or_default();
                Handled(if names.is_empty() {
                    "no sessions yet".into()
                } else {
                    format!("sessions:\n{}", names.join("\n"))
                })
            }
            "resume" => {
                if arg.is_empty() {
                    return Handled("usage: /resume <session-id.json|latest>".into());
                }
                let session_file = if arg.eq_ignore_ascii_case("latest") {
                    Self::latest_session(&self.config.workspace)
                } else {
                    Self::session_name(arg)
                };
                let Some(session_file) = session_file else {
                    return Handled(if arg.eq_ignore_ascii_case("latest") {
                        "no sessions yet".into()
                    } else {
                        "invalid session name".into()
                    });
                };
                let requested_id = session_file.trim_end_matches(".json");
                let pending_lock = match self.acquire_session_lock(requested_id) {
                    Ok(lock) => lock,
                    Err(error) => return Handled(format!("cannot resume session: {error}")),
                };
                let dir = match Self::checked_session_dir(&self.config.workspace, false) {
                    Ok(Some(dir)) => dir,
                    Ok(None) => return Handled("session directory is unavailable".into()),
                    Err(error) => {
                        return Handled(format!("cannot resume session: {error}"));
                    }
                };
                let path = dir.join(&session_file);
                match std::fs::symlink_metadata(&path) {
                    Ok(metadata) if metadata.file_type().is_file() => {}
                    Ok(_) => return Handled("session path is not a regular file".into()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Handled(format!("session not found: {arg}"));
                    }
                    Err(error) => return Handled(format!("cannot read session: {error}")),
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    return Handled(format!("session not found: {arg}"));
                };
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                    return Handled("bad session file".into());
                };
                if !Self::is_session_record(&value) {
                    return Handled("bad session file".into());
                }
                let messages = value
                    .get("messages")
                    .and_then(serde_json::Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                self.history.truncate(1);
                let details = if messages.is_empty() {
                    let final_text = value
                        .get("final")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    self.history
                        .push(json!({"role": "assistant", "content": final_text}));
                    format!("final only · {} chars", final_text.len())
                } else {
                    let mut messages = messages;
                    let recovered = repair_pending_tool_calls(&mut messages);
                    self.history.extend(messages);
                    format!(
                        "{} messages · recovered {recovered} interrupted tool call(s)",
                        self.history.len() - 1
                    )
                };
                self.usage = value
                    .get("usage")
                    .cloned()
                    .and_then(|usage| serde_json::from_value(usage).ok())
                    .unwrap_or_default();
                if let Err(error) = self.install_session_lock(requested_id, pending_lock) {
                    return Handled(format!("cannot resume session: {error}"));
                }
                self.session_id = requested_id.to_string();
                Handled(format!("resumed {session_file} · {details}"))
            }
            "tools" => Handled(format!(
                "tools ({}):\n{}",
                ToolRegistry::schemas().len(),
                ToolRegistry::schemas()
                    .iter()
                    .filter_map(|t| t
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(|n| n.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            "yes" => {
                self.config.auto_approve = match arg {
                    "on" | "true" | "1" => true,
                    "off" | "false" | "0" => false,
                    "" => !self.config.auto_approve,
                    _ => self.config.auto_approve,
                };
                Handled(format!("auto-approve: {}", self.config.auto_approve))
            }
            "deny" => {
                if arg.is_empty() {
                    return Handled(format!("denied: {:?}", self.config.denied));
                }
                if !self.config.denied.iter().any(|d| d == arg) {
                    self.config.denied.push(arg.to_string());
                }
                Handled(format!("denied: {arg}"))
            }
            "allow" => {
                self.config.denied.retain(|d| d != arg);
                Handled(format!("allowed: {arg}"))
            }
            "undo" => Handled(self.undo()),
            "rewind" | "checkpoints" => Handled(self.rewind(arg)),
            "export" => Handled(self.export(arg)),
            "stats" => Handled(format!(
                "session {} · model {} · steps/calls {} · tools {} · tokens {}/{} · checkpoints {}",
                self.session_id,
                self.config.model,
                self.usage.calls,
                self.tools_used,
                self.usage.prompt_tokens,
                self.usage.completion_tokens,
                self.checkpoints.len()
            )),
            "cancel" => {
                self.cancel();
                Handled("cancellation requested".into())
            }
            "context" => Handled(format!(
                "{} messages · {} chars · {} tokens",
                self.history.len(),
                history_size(&self.history),
                self.usage.total_tokens()
            )),
            "plan" => {
                self.config.plan_mode = true;
                if arg.is_empty() {
                    Handled("plan mode on · next prompt plans before acting".into())
                } else {
                    Retry(arg.to_string())
                }
            }
            "goal" => Handled(self.goal_command(arg)),
            "mcp" => Handled(format!(
                "MCP servers: {}\nuse mcp_tools / mcp_call tools",
                self.config
                    .mcp_servers
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            "lsp" => Handled(format!(
                "LSP servers: {}\nuse lsp_definition / lsp_references / lsp_symbols tools",
                self.config
                    .lsp_servers
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            "plugins" => Handled(format!(
                "plugins (local manifests + MCP/LSP):\nmcp: {}\nlsp: {}\nmanifests: .dcode/plugins/*.json",
                self.config.mcp_servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "),
                self.config.lsp_servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")
            )),
            "diff" => {
                let stat = self.git_capture(&["diff", "--stat"]);
                let diff = self.git_capture(&["diff"]);
                Handled(cap(&format!("{stat}\n{diff}"), 12_000))
            }
            "status" => {
                let text = self.git_capture(&["status", "--short", "--branch"]);
                Handled(if text.trim().is_empty() { "(clean)".into() } else { text })
            }
            "search" => {
                if arg.is_empty() {
                    Handled("usage: /search <terms>".into())
                } else {
                    Handled(dcode_tools::search_workspace(&self.config.workspace, arg, 10))
                }
            }
            "review" => {
                let diff = self.git_capture(&["diff"]);
                if diff.trim().is_empty() {
                    Handled("no changes to review".into())
                } else {
                    let focus = if arg.is_empty() { "Focus on correctness, regressions and missing tests.".to_string() } else { format!("Focus: {arg}") };
                    Retry(format!("Review the current git diff. {focus}\n\n{diff}"))
                }
            }
            "test" | "verify" => {
                self.next_run_step_limit = Some(VERIFY_STEP_LIMIT.min(self.config.max_steps.max(1)));
                self.next_verify_runs = Some(VERIFY_RUN_LIMIT);
                let task = if arg.is_empty() {
                    "Verify the current workspace and fix failures".to_string()
                } else {
                    format!("Verify the current workspace while focusing on: {arg}")
                };
                Retry(format!(
                    "{task}. Use check, or run_tests when check is unavailable. You may make focused fixes and re-run verification, but there are at most {VERIFY_RUN_LIMIT} total check/run_tests calls and {VERIFY_STEP_LIMIT} model steps. Do not weaken or remove tests to hide failures. If the checks still fail or the budget runs out, stop and report the remaining failures."
                ))
            }
            "todos" => {
                let path = self.config.workspace.join(".dcode").join("todos.json");
                match std::fs::read_to_string(path) {
                    Ok(text) => {
                        let value: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({"items": []}));
                        let items = value.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
                        Handled(dcode_tools::render_todos(&items))
                    }
                    Err(_) => Handled("no todos".into()),
                }
            }
            "skills" => {
                let skills = load_skills(&self.config.workspace);
                Handled(if skills.is_empty() {
                    "no skills · add .dcode/skills/<name>.md".into()
                } else {
                    format!(
                        "skills:\n{}",
                        skills.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join("\n")
                    )
                })
            }
            "skill" => {
                let skills = load_skills(&self.config.workspace);
                match skills.iter().find(|(name, _)| name == arg) {
                    Some((_, body)) => Retry(body.clone()),
                    None => Handled(format!("no skill: {arg} · /skills for list")),
                }
            }
            "memory" => {
                if let Some(text) = arg.strip_prefix("add ") {
                    if text.trim().is_empty() {
                        Handled("usage: /memory add <text>".into())
                    } else {
                        match dcode_core::append_project_memory(&self.config.workspace, text) {
                            Ok((_, true)) => Handled("memory updated".into()),
                            Ok((_, false)) => Handled("already remembered".into()),
                            Err(error) => Handled(format!("memory write failed: {error}")),
                        }
                    }
                } else {
                    let body = load_memory(&self.config.workspace);
                    Handled(if body.is_empty() { "no project memory".into() } else { body })
                }
            }
            "image" => Handled("image input: write @path.png (jpg/jpeg/gif/webp) anywhere in your prompt; max 4 MB, workspace only".into()),
            "web" => Handled(r#"web tools: web_fetch {"url":...} · http_request {"url":...} · web_search {"query":...}; browser_open is disabled until safe browser egress is available"#.into()),
            "permissions" => Handled(if self.config.permissions.is_empty() {
                "no permission rules".into()
            } else {
                format!(
                    "permissions:\n{}",
                    self.config
                        .permissions
                        .iter()
                        .map(|r| format!("{} tool={:?} path={:?} command={:?}", r.action, r.tool, r.path, r.command))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }),
            "hooks" => Handled(if self.config.hooks.is_empty() {
                "no hooks configured".into()
            } else {
                format!(
                    "hooks:\n{}",
                    self.config
                        .hooks
                        .iter()
                        .map(|h| format!("{}: {}", h.event, h.command))
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }),
            "protocol" => Handled(format!(
                "protocol: {} · model: {} · base: {}",
                self.config.protocol, self.config.model, self.config.base_url
            )),
            "rename" => Handled(self.rename_session(arg)),
            "fork" => Handled(self.fork_session(arg)),
            "rmsession" => Handled(self.rm_session(arg)),
            "saveprompt" => {
                let mut split = arg.splitn(2, char::is_whitespace);
                let name = split.next().unwrap_or("").to_string();
                let text = split.next().unwrap_or("").trim().to_string();
                if name.is_empty() || text.is_empty() {
                    Handled("usage: /saveprompt <name> <text>".into())
                } else {
                    self.prompts.insert(name.clone(), text);
                    Handled(format!("saved prompt {name}"))
                }
            }
            "prompt" => match self.prompts.get(arg) {
                Some(text) => Retry(text.clone()),
                None => Handled(format!("no saved prompt: {arg}")),
            },
            "retry" => {
                if self.last_prompt.is_empty() {
                    Handled("no prompt to retry".into())
                } else {
                    Retry(self.last_prompt.clone())
                }
            }
            "config" => Config,
            "theme" => Theme(arg.to_string()),
            "harness" => Harness(arg.to_string()),
            "quit" | "exit" => Quit,
            _ => Handled(format!("unknown command: /{name} · /help for list")),
        }
    }

    fn user_content(&self, prompt: &str) -> Value {
        let mut images = Vec::new();
        for token in prompt.split_whitespace() {
            let Some(token) = token.strip_prefix('@') else {
                continue;
            };
            if token.starts_with('@') {
                continue;
            }
            let rel = token.trim_end_matches([',', '.', ':', ';']);
            let ext = Path::new(rel)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let mime = match ext.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => continue,
            };
            let Ok(path) = self.tools.safe_path(rel) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if bytes.len() > 4_000_000 {
                continue;
            }
            images.push(json!({
                "type": "image_url",
                "image_url": {"url": format!("data:{mime};base64,{}", base64_encode(&bytes))}
            }));
        }
        if images.is_empty() {
            return json!(prompt);
        }
        let mut parts = vec![json!({"type": "text", "text": prompt})];
        parts.extend(images);
        Value::Array(parts)
    }

    pub fn run<'a>(&'a mut self, prompt: &'a str) -> impl Future<Output = Result<String>> + 'a {
        self.cancel.send_replace(false);
        async move {
            let Some(mut parent_cancel) = self.parent_cancel.clone() else {
                return self.run_inner(prompt).await;
            };
            if *parent_cancel.borrow() {
                self.cancel.send_replace(true);
                return self.run_inner(prompt).await;
            }
            let cancel = self.cancel.clone();
            let mut run = Box::pin(self.run_inner(prompt));
            tokio::select! {
                biased;
                changed = parent_cancel.changed() => {
                    if changed.is_ok() && *parent_cancel.borrow() {
                        cancel.send_replace(true);
                    }
                    run.await
                }
                result = &mut run => result,
            }
        }
    }

    async fn run_inner(&mut self, prompt: &str) -> Result<String> {
        self.recent_calls.clear();
        let mut cancel_rx = self.cancel.subscribe();
        if *cancel_rx.borrow() {
            return self.cancelled(prompt).await;
        }
        self.last_prompt = prompt.to_string();
        let content = self.user_content(prompt);
        let prepared = tokio::select! {
            _ = cancel_rx.changed() => return self.cancelled(prompt).await,
            result = self.transport.prepare_user_content(&content) => result,
        };
        let (content, preprocessing_usage) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = self.events.send(AgentEvent::Error(error.to_string()));
                return Err(error);
            }
        };
        self.history
            .push(json!({"role": "user", "content": content}));
        if let Some(usage) = preprocessing_usage {
            self.usage.add(&usage);
            let _ = self.events.send(AgentEvent::Usage(self.usage.clone()));
        }
        let hook_payload = json!({"prompt": prompt});
        tokio::select! {
            biased;
            _ = cancel_rx.changed() => return self.cancelled(prompt).await,
            _ = self.hook("user_prompt", &hook_payload) => {}
        }
        self.checkpoint_session(prompt, "").await;
        self.rewind = Some(dcode_core::rewind::Turn::new(
            &self.config.workspace,
            prompt,
        ));
        let mut schemas = ToolRegistry::schemas();
        if !self.config.mcp_servers.is_empty() {
            let (mcp_schemas, errors) = self.tools.mcp_schemas().await;
            schemas.extend(mcp_schemas);
            for error in errors {
                let _ = self.events.send(AgentEvent::Notice(format!(
                    "MCP discovery skipped: {error}"
                )));
            }
        }
        let mut last_text = String::new();
        let mut run_step_limit = self
            .next_run_step_limit
            .take()
            .unwrap_or(self.config.max_steps)
            .min(self.config.max_steps.max(1));
        let base_run_step_limit = run_step_limit;
        let mut verify_runs_remaining = self.next_verify_runs.take();
        let mut workspace_changes_pending = false;
        let mut auto_verification_attempted = false;
        let mut auto_check_attempts = 0;
        let mut auto_repair_attempts = 0;
        let mut auto_repair_step = None;
        let mut verification_status: Option<String> = None;

        if self.config.plan_mode {
            self.config.plan_mode = false;
            let system = self
                .history
                .first()
                .and_then(|m| m.get("content"))
                .and_then(Value::as_str)
                .unwrap_or(SYSTEM)
                .to_string();
            let plan_instruction = "Return a short numbered plan only.";
            let plan_content = match &content {
                Value::Array(parts) => {
                    let mut parts = parts.clone();
                    parts.push(json!({"type": "text", "text": plan_instruction}));
                    Value::Array(parts)
                }
                Value::String(text) => {
                    json!(format!("Task: {text}\n\n{plan_instruction}"))
                }
                other => json!({"task": other, "instruction": plan_instruction}),
            };
            let plan_messages = vec![
                json!({"role": "system", "content": format!("{system}\nPlan first. Never call tools while planning.")}),
                json!({"role": "user", "content": plan_content}),
            ];
            let result = tokio::select! {
                response = self.transport.chat(&plan_messages, &[], &self.events) => match response {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = self.events.send(AgentEvent::Error(e.to_string()));
                        return Err(e);
                    }
                },
                _ = cancel_rx.changed() => return self.cancelled(prompt).await,
            };
            let plan = if result.text.trim().is_empty() {
                "(model returned no plan)".to_string()
            } else {
                result.text
            };
            self.plan = Some(plan.clone());
            let _ = self
                .events
                .send(AgentEvent::Notice(format!("plan:\n{}", cap(&plan, 4000))));
            self.history
                .push(json!({"role": "assistant", "content": format!("Plan:\n{}", plan)}));
        }

        let mut step = 1;
        while step <= run_step_limit {
            if *cancel_rx.borrow() {
                return self.cancelled(prompt).await;
            }
            self.compact().await;
            let _ = self.events.send(AgentEvent::Step(step));

            let is_auto_repair_step = auto_repair_step == Some(step);
            let step_schemas: &[Value] = if step > base_run_step_limit && !is_auto_repair_step {
                &[]
            } else {
                &schemas
            };
            let mut result = tokio::select! {
                response = self.transport.chat(&self.history, step_schemas, &self.events) => {
                    match response {
                        Ok(r) => r,
                        Err(e) => {
                            let _ = self.events.send(AgentEvent::Error(e.to_string()));
                            return Err(e);
                        }
                    }
                }
                _ = cancel_rx.changed() => return self.cancelled(prompt).await,
            };
            self.usage.add(&result);
            let _ = self.events.send(AgentEvent::Usage(self.usage.clone()));
            last_text = result.text.clone();

            if step > base_run_step_limit && !result.tool_calls.is_empty() && !is_auto_repair_step {
                let mut final_text = final_with_verification(
                    &last_text,
                    verification_status.as_deref(),
                    auto_verification_attempted,
                );
                if !final_text.is_empty() {
                    final_text.push_str("\n\n");
                }
                final_text.push_str(
                    "The step budget was reached; additional tool calls were not executed.",
                );
                let _ = self.events.send(AgentEvent::Done(final_text.clone()));
                if self.config.persist_sessions {
                    self.save_session(prompt, &final_text).await?;
                }
                return Ok(final_text);
            }

            let mut automatic_check_id = None;
            if result.tool_calls.is_empty()
                && workspace_changes_pending
                && auto_check_attempts < 1 + AUTO_REPAIR_LIMIT
                && verify_runs_remaining.is_none()
            {
                auto_verification_attempted = true;
                if self.tools.has_project_checks() {
                    if step == run_step_limit {
                        run_step_limit += 1;
                    }
                    let id = format!("dcode-auto-check-{step}");
                    automatic_check_id = Some(id.clone());
                    auto_check_attempts += 1;
                    result.tool_calls.push(dcode_core::ToolCall {
                        id,
                        name: "check".into(),
                        arguments: "{}".into(),
                    });
                } else {
                    verification_status = Some("not run: no project checks detected".into());
                }
            }

            if result.tool_calls.is_empty() {
                last_text = final_with_verification(
                    &last_text,
                    verification_status.as_deref(),
                    auto_verification_attempted,
                );
                if !last_text.is_empty() {
                    self.history
                        .push(json!({"role": "assistant", "content": &last_text}));
                }
                self.hook("done", &json!({"final": &last_text})).await;
                let _ = self.events.send(AgentEvent::Done(last_text.clone()));
                if self.config.persist_sessions {
                    self.save_session(prompt, &last_text).await?;
                }
                return Ok(last_text);
            }

            let calls: Vec<Value> = result
                .tool_calls
                .iter()
                .map(|tc| {
                    json!({
                        "id": &tc.id,
                        "type": "function",
                        "function": {"name": &tc.name, "arguments": &tc.arguments}
                    })
                })
                .collect();
            let content = if result.text.is_empty() {
                Value::Null
            } else {
                json!(result.text)
            };
            self.history
                .push(json!({"role": "assistant", "content": content, "tool_calls": calls}));

            self.checkpoint_session(prompt, &last_text).await;
            if self.can_parallelize_tool_batch(&result.tool_calls) {
                if !self
                    .dispatch_parallel_tool_batch(&result.tool_calls, &mut cancel_rx)
                    .await?
                {
                    return self.cancelled(prompt).await;
                }
                self.checkpoint_session(prompt, &last_text).await;
            } else {
                for tc in &result.tool_calls {
                    if *cancel_rx.borrow() {
                        return self.cancelled(prompt).await;
                    }
                    let args: Value = serde_json::from_str(&tc.arguments).unwrap_or(json!({}));
                    let display = compact_args(&tc.arguments);
                    let tool_label = self.tools.display_name(&tc.name).await;
                    let (hook_tool, hook_args) = match self.tools.mcp_target(&tc.name).await {
                        Some((server, tool)) => (
                            "mcp_call".to_string(),
                            json!({"server": server, "tool": tool, "arguments": args}),
                        ),
                        None => (tc.name.clone(), args.clone()),
                    };
                    let _ = self.events.send(AgentEvent::ToolStart {
                        name: tool_label.clone(),
                        args: display.clone(),
                    });

                    let verification_limit_reached =
                        if matches!(tc.name.as_str(), "check" | "run_tests") {
                            match verify_runs_remaining.as_mut() {
                                Some(remaining) if *remaining == 0 => true,
                                Some(remaining) => {
                                    *remaining -= 1;
                                    false
                                }
                                None => false,
                            }
                        } else {
                            false
                        };
                    if verification_limit_reached {
                        let output = format!(
                        "verification budget exhausted after {VERIFY_RUN_LIMIT} check/run_tests calls; stop and report remaining failures"
                    );
                        let _ = self.events.send(AgentEvent::ToolEnd {
                            name: tool_label.clone(),
                            output: output.clone(),
                            ok: false,
                        });
                        self.history.push(json!({
                            "role": "tool",
                            "tool_call_id": &tc.id,
                            "content": output,
                        }));
                        self.checkpoint_session(prompt, &last_text).await;
                        continue;
                    }

                    let signature = format!("{}:{}", tc.name, tc.arguments);
                    self.recent_calls.push(signature.clone());
                    if self.recent_calls.len() > 3 {
                        self.recent_calls.remove(0);
                    }
                    if self
                        .recent_calls
                        .iter()
                        .filter(|entry| *entry == &signature)
                        .count()
                        >= 3
                    {
                        let message = format!("loop detected: {} repeated 3 times", tc.name);
                        repair_pending_tool_calls(&mut self.history);
                        let _ = self.events.send(AgentEvent::Notice(message.clone()));
                        return Err(anyhow::anyhow!(message));
                    }

                    if !self
                        .hook(
                            "before_tool",
                            &json!({"tool": &hook_tool, "args": &hook_args}),
                        )
                        .await
                    {
                        let output = "tool blocked by before_tool hook".to_string();
                        let _ = self.events.send(AgentEvent::ToolEnd {
                            name: tool_label.clone(),
                            output: output.clone(),
                            ok: false,
                        });
                        self.history.push(json!({
                            "role": "tool",
                            "tool_call_id": &tc.id,
                            "content": output,
                        }));
                        self.checkpoint_session(prompt, &last_text).await;
                        continue;
                    }
                    let (output, ok) = self.dispatch(&tc.name, &args, &display).await;
                    self.hook(
                        "after_tool",
                        &json!({"tool": &hook_tool, "output": cap(&output, 2000)}),
                    )
                    .await;
                    self.tools_used += 1;
                    let _ = self.events.send(AgentEvent::ToolEnd {
                        name: tool_label,
                        output: output.clone(),
                        ok,
                    });
                    self.history.push(json!({
                        "role": "tool",
                        "tool_call_id": &tc.id,
                        "content": cap(&output, 20000),
                    }));
                    if matches!(tc.name.as_str(), "check" | "run_tests") {
                        workspace_changes_pending = false;
                        if ok {
                            let passed = serde_json::from_str::<Value>(&output)
                                .ok()
                                .and_then(|value| value.get("passed").and_then(Value::as_bool))
                                .unwrap_or(false);
                            if passed {
                                verification_status = Some(if auto_repair_attempts > 0 {
                                    "passed after one automatic repair".into()
                                } else {
                                    "passed".into()
                                });
                            } else {
                                verification_status = Some(if auto_repair_attempts > 0 {
                                    "failed after one automatic repair".into()
                                } else {
                                    "failed".into()
                                });
                                if automatic_check_id.as_deref() == Some(tc.id.as_str())
                                    && auto_repair_attempts < AUTO_REPAIR_LIMIT
                                {
                                    auto_repair_attempts += 1;
                                    auto_repair_step = Some(step + 1);
                                    run_step_limit = run_step_limit.max(step + 2);
                                    self.history.push(json!({
                                        "role": "user",
                                        "content": "The automatic project check failed. Its full output is in the immediately preceding check result. Make one focused attempt to diagnose and fix the failure using approved tools only. Do not claim success unless a later check passes. If you cannot safely fix it, explain why and stop."
                                    }));
                                }
                            }
                        } else {
                            verification_status =
                                Some(format!("not run: {}", cap(&output.replace('\n', " "), 300)));
                        }
                    } else if ok && self.tools.may_modify_workspace(&tc.name, &args) {
                        workspace_changes_pending = true;
                        verification_status = Some("pending after workspace changes".into());
                    }
                    self.checkpoint_session(prompt, &last_text).await;
                }
            }
            if is_auto_repair_step {
                auto_repair_step = None;
            }
            step += 1;
        }

        let message = format!("agent exceeded {run_step_limit} steps");
        let _ = self.events.send(AgentEvent::Error(message.clone()));
        let _ = self.events.send(AgentEvent::Done(last_text));
        Err(anyhow::anyhow!(message))
    }

    fn child_agent(&self) -> Agent {
        self.child_agent_at(self.config.workspace.clone(), false)
    }

    fn child_agent_at(&self, workspace: PathBuf, allow_worktree_writes: bool) -> Agent {
        let mut child_config = self.config.clone();
        child_config.workspace = workspace;
        child_config.plan_mode = false;
        child_config.max_steps = child_config.max_steps.clamp(1, 6);
        child_config.persist_sessions = false;
        child_config.summarize = false;
        child_config.mcp_servers.clear();
        child_config.lsp_servers.clear();
        let mut denied = vec![
            "delegate",
            "parallel",
            "run_background",
            "process_output",
            "process_wait",
            "process_list",
            "process_kill",
            "git_commit",
            "git_stage",
            "git_unstage",
            "mcp_call",
            "lsp_rename",
            "lsp_formatting",
            "lsp_apply_code_action",
            "git_worktree",
            "remember",
            "http_request",
            "todo",
        ];
        if !allow_worktree_writes {
            denied.extend([
                "write_file",
                "append_file",
                "edit_file",
                "multi_edit",
                "delete_file",
                "create_dir",
                "copy_file",
                "move_file",
                "apply_workspace_edit",
                "apply_patch",
                "run_command",
                "run_tests",
                "check",
            ]);
        }
        child_config
            .denied
            .extend(denied.into_iter().map(str::to_string));
        let transport = transport_from_config(&child_config);
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut child = Agent::new(child_config, transport, self.approver.clone(), tx);
        child.parent_cancel = Some(self.cancel.subscribe());
        child
    }

    fn can_parallelize_tool_batch(&self, calls: &[ToolCall]) -> bool {
        calls.len() > 1
            && calls
                .iter()
                .all(|call| self.tools.is_parallel_safe(&call.name))
            && !self
                .config
                .hooks
                .iter()
                .any(|hook| matches!(hook.event.as_str(), "before_tool" | "after_tool"))
    }

    async fn dispatch_parallel_tool_batch(
        &mut self,
        calls: &[ToolCall],
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<bool> {
        let mut prepared = Vec::with_capacity(calls.len());
        for tc in calls {
            let signature = format!("{}:{}", tc.name, tc.arguments);
            self.recent_calls.push(signature.clone());
            if self.recent_calls.len() > 3 {
                self.recent_calls.remove(0);
            }
            if self
                .recent_calls
                .iter()
                .filter(|entry| *entry == &signature)
                .count()
                >= 3
            {
                let message = format!("loop detected: {} repeated 3 times", tc.name);
                repair_pending_tool_calls(&mut self.history);
                let _ = self.events.send(AgentEvent::Notice(message.clone()));
                return Err(anyhow!(message));
            }
            prepared.push(ParallelToolCall {
                id: tc.id.clone(),
                name: tc.name.clone(),
                args: serde_json::from_str(&tc.arguments).unwrap_or(json!({})),
                display: compact_args(&tc.arguments),
                label: self.tools.display_name(&tc.name).await,
            });
        }

        let _ = self.events.send(AgentEvent::Notice(format!(
            "running {} independent read-only tools concurrently",
            prepared.len()
        )));
        for chunk in prepared.chunks(PARALLEL_TOOL_LIMIT) {
            if *cancel_rx.borrow() {
                repair_pending_tool_calls(&mut self.history);
                return Ok(false);
            }
            for call in chunk {
                let _ = self.events.send(AgentEvent::ToolStart {
                    name: call.label.clone(),
                    args: call.display.clone(),
                });
            }

            let tools = &self.tools;
            let config = &self.config;
            let futures = chunk.iter().map(|call| async move {
                if config.is_denied(&call.name) {
                    return (format!("tool denied by policy: {}", call.label), false);
                }
                if config.permission(&call.name, &call.args) == Some(false) {
                    return (
                        format!("tool denied by permission rule: {}", call.label),
                        false,
                    );
                }
                match tools.execute(&call.name, &call.args).await {
                    Ok(output) => (output, true),
                    Err(error) => (format!("error: {error}"), false),
                }
            });
            let results = tokio::select! {
                results = run_concurrently(futures) => results,
                _ = cancel_rx.changed() => {
                    repair_pending_tool_calls(&mut self.history);
                    return Ok(false);
                },
            };

            for (call, (output, ok)) in chunk.iter().zip(results) {
                if ok {
                    match call.name.as_str() {
                        "read_file" => {
                            if let Some(path) = call.args.get("path").and_then(Value::as_str) {
                                self.remember_read(path);
                            }
                        }
                        "read_many" => {
                            if let Some(paths) = call.args.get("paths").and_then(Value::as_array) {
                                for path in paths.iter().filter_map(Value::as_str) {
                                    self.remember_read(path);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                self.tools_used += 1;
                let _ = self.events.send(AgentEvent::ToolEnd {
                    name: call.label.clone(),
                    output: output.clone(),
                    ok,
                });
                self.history.push(json!({
                    "role": "tool",
                    "tool_call_id": &call.id,
                    "content": cap(&output, 20000),
                }));
            }
        }
        Ok(true)
    }

    async fn dispatch(&mut self, name: &str, args: &Value, display: &str) -> (String, bool) {
        let policy_name = if name.starts_with("mcp__") {
            "mcp_call"
        } else {
            name
        };
        let mcp_target = self.tools.mcp_target(name).await;
        let display_name = mcp_target
            .as_ref()
            .map(|(server, tool)| format!("MCP {server}/{tool}"))
            .unwrap_or_else(|| name.to_string());
        if self.config.is_denied(name) || self.config.is_denied(policy_name) {
            return (format!("tool denied by policy: {display_name}"), false);
        }

        let exact_permission = self.config.permission(name, args);
        let shared_permission = if policy_name == name {
            None
        } else {
            self.config.permission(policy_name, args)
        };
        if exact_permission == Some(false) || shared_permission == Some(false) {
            return (
                format!("tool denied by permission rule: {display_name}"),
                false,
            );
        }
        let explicitly_allowed = exact_permission == Some(true) || shared_permission == Some(true);

        // Isolated child agent: read-only tools, its own transport, no recursion.
        if name == "delegate" {
            let prompt = args
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if prompt.is_empty() {
                return ("delegate refused: empty prompt".into(), false);
            }
            if args
                .get("isolate")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let (path, branch, base) = match create_worktree(&self.config.workspace).await {
                    Ok(value) => value,
                    Err(e) => return (format!("worktree failed: {e}"), false),
                };
                let mut child = self.child_agent_at(path.clone(), true);
                child.config.max_steps = child.config.max_steps.clamp(6, 20);
                let result = Box::pin(child.run(prompt)).await;
                let diff = worktree_diff(&path, &self.config.workspace).await;
                let summary = match &result {
                    Ok(text) => cap(text, 12000),
                    Err(e) => format!("delegate failed: {e}"),
                };
                return (
                    format!(
                        "worktree: {}\nbranch: {}\nbase: {}\nresult: {}\n{}\nAfter reviewing the diff, the parent may adopt these changes with git_worktree action=adopt and this branch.",
                        path.display(),
                        branch,
                        base,
                        summary,
                        diff
                    ),
                    result.is_ok(),
                );
            }
            let mut child = self.child_agent();
            return match Box::pin(child.run(prompt)).await {
                Ok(text) => (cap(&text, 12000), true),
                Err(e) => (format!("delegate failed: {e}"), false),
            };
        }

        if name == "parallel" {
            let prompts: Vec<String> = args
                .get("prompts")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if prompts.is_empty() {
                return ("parallel refused: no prompts".into(), false);
            }
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(4)
                .clamp(1, 8) as usize;
            let mut out = String::new();
            for chunk in prompts.chunks(limit) {
                let mut children: Vec<Agent> = chunk.iter().map(|_| self.child_agent()).collect();
                let futures = children
                    .iter_mut()
                    .zip(chunk.iter())
                    .map(|(child, prompt)| child.run(prompt.as_str()));
                for (index, result) in run_concurrently(futures).await.into_iter().enumerate() {
                    match result {
                        Ok(text) => {
                            if index > 0 {
                                out.push_str(" | ")
                            }
                            out.push_str(&format!(
                                "[{index}] {}",
                                cap(&text, 6000).replace('\n', " ")
                            ));
                        }
                        Err(error) => {
                            if index > 0 {
                                out.push_str(" | ")
                            }
                            out.push_str(&format!("[{index}] error: {error}"));
                        }
                    }
                }
            }
            return (cap(&out, 24_000), true);
        }

        // An edit must be based on a read performed in this session.
        if name == "edit_file" || name == "multi_edit" {
            if let Some(path) = args.get("path").and_then(Value::as_str) {
                let Ok(normalized) = self.tools.safe_path(path) else {
                    return (
                        "edit refused: path is outside workspace or traverses a symlink".into(),
                        false,
                    );
                };
                let current = std::fs::read(&normalized)
                    .ok()
                    .map(|bytes| fingerprint(&bytes));
                if self.read_files.get(&normalized).copied() != current {
                    return (
                        "edit refused: file was not read or changed since read; read it again"
                            .into(),
                        false,
                    );
                }
            }
        }

        // Snapshot files before anything can overwrite or remove them.
        for key in ["path", "src", "dst"] {
            if let Some(path) = args.get(key).and_then(Value::as_str) {
                if matches!(
                    name,
                    "write_file"
                        | "append_file"
                        | "edit_file"
                        | "multi_edit"
                        | "delete_file"
                        | "copy_file"
                        | "move_file"
                ) {
                    self.snapshot(path);
                }
            }
        }

        let command_prefix = if name == "run_command" {
            args.get("command")
                .and_then(Value::as_str)
                .map(|cmd| cmd.trim().to_string())
        } else {
            None
        };
        let remembered = command_prefix
            .as_ref()
            .map(|prefix| {
                self.config
                    .allow_commands
                    .iter()
                    .any(|allowed| prefix == allowed)
            })
            .unwrap_or(false);

        let mut cancel_rx = self.cancel.subscribe();
        if *cancel_rx.borrow() {
            return ("cancelled".into(), false);
        }
        if self.tools.risk(name) == Risk::Destructive
            && !self.config.auto_approve
            && !explicitly_allowed
            && !remembered
        {
            let description = format!("{display_name} {display}");
            let approval = tokio::select! {
                approval = self.approver.approve_command(&description, command_prefix.as_deref()) => approval,
                _ = cancel_rx.changed() => return ("cancelled".into(), false),
            };
            if *cancel_rx.borrow() {
                return ("cancelled".into(), false);
            }
            match approval {
                Approval::Deny => return ("user declined".into(), false),
                Approval::Once => {}
                Approval::Always(prefix) => {
                    if !self.config.allow_commands.contains(&prefix) {
                        self.config.allow_commands.push(prefix.clone());
                    }
                    let _ = self
                        .events
                        .send(AgentEvent::Notice(format!("always allow: {prefix}")));
                }
            }
        }

        let outcome = tokio::select! {
            result = self.tools.execute(name, args) => result,
            _ = cancel_rx.changed() => return ("cancelled".into(), false),
        };
        if outcome.is_ok() {
            match name {
                "read_file" => {
                    if let Some(path) = args.get("path").and_then(Value::as_str) {
                        self.remember_read(path);
                    }
                }
                "read_many" => {
                    if let Some(paths) = args.get("paths").and_then(Value::as_array) {
                        for path in paths.iter().filter_map(Value::as_str) {
                            self.remember_read(path);
                        }
                    }
                }
                _ => {}
            }
        }
        match outcome {
            Ok(output) => (output, true),
            Err(e) => (format!("error: {e}"), false),
        }
    }

    fn remember_read(&mut self, reference: &str) {
        if let Ok(path) = self.tools.safe_path(reference) {
            if let Ok(bytes) = std::fs::read(&path) {
                self.read_files.insert(path, fingerprint(&bytes));
            }
        }
    }
    fn snapshot(&mut self, reference: &str) {
        let path = PathBuf::from(reference);
        if path.is_absolute()
            || path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return;
        }
        let Ok(full) = self.tools.safe_path(reference) else {
            return;
        };
        let existed = std::fs::symlink_metadata(&full).is_ok();
        let prior = match std::fs::read(&full) {
            Ok(bytes) if bytes.len() <= 2_000_000 => Snapshot::Existing(bytes),
            Ok(_) => Snapshot::Unavailable,
            Err(_) if !existed => Snapshot::Missing,
            Err(_) => Snapshot::Unavailable,
        };
        if let Some(turn) = self.rewind.as_mut() {
            let bytes = match &prior {
                Snapshot::Existing(bytes) => Some(bytes.as_slice()),
                _ => None,
            };
            if let Err(error) = turn.record(reference, bytes, existed) {
                let _ = self.events.send(AgentEvent::Notice(format!(
                    "rewind checkpoint skipped for {reference}: {error}"
                )));
            }
        }
        self.checkpoints.push_back((reference.to_string(), prior));
    }

    /// Keep context bounded: shorten tool output, then summarize old turns
    /// with the model before falling back to dropping them.
    async fn compact(&mut self) {
        if history_size(&self.history) <= self.config.max_chars {
            return;
        }
        for message in self.history.iter_mut().skip(2) {
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            if role != "tool" {
                continue;
            }
            let content = message
                .get("content")
                .and_then(Value::as_str)
                .map(str::to_string);
            let id = message.get("tool_call_id").cloned();
            if let Some(c) = content {
                if c.len() > 1500 {
                    *message = json!({
                        "role": "tool",
                        "tool_call_id": id.unwrap_or(Value::Null),
                        "content": cap(&c, 1500)
                    });
                }
            }
        }
        if self.config.summarize
            && history_size(&self.history) > self.config.max_chars
            && self.history.len() > 4
        {
            let system = self.history[0].clone();
            let mut tail_start = self.history.len() - 2;
            if self.history[tail_start].get("role").and_then(Value::as_str) == Some("tool") {
                let mut group_start = tail_start;
                while group_start > 1
                    && self.history[group_start]
                        .get("role")
                        .and_then(Value::as_str)
                        == Some("tool")
                {
                    group_start -= 1;
                }
                if self.history[group_start]
                    .get("role")
                    .and_then(Value::as_str)
                    == Some("assistant")
                    && self.history[group_start]
                        .get("tool_calls")
                        .and_then(Value::as_array)
                        .is_some()
                {
                    tail_start = group_start;
                }
            }
            let tail: Vec<Value> = self.history[tail_start..].to_vec();
            let old: Vec<Value> = self.history[1..tail_start].to_vec();
            let messages = vec![
                json!({"role": "system", "content": "Compress the conversation into <=1500 chars. Preserve decisions, paths, edits and pending work. Output only the summary."}),
                json!({"role": "user", "content": serde_json::to_string(&old).unwrap_or_default()}),
            ];
            if let Ok(result) = self.transport.chat(&messages, &[], &self.events).await {
                self.usage.add(&result);
                let _ = self.events.send(AgentEvent::Usage(self.usage.clone()));
                if !result.text.trim().is_empty() {
                    self.history = vec![
                        system,
                        json!({"role": "user", "content": format!("## Conversation summary\n{}", cap(&result.text, 4000))}),
                    ];
                    self.history.extend(tail);
                    trim_last_assistant_content_to_limit(&mut self.history, self.config.max_chars);
                    trim_history_to_limit(&mut self.history, self.config.max_chars);
                    let _ = self
                        .events
                        .send(AgentEvent::Notice("context summarized".into()));
                    return;
                }
            }
        }
        trim_history_to_limit(&mut self.history, self.config.max_chars);
    }

    /// Run configured shell hooks. A non-zero `before_tool` exit blocks the tool.
    async fn hook(&self, event: &str, payload: &Value) -> bool {
        let mut allowed = true;
        for hook in self.config.hooks.iter().filter(|h| h.event == event) {
            let timeout = Duration::from_secs(hook.timeout_secs.unwrap_or(10).max(1));
            let mut child = match shell_command(&hook.command)
                .current_dir(&self.config.workspace)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
            {
                Ok(child) => child,
                Err(e) => {
                    let _ = self
                        .events
                        .send(AgentEvent::Notice(format!("hook failed: {e}")));
                    allowed = false;
                    continue;
                }
            };
            if let Some(mut stdin) = child.stdin.take() {
                let bytes = serde_json::to_vec(payload).unwrap_or_default();
                let _ = stdin.write_all(&bytes).await;
            }
            let outcome = tokio::time::timeout(timeout, child.wait_with_output()).await;
            match outcome {
                Ok(Ok(output)) => {
                    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                    text.push_str(&String::from_utf8_lossy(&output.stderr));
                    if !text.trim().is_empty() {
                        let _ = self.events.send(AgentEvent::Notice(format!(
                            "hook[{event}]: {}",
                            cap(text.trim(), 800)
                        )));
                    }
                    if event == "before_tool" && !output.status.success() {
                        allowed = false;
                    }
                }
                Ok(Err(e)) => {
                    let _ = self
                        .events
                        .send(AgentEvent::Notice(format!("hook error: {e}")));
                    allowed = false;
                }
                Err(_) => {
                    let _ = self.events.send(AgentEvent::Notice(format!(
                        "hook timed out: {}",
                        hook.command
                    )));
                    allowed = false;
                }
            }
        }
        allowed
    }

    /// Restore the most recent file snapshot taken before a write/delete.
    fn undo(&mut self) -> String {
        let Some((rel, prior)) = self.checkpoints.pop_back() else {
            return "nothing to undo".into();
        };
        let path = PathBuf::from(&rel);
        if path.is_absolute()
            || path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return format!("undo refused: unsafe path {rel}");
        }
        let full = match self.tools.safe_path(&rel) {
            Ok(path) => path,
            Err(error) => return format!("undo refused for {rel}: {error}"),
        };
        let result = match prior {
            Snapshot::Existing(bytes) => std::fs::write(&full, bytes).map_err(|e| e.to_string()),
            Snapshot::Missing => std::fs::remove_file(&full).map_err(|e| e.to_string()),
            Snapshot::Unavailable => {
                self.checkpoints
                    .push_back((rel.clone(), Snapshot::Unavailable));
                return format!("cannot undo {rel}: file exceeds the 2 MB undo limit");
            }
        };
        match result {
            Ok(()) => format!("undid {rel}"),
            Err(e) => format!("undo failed for {rel}: {e}"),
        }
    }

    fn goal_command(&mut self, arg: &str) -> String {
        let arg = arg.trim();
        if arg.is_empty() {
            return match &self.goal {
                Some(goal) => format!("goal · {goal}"),
                None => {
                    "no active goal · /goal <objective> sets one · /goal clear removes it".into()
                }
            };
        }
        if arg.eq_ignore_ascii_case("clear") || arg.eq_ignore_ascii_case("off") {
            let path = match goal_path(&self.config.workspace) {
                Ok(path) => path,
                Err(error) => return format!("goal clear failed: {error}"),
            };
            if let Err(error) = std::fs::remove_file(path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return format!("goal clear failed: {error}");
                }
            }
            self.goal = None;
            self.apply_goal();
            return "goal cleared".into();
        }
        if arg.chars().count() > 4_000 {
            return "goal too long · keep it under 4000 chars".into();
        }
        let path = match goal_path(&self.config.workspace) {
            Ok(path) => path,
            Err(error) => return format!("goal save failed: {error}"),
        };
        if let Err(error) = dcode_core::atomic_write_file(&path, format!("{arg}\n").as_bytes()) {
            return format!("goal save failed: {error}");
        }
        self.goal = Some(arg.to_string());
        self.apply_goal();
        format!("goal set · {arg}")
    }

    fn apply_goal(&mut self) {
        let mut content = self.base_system.clone();
        if let Some(goal) = &self.goal {
            content.push_str(&goal_prompt(goal));
        }
        if let Some(system) = self.history.first_mut() {
            system["content"] = json!(content);
        }
    }

    fn rewind(&mut self, arg: &str) -> String {
        let arg = arg.trim();
        if arg.is_empty() || arg == "list" {
            let points = match dcode_core::rewind::list(&self.config.workspace) {
                Ok(points) => points,
                Err(error) => return format!("rewind list failed: {error}"),
            };
            if points.is_empty() {
                return "no rewind points yet · mutate files in a turn to create one".into();
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default();
            let mut out = String::from("rewind points (newest first):");
            for point in points.into_iter().take(10) {
                let age = now.saturating_sub(point.created_at);
                let age = if age < 60 {
                    format!("{age}s ago")
                } else if age < 3_600 {
                    format!("{}m ago", age / 60)
                } else {
                    format!("{}h ago", age / 3_600)
                };
                out.push_str(&format!(
                    "\n  {} · {} file(s) · {} · {}{}",
                    point.id,
                    point.files,
                    age,
                    if point.complete { "" } else { "[incomplete] " },
                    point.prompt
                ));
            }
            out.push_str("\nuse /rewind <id> or /rewind latest");
            return out;
        }
        match dcode_core::rewind::restore(&self.config.workspace, arg) {
            Ok(report) => format!(
                "rewound {} · {} restored · {} removed · undo with /rewind {}",
                report.id,
                report.restored,
                report.removed,
                report.safety.unwrap_or_else(|| "latest".into())
            ),
            Err(error) => format!("rewind failed: {error}"),
        }
    }

    fn checked_export_target(workspace: &Path, relative: &Path) -> Result<PathBuf> {
        let workspace = workspace.canonicalize()?;
        let components = relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name.to_os_string()),
                Component::CurDir => None,
                _ => None,
            })
            .collect::<Vec<_>>();
        if components.is_empty() {
            return Err(anyhow!("export refused: a file path is required"));
        }

        let mut current = workspace;
        let mut missing_parent = false;
        for (index, component) in components.iter().enumerate() {
            current.push(component);
            let is_target = index + 1 == components.len();
            match std::fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(anyhow!("export refused: symlink path component"));
                }
                Ok(metadata) if !is_target && !metadata.is_dir() => {
                    return Err(anyhow!(
                        "export refused: parent component is not a directory"
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if !is_target {
                        missing_parent = true;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        if missing_parent {
            if let Some(parent) = current.parent() {
                std::fs::create_dir_all(parent)?;
            }
        }
        Ok(current)
    }

    fn export(&self, arg: &str) -> String {
        let rel = if arg.is_empty() {
            ".dcode/export.md".to_string()
        } else {
            arg.to_string()
        };
        let path = PathBuf::from(&rel);
        if path.is_absolute()
            || path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return "export refused: unsafe path".into();
        }
        let mut out = String::from("# dcode transcript\n\n");
        for message in self.history.iter().skip(1) {
            let role = message.get("role").and_then(Value::as_str).unwrap_or("?");
            let content = message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("[tool call]");
            out.push_str(&format!("## {role}\n\n{content}\n\n"));
        }
        let target = match Self::checked_export_target(&self.config.workspace, &path) {
            Ok(target) => target,
            Err(error) => return error.to_string(),
        };
        match std::fs::write(&target, out) {
            Ok(()) => format!("exported {}", target.display()),
            Err(e) => format!("export failed: {e}"),
        }
    }

    fn checked_child_directory(parent: &Path, name: &str, create: bool) -> Result<Option<PathBuf>> {
        let path = parent.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Err(anyhow!("{} is not a real directory", path.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                std::fs::create_dir(&path)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let canonical = path.canonicalize()?;
        if !canonical.starts_with(parent) {
            return Err(anyhow!(
                "{} resolves outside its parent directory",
                path.display()
            ));
        }
        Ok(Some(canonical))
    }

    fn checked_session_dir(workspace: &Path, create: bool) -> Result<Option<PathBuf>> {
        let root = workspace.canonicalize()?;
        let Some(dcode) = Self::checked_child_directory(&root, ".dcode", create)? else {
            return Ok(None);
        };
        Self::checked_child_directory(&dcode, "sessions", create)
    }

    #[cfg(test)]
    fn session_dir(&self) -> PathBuf {
        self.config.workspace.join(".dcode").join("sessions")
    }

    fn acquire_session_lock(&self, id: &str) -> Result<Option<SessionLock>> {
        let dir = Self::checked_session_dir(&self.config.workspace, true)?
            .ok_or_else(|| anyhow!("session directory is unavailable"))?;
        if self
            .session_lock
            .lock()
            .map_err(|_| anyhow!("session lock state poisoned"))?
            .as_ref()
            .is_some_and(|(locked_id, _)| locked_id == id)
        {
            return Ok(None);
        }
        let path = dir.join(format!("{id}.lock"));
        match Self::try_acquire_session_file_lock(&path)? {
            Some(lock) => Ok(Some(lock)),
            None => Err(anyhow!("session {id} is already in use")),
        }
    }

    fn try_acquire_session_file_lock(path: &Path) -> std::io::Result<Option<SessionLock>> {
        Self::try_acquire_session_file_lock_with(
            path,
            std::fs::File::try_lock,
            cfg!(target_os = "android"),
        )
    }

    fn try_acquire_session_file_lock_with(
        path: &Path,
        try_os_lock: impl FnOnce(&std::fs::File) -> Result<(), std::fs::TryLockError>,
        portable_fallback: bool,
    ) -> std::io::Result<Option<SessionLock>> {
        dcode_core::try_acquire_file_lock_with(path, try_os_lock, portable_fallback)
    }

    fn install_session_lock(&self, id: &str, lock: Option<SessionLock>) -> Result<()> {
        let mut held = self
            .session_lock
            .lock()
            .map_err(|_| anyhow!("session lock state poisoned"))?;
        if let Some(file) = lock {
            *held = Some((id.to_string(), file));
        } else if !held.as_ref().is_some_and(|(locked_id, _)| locked_id == id) {
            return Err(anyhow!("session lock missing for {id}"));
        }
        Ok(())
    }

    fn ensure_session_lock(&self, id: &str) -> Result<()> {
        let lock = self.acquire_session_lock(id)?;
        self.install_session_lock(id, lock)
    }

    fn session_name(name: &str) -> Option<String> {
        let stem = name.trim().trim_end_matches(".json");
        if stem.is_empty()
            || !stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return None;
        }
        Some(format!("{stem}.json"))
    }

    fn is_session_record(value: &Value) -> bool {
        let Some(object) = value.as_object() else {
            return false;
        };
        let has_messages = object
            .get("messages")
            .and_then(Value::as_array)
            .is_some_and(|messages| !messages.is_empty() && messages.iter().all(Value::is_object));
        has_messages || object.get("final").is_some_and(Value::is_string)
    }

    fn latest_session(workspace: &Path) -> Option<String> {
        let dir = Self::checked_session_dir(workspace, false).ok().flatten()?;
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }
                let name = entry.file_name().into_string().ok()?;
                if Self::session_name(&name).as_deref() != Some(name.as_str()) {
                    return None;
                }
                let text = std::fs::read_to_string(entry.path()).ok()?;
                let value = serde_json::from_str::<Value>(&text).ok()?;
                if !Self::is_session_record(&value) {
                    return None;
                }
                let modified = entry.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
                Some((modified, name))
            })
            .max_by(|(left_time, left_name), (right_time, right_name)| {
                left_time
                    .cmp(right_time)
                    .then_with(|| left_name.cmp(right_name))
            })
            .map(|(_, name)| name)
    }

    fn current_or_latest_session(&self, dir: &Path) -> PathBuf {
        let own = dir.join(format!("{}.json", self.session_id));
        if own.exists() {
            return own;
        }
        Self::latest_session(&self.config.workspace)
            .map(|name| dir.join(name))
            .unwrap_or(own)
    }

    fn rename_session(&mut self, name: &str) -> String {
        let Some(target) = Self::session_name(name) else {
            return "invalid session name".into();
        };
        let dir = match Self::checked_session_dir(&self.config.workspace, false) {
            Ok(Some(dir)) => dir,
            Ok(None) => return "no session file to rename yet".into(),
            Err(error) => return format!("rename failed: {error}"),
        };
        let from = self.current_or_latest_session(&dir);
        let to = dir.join(&target);
        if !from.exists() {
            return "no session file to rename yet".into();
        }
        let Some(source_id) = from.file_stem().and_then(|name| name.to_str()) else {
            return "rename failed: invalid source session name".into();
        };
        let _source_lock = match self.acquire_session_lock(source_id) {
            Ok(lock) => lock,
            Err(error) => return format!("rename failed: {error}"),
        };
        let target_id = target.trim_end_matches(".json");
        let target_lock = match self.acquire_session_lock(target_id) {
            Ok(lock) => lock,
            Err(error) => return format!("rename failed: {error}"),
        };
        // hard_link is an atomic no-clobber create on the same session filesystem.
        // Remove the source only after the destination link has been created.
        match std::fs::hard_link(&from, &to) {
            Ok(()) => {
                let update_result = (|| -> Result<()> {
                    let text = std::fs::read_to_string(&to)?;
                    let mut record: Value = serde_json::from_str(&text)?;
                    let object = record
                        .as_object_mut()
                        .ok_or_else(|| anyhow!("saved session record must be a JSON object"))?;
                    object.insert("id".to_owned(), json!(target_id));
                    dcode_core::atomic_write_file(&to, &serde_json::to_vec_pretty(&record)?)?;
                    std::fs::remove_file(&from)?;
                    Ok(())
                })();
                if let Err(error) = update_result {
                    let _ = std::fs::remove_file(&to);
                    return format!("rename failed: {error}");
                }
                if let Err(error) = self.install_session_lock(target_id, target_lock) {
                    return format!("rename failed after moving file: {error}");
                }
                self.session_id = target_id.to_string();
                format!("renamed session to {}", self.session_id)
            }
            Err(e) => format!("rename failed: {e}"),
        }
    }

    fn fork_session(&mut self, name: &str) -> String {
        let Some(target) = Self::session_name(name) else {
            return "invalid session name".into();
        };
        let dir = match Self::checked_session_dir(&self.config.workspace, false) {
            Ok(Some(dir)) => dir,
            Ok(None) => return "no session file to fork yet".into(),
            Err(error) => return format!("fork failed: {error}"),
        };
        let from = self.current_or_latest_session(&dir);
        let to = dir.join(&target);
        let Some(source_id) = from.file_stem().and_then(|name| name.to_str()) else {
            return "fork failed: invalid source session name".into();
        };
        let _source_lock = match self.acquire_session_lock(source_id) {
            Ok(lock) => lock,
            Err(error) => return format!("fork failed: {error}"),
        };
        let target_id = target.trim_end_matches(".json");
        let target_lock = match self.acquire_session_lock(target_id) {
            Ok(lock) => lock,
            Err(error) => return format!("fork failed: {error}"),
        };
        let mut created = false;
        let fork_result = (|| -> Result<()> {
            let mut source = std::fs::File::open(&from)?;
            let mut destination = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)?;
            created = true;
            if let Err(error) = std::io::copy(&mut source, &mut destination) {
                drop(destination);
                return Err(error.into());
            }
            drop(destination);
            let text = std::fs::read_to_string(&to)?;
            let mut record: Value = serde_json::from_str(&text)?;
            let object = record
                .as_object_mut()
                .ok_or_else(|| anyhow!("saved session record must be a JSON object"))?;
            object.insert("id".to_owned(), json!(target_id));
            dcode_core::atomic_write_file(&to, &serde_json::to_vec_pretty(&record)?)?;
            Ok(())
        })();
        match fork_result {
            Ok(()) => {
                if let Err(error) = self.install_session_lock(target_id, target_lock) {
                    let _ = std::fs::remove_file(&to);
                    return format!("fork failed after writing file: {error}");
                }
                self.session_id = target_id.to_string();
                format!("forked session as {}", self.session_id)
            }
            Err(error) => {
                if created {
                    let _ = std::fs::remove_file(&to);
                }
                format!("fork failed: {error}")
            }
        }
    }

    fn rm_session(&self, name: &str) -> String {
        let Some(target) = Self::session_name(name) else {
            return "invalid session name".into();
        };
        let id = target.trim_end_matches(".json");
        let _lock = match self.acquire_session_lock(id) {
            Ok(lock) => lock,
            Err(error) => return format!("remove failed: {error}"),
        };
        let dir = match Self::checked_session_dir(&self.config.workspace, false) {
            Ok(Some(dir)) => dir,
            Ok(None) => return "remove failed: session directory is unavailable".into(),
            Err(error) => return format!("remove failed: {error}"),
        };
        match std::fs::remove_file(dir.join(target)) {
            Ok(()) => "session removed".into(),
            Err(e) => format!("remove failed: {e}"),
        }
    }

    async fn save_session(&self, prompt: &str, final_text: &str) -> Result<()> {
        let dir = Self::checked_session_dir(&self.config.workspace, true)?
            .ok_or_else(|| anyhow!("session directory is unavailable"))?;
        self.ensure_session_lock(&self.session_id)?;
        let record = json!({
            "id": self.session_id,
            "model": self.config.model,
            "prompt": prompt,
            "final": final_text,
            "messages": &self.history[1..],
            "usage": self.usage,
        });
        let path = dir.join(format!("{}.json", self.session_id));
        dcode_core::atomic_write_file(&path, serde_json::to_string_pretty(&record)?.as_bytes())?;
        Ok(())
    }

    async fn checkpoint_session(&self, prompt: &str, partial_text: &str) {
        if !self.config.persist_sessions {
            return;
        }
        if let Err(error) = self.save_session(prompt, partial_text).await {
            let _ = self.events.send(AgentEvent::Notice(format!(
                "session checkpoint failed: {error}"
            )));
        }
    }

    pub fn list_sessions(workspace: &std::path::Path) -> Result<Vec<String>> {
        let Some(dir) = Self::checked_session_dir(workspace, false)? else {
            return Ok(Vec::new());
        };
        let mut names: Vec<String> = std::fs::read_dir(dir)?
            .flatten()
            .filter_map(|e| {
                if !e.file_type().ok()?.is_file() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".json") {
                    return None;
                }
                let text = std::fs::read_to_string(e.path()).ok()?;
                let value = serde_json::from_str::<Value>(&text).ok()?;
                if !Self::is_session_record(&value) {
                    return None;
                }
                Some(name)
            })
            .collect();
        names.sort();
        Ok(names)
    }
}

fn load_skills(workspace: &Path) -> Vec<(String, String)> {
    dcode_tools::load_workspace_skills(workspace)
}

async fn create_worktree(root: &Path) -> Result<(PathBuf, String, String)> {
    let repo_root_args = vec!["rev-parse".into(), "--show-toplevel".into()];
    let repo_root = capture_process_output("git", &repo_root_args, root).await?;
    if repo_root.exit_code != 0 {
        return Err(anyhow!("not inside a git worktree"));
    }
    let repo_root =
        PathBuf::from(String::from_utf8_lossy(&repo_root.stdout).trim()).canonicalize()?;
    let base_args = vec!["rev-parse".into(), "HEAD".into()];
    let base = capture_process_output("git", &base_args, root).await?;
    if base.exit_code != 0 {
        return Err(anyhow!("cannot determine the parent base commit"));
    }
    let base = String::from_utf8_lossy(&base.stdout).trim().to_string();
    let worktrees_dir = ensure_managed_dir(&repo_root, &[".dcode", "worktrees"])?;
    let metadata_dir = ensure_managed_dir(&repo_root, &[".dcode", "delegates"])?;
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_else(|_| "0".into());
    let branch = format!("dcode/agent-{id}");
    let path = worktrees_dir.join(&id);
    let add_args = vec![
        "worktree".into(),
        "add".into(),
        path.to_string_lossy().into_owned(),
        "-b".into(),
        branch.clone(),
    ];
    let out = capture_process_output("git", &add_args, root).await?;
    if out.exit_code != 0 {
        return Err(anyhow!("{}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let metadata_path = metadata_dir.join(format!("{id}.json"));
    let metadata = serde_json::json!({
        "version": 1,
        "branch": branch,
        "worktree": format!(".dcode/worktrees/{id}"),
        "base": base,
    });
    let write_metadata = (|| -> Result<()> {
        if ensure_managed_dir(&repo_root, &[".dcode", "delegates"])? != metadata_dir {
            return Err(anyhow!(
                "delegate metadata directory changed during creation"
            ));
        }
        let temp = metadata_path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec(&metadata)?)?;
        std::fs::rename(&temp, &metadata_path)?;
        Ok(())
    })();
    if let Err(error) = write_metadata {
        let remove_args = vec![
            "worktree".into(),
            "remove".into(),
            "--force".into(),
            path.to_string_lossy().into_owned(),
        ];
        let _ = capture_process_output("git", &remove_args, root).await;
        let delete_branch_args = vec!["branch".into(), "-D".into(), branch];
        let _ = capture_process_output("git", &delete_branch_args, root).await;
        return Err(error);
    }
    Ok((path, branch, base))
}

fn ensure_managed_dir(root: &Path, parts: &[&str]) -> Result<PathBuf> {
    let mut path = root.to_path_buf();
    for part in parts {
        if part.is_empty()
            || Path::new(part).components().count() != 1
            || *part == "."
            || *part == ".."
        {
            return Err(anyhow!("invalid managed directory component"));
        }
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::create_dir(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error.into()),
        }
        let metadata = std::fs::symlink_metadata(&path)?;
        let canonical = path.canonicalize()?;
        if metadata.file_type().is_symlink()
            || !metadata.is_dir()
            || canonical != path
            || !canonical.starts_with(root)
        {
            return Err(anyhow!(
                "managed DCode directory must be a real directory inside the repository: {}",
                path.display()
            ));
        }
    }
    Ok(path)
}

async fn worktree_diff(path: &Path, root: &Path) -> String {
    let add_args = vec![
        "-C".into(),
        path.to_string_lossy().into_owned(),
        "add".into(),
        "-A".into(),
    ];
    let _ = capture_process_output("git", &add_args, root).await;
    let stat_args = vec![
        "-C".into(),
        path.to_string_lossy().into_owned(),
        "diff".into(),
        "--cached".into(),
        "--stat".into(),
    ];
    let stat = capture_process_output("git", &stat_args, root)
        .await
        .map(|output| String::from_utf8_lossy(&output.stdout).to_string())
        .unwrap_or_default();
    let diff_args = vec![
        "-C".into(),
        path.to_string_lossy().into_owned(),
        "diff".into(),
        "--cached".into(),
    ];
    let diff = capture_process_output("git", &diff_args, root)
        .await
        .map(|output| String::from_utf8_lossy(&output.stdout).to_string())
        .unwrap_or_default();
    format!("{}\n{}", stat.trim(), cap(&diff, 8000))
}

fn load_memory(workspace: &Path) -> String {
    std::fs::read_to_string(workspace.join(".dcode").join("memory.md"))
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn goal_path(workspace: &Path) -> std::io::Result<PathBuf> {
    let root = workspace.canonicalize()?;
    let dir = root.join(".dcode");
    for (path, directory) in [(&dir, true), (&dir.join("goal.md"), false)] {
        match std::fs::symlink_metadata(path) {
            Ok(meta)
                if meta.file_type().is_symlink()
                    || (directory && !meta.is_dir())
                    || (!directory && !meta.is_file()) =>
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "goal path must not contain symlinks or non-regular files",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(dir.join("goal.md"))
}

fn load_goal(workspace: &Path) -> Option<String> {
    let goal = std::fs::read_to_string(goal_path(workspace).ok()?).ok()?;
    let goal = goal.trim();
    if goal.is_empty() {
        return None;
    }
    Some(cap(goal, 4_000))
}

fn goal_prompt(goal: &str) -> String {
    format!(
        "\n\n## Active goal\n{goal}\nKeep working toward this goal until it is met or the user changes it."
    )
}

fn repair_pending_tool_calls(messages: &mut Vec<Value>) -> usize {
    let mut repaired = Vec::with_capacity(messages.len());
    let mut recovered = 0;
    let mut index = 0;
    while index < messages.len() {
        let message = messages[index].clone();
        let calls = message.get("tool_calls").and_then(Value::as_array).cloned();
        repaired.push(message);
        index += 1;
        let Some(calls) = calls else {
            continue;
        };

        let expected: Vec<String> = calls
            .iter()
            .filter_map(|call| call.get("id").and_then(Value::as_str))
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .collect();
        let mut completed = HashSet::new();
        while index < messages.len()
            && messages[index].get("role").and_then(Value::as_str) == Some("tool")
        {
            if let Some(id) = messages[index].get("tool_call_id").and_then(Value::as_str) {
                completed.insert(id.to_string());
            }
            repaired.push(messages[index].clone());
            index += 1;
        }
        for id in expected {
            if completed.insert(id.clone()) {
                repaired.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": "execution state is unknown because the session was interrupted; inspect current state before retrying, and request approval again for side effects"
                }));
                recovered += 1;
            }
        }
    }
    *messages = repaired;
    recovered
}

fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn history_size(history: &[Value]) -> usize {
    serde_json::to_string(history).map(|s| s.len()).unwrap_or(0)
}

fn trim_last_assistant_content_to_limit(history: &mut [Value], max_chars: usize) {
    if history_size(history) <= max_chars {
        return;
    }
    let Some((index, original)) = history
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, message)| {
            if message.get("role").and_then(Value::as_str) != Some("assistant") {
                return None;
            }
            message
                .get("content")
                .and_then(Value::as_str)
                .map(|content| (index, content.to_string()))
        })
    else {
        return;
    };

    let mut low = 0usize;
    let mut high = original.len();
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        history[index]["content"] = Value::String(cap(&original, middle));
        if history_size(history) <= max_chars {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    history[index]["content"] = Value::String(cap(&original, low));
    if history_size(history) > max_chars {
        history[index]["content"] = Value::String(String::new());
    }
}

fn trim_history_to_limit(history: &mut Vec<Value>, max_chars: usize) {
    while history_size(history) > max_chars {
        let Some(next_turn_start) =
            history
                .iter()
                .enumerate()
                .skip(2)
                .find_map(|(index, message)| {
                    (message.get("role").and_then(Value::as_str) == Some("user")).then_some(index)
                })
        else {
            break;
        };
        history.drain(1..next_turn_start);
    }
    if history_size(history) > max_chars {
        trim_last_assistant_content_to_limit(history, max_chars);
    }
}

fn final_with_verification(text: &str, status: Option<&str>, automatic: bool) -> String {
    let note = if automatic {
        Some(format!(
            "Automatic verification: {}.",
            status.unwrap_or("not confirmed")
        ))
    } else {
        status
            .filter(|status| *status != "passed")
            .map(|status| format!("Verification status: {status}."))
    };
    let Some(note) = note else {
        return text.to_string();
    };
    let mut output = text.trim_end().to_string();
    if !output.is_empty() {
        output.push_str("\n\n");
    }
    output.push_str(&note);
    output
}

const HELP: &str = "\
/help              this list
/model <id>        switch model (opencode ids supported)
/models            list available models
/sessions          list saved sessions
/resume <file|latest> load a session and continue it
/rename <name>     rename current session
/fork <name>       fork current session
/rmsession <name>  delete a saved session
/tools             list all tools
/config            show resolved model/endpoint
/clear             clear conversation context
/compact           shrink context now
/yes [on|off]      toggle shell/delete approvals
/deny <tool>       block a tool
/allow <tool>      unblock a tool
/undo              restore last file snapshot
/rewind [id|latest] list or restore per-turn checkpoints
/goal [text|clear]  show, set or clear the persistent goal
/export [file]     export transcript to markdown
/stats             usage and session stats
/context           context size
/plan [task]       plan before acting
/mcp               list configured MCP servers
/lsp               list configured LSP servers
/plugins           list plugin manifests and integrations
/diff              show unstaged git diff
/status            git status + branch
/search <terms>    search workspace text
/review [focus]    review current git diff
/test /verify      fix and verify, capped at 3 check/test runs
/todos             show the workspace todo list
/skills            list reusable workflows from .dcode/skills
/skill <name>      load a workflow into the next prompt
/memory [add ...]  show or append project memory
/image             attach image via @path.png in prompt
/web               web tool usage
/permissions       show permission rules
/hooks             show shell hooks
/protocol          show protocol/model/endpoint
/cancel            abort the running request
/saveprompt <n> <text>  store a reusable prompt
/prompt <name>     run a saved prompt
/retry             rerun last prompt
/harness [file]    run eval cases
/theme <name>      switch TUI palette
/quit              leave";

const SYSTEM: &str = "\
You are dcode, a careful coding agent inside the user's workspace. \
Use tools to inspect files, make minimal focused edits, and run commands. \
Read a file before editing it. Keep changes small and verifiable. \
Summarize what you changed when done.";

fn compact_args(s: &str) -> String {
    let mut s = s.replace('\n', " ");
    if s.len() > 80 {
        s.truncate(80);
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;
    use dcode_client::{HttpTransport, ScriptedTransport};
    use dcode_core::AutoApprover;

    fn session_test_agent(root: &Path) -> Agent {
        let mut config = Config::default();
        config.workspace = root.to_path_buf();
        let (events, _receiver) = mpsc::unbounded_channel();
        Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        )
    }

    #[test]
    fn switching_model_replaces_endpoint_credentials_and_protocol() {
        let mut agent = session_test_agent(Path::new("/tmp"));
        agent.config.base_url = "https://old.example/v1".into();
        agent.config.api_key = "old-provider-key".into();

        agent.set_model(
            "new-model",
            "https://new.example/v1",
            "",
            ApiProtocol::Anthropic,
        );

        assert_eq!(agent.config.model, "new-model");
        assert_eq!(agent.config.base_url, "https://new.example/v1");
        assert!(agent.config.api_key.is_empty());
        assert_eq!(agent.config.protocol, "anthropic");
    }

    #[test]
    fn goal_limit_counts_unicode_characters_not_utf8_bytes() {
        let root =
            std::env::temp_dir().join(format!("dcode_agent_goal_unicode_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut agent = session_test_agent(&root);
        let goal = "🦊".repeat(1_500);

        assert!(agent.goal_command(&goal).starts_with("goal set"));
        assert_eq!(
            std::fs::read_to_string(root.join(".dcode/goal.md")).unwrap(),
            format!("{goal}\n")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn compaction_removes_complete_turns_with_tool_results() {
        let mut agent = session_test_agent(Path::new("/tmp"));
        agent.config.summarize = false;
        agent.history = vec![
            json!({"role":"system","content":"system"}),
            json!({"role":"user","content":"old request"}),
            json!({"role":"assistant","content":null,"tool_calls":[{"id":"old-tool","type":"function","function":{"name":"read_file","arguments":"{}"}}]}),
            json!({"role":"tool","tool_call_id":"old-tool","content":"old result"}),
            json!({"role":"assistant","content":"old response"}),
            json!({"role":"user","content":"keep this user turn"}),
        ];
        agent.config.max_chars = history_size(&agent.history).saturating_sub(1);

        agent.compact().await;

        assert_eq!(
            agent.history.len(),
            2,
            "the older turn is removed atomically"
        );
        assert_eq!(agent.history[1]["content"], "keep this user turn");
        assert!(!agent.history.iter().any(|message| {
            message.get("tool_call_id").is_some() || message.get("tool_calls").is_some()
        }));
    }

    #[tokio::test]
    async fn summarizing_history_keeps_tool_call_and_results_as_one_group() {
        let mut agent = session_test_agent(Path::new("/tmp"));
        agent.config.summarize = true;
        agent.transport = Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
            text: "summary retained".into(),
            prompt_tokens: 11,
            completion_tokens: 4,
            ..Default::default()
        }]));
        agent.history = vec![
            json!({"role":"system","content":"system"}),
            json!({"role":"user","content":"run two tools"}),
            json!({"role":"assistant","content":null,"tool_calls":[
                {"id":"tool-a","type":"function","function":{"name":"read_file","arguments":"{}"}},
                {"id":"tool-b","type":"function","function":{"name":"read_file","arguments":"{}"}}
            ]}),
            json!({"role":"tool","tool_call_id":"tool-a","content":"result A"}),
            json!({"role":"tool","tool_call_id":"tool-b","content":"result B"}),
        ];
        agent.config.max_chars = history_size(&agent.history).saturating_sub(1);

        agent.compact().await;

        assert_eq!(agent.usage.prompt_tokens, 11);
        assert_eq!(agent.usage.completion_tokens, 4);
        assert_eq!(agent.usage.calls, 1);

        let call_ids = agent
            .history
            .iter()
            .filter_map(|message| message.get("tool_calls").and_then(Value::as_array))
            .flat_map(|calls| calls.iter())
            .filter_map(|call| call.get("id").and_then(Value::as_str))
            .collect::<HashSet<_>>();
        for message in agent
            .history
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        {
            let id = message["tool_call_id"].as_str().unwrap();
            assert!(call_ids.contains(id), "orphan tool result remained: {id}");
        }
    }

    #[tokio::test]
    async fn successful_summary_keeps_history_within_configured_limit() {
        let mut agent = session_test_agent(Path::new("/tmp"));
        agent.config.summarize = true;
        agent.config.max_chars = 2_000;
        agent.transport = Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
            text: "summary retained".into(),
            ..Default::default()
        }]));
        agent.history = vec![
            json!({"role":"system","content":"system"}),
            json!({"role":"user","content":"old request"}),
            json!({"role":"assistant","content":"old response"}),
            json!({"role":"user","content":"keep this request"}),
            json!({"role":"assistant","content":"x".repeat(3_000)}),
        ];

        agent.compact().await;

        assert!(
            history_size(&agent.history) <= agent.config.max_chars,
            "successful compaction left {} serialized bytes over the {} byte limit",
            history_size(&agent.history),
            agent.config.max_chars
        );
        assert!(agent.history.iter().any(|message| {
            message.get("content").and_then(Value::as_str) == Some("keep this request")
        }));
        assert!(agent.history.iter().any(|message| {
            message
                .get("content")
                .and_then(Value::as_str)
                .is_some_and(|content| content.contains("summary retained"))
        }));
    }

    #[test]
    fn context_token_total_saturates_on_overflow() {
        let mut agent = session_test_agent(Path::new("/tmp"));
        agent.usage.prompt_tokens = u64::MAX;
        agent.usage.completion_tokens = 1;

        match agent.slash("/context") {
            SlashOutcome::Handled(message) => {
                assert!(message.contains("18446744073709551615 tokens"), "{message}");
            }
            _ => panic!("/context should return a handled status message"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn export_rejects_symlinked_parent_outside_workspace() {
        use std::os::unix::fs::symlink;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_export_symlink_{stamp}"));
        let outside = std::env::temp_dir().join(format!("dcode_export_outside_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("link")).unwrap();
        let agent = session_test_agent(&root);

        let result = agent.export("link/transcript.md");

        assert!(result.contains("refused"), "{result}");
        assert!(!outside.join("transcript.md").exists());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn image_attachment_requires_exactly_one_at_prefix() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_explicit_image_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("image.png"), b"image test bytes").unwrap();
        let agent = session_test_agent(&root);

        assert_eq!(
            agent.user_content("look at image.png"),
            json!("look at image.png")
        );
        let attached = agent.user_content("look at @image.png");
        let parts = attached.as_array().unwrap();
        assert!(parts.iter().any(|part| {
            part["type"] == "image_url"
                && part["image_url"]["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("data:image/png;base64,")
        }));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn goal_and_snapshot_reject_symlink_paths() {
        use std::os::unix::fs::symlink;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_goal_symlink_{stamp}"));
        let outside = std::env::temp_dir().join(format!("dcode_goal_outside_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("goal.md"), "external goal").unwrap();
        symlink(&outside, root.join(".dcode")).unwrap();
        let mut agent = session_test_agent(&root);
        assert!(load_goal(&root).is_none());
        assert!(
            matches!(agent.slash("/goal new"), SlashOutcome::Handled(text) if text.contains("goal save failed"))
        );
        assert!(
            matches!(agent.slash("/goal clear"), SlashOutcome::Handled(text) if text.contains("goal clear failed"))
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("goal.md")).unwrap(),
            "external goal"
        );
        std::fs::remove_file(root.join(".dcode")).unwrap();
        std::fs::create_dir(root.join(".dcode")).unwrap();
        symlink(outside.join("goal.md"), root.join(".dcode/goal.md")).unwrap();
        assert!(load_goal(&root).is_none());
        assert!(
            matches!(agent.slash("/goal new"), SlashOutcome::Handled(text) if text.contains("goal save failed"))
        );
        symlink(outside.join("goal.md"), root.join("linked.txt")).unwrap();
        agent.snapshot("linked.txt");
        assert!(agent.checkpoints.is_empty());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn session_lock_uses_portable_guard_when_filesystem_returns_enosys() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_enosys_{stamp}"));
        let path = root.join("session.lock");
        let acquire = || {
            Agent::try_acquire_session_file_lock_with(
                &path,
                |_| {
                    Err(std::fs::TryLockError::Error(
                        std::io::Error::from_raw_os_error(38),
                    ))
                },
                true,
            )
        };

        let first = acquire()
            .unwrap()
            .expect("first session lock should succeed");
        assert!(
            acquire().unwrap().is_none(),
            "duplicate lock must be rejected"
        );
        drop(first);
        let second = acquire().unwrap().expect("lock should release on drop");
        drop(second);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn persisted_session_lock_rejects_concurrent_resume_and_releases_on_drop() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_lock_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let first = session_test_agent(&root);
        let id = first.session_id().to_string();
        first.checkpoint_session("prompt", "partial").await;

        let mut second = session_test_agent(&root);
        let blocked = second.slash(&format!("/resume {id}"));
        assert!(matches!(blocked, SlashOutcome::Handled(text) if text.contains("already in use")));

        drop(first);
        let mut third = session_test_agent(&root);
        match third.slash(&format!("/resume {id}")) {
            SlashOutcome::Handled(text) => assert!(text.contains("resumed "), "{text}"),
            _ => panic!("resume should return a handled result"),
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_rename_and_fork_never_overwrite_existing_targets() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_noclobber_{stamp}"));
        let dir = root.join(".dcode/sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.json");
        std::fs::write(&source, r#"{"messages":[]}"#).unwrap();
        for target in ["rename-target.json", "fork-target.json"] {
            std::fs::write(dir.join(target), "keep existing bytes").unwrap();
        }
        let mut agent = session_test_agent(&root);
        agent.session_id = "source".into();
        assert!(agent
            .rename_session("rename-target")
            .starts_with("rename failed:"));
        assert!(agent
            .fork_session("fork-target")
            .starts_with("fork failed:"));
        assert_eq!(
            std::fs::read(dir.join("rename-target.json")).unwrap(),
            b"keep existing bytes"
        );
        assert_eq!(
            std::fs::read(dir.join("fork-target.json")).unwrap(),
            b"keep existing bytes"
        );
        assert!(source.exists());
        assert_eq!(
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(
                    |entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json")
                )
                .count(),
            3
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn successful_session_rename_updates_the_record_id() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_rename_id_{stamp}"));
        let dir = root.join(".dcode/sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("before.json"),
            r#"{"id":"before","model":"m","prompt":"hello","messages":[]}"#,
        )
        .unwrap();

        let mut agent = session_test_agent(&root);
        agent.session_id = "before".into();
        assert_eq!(agent.rename_session("after"), "renamed session to after");
        let record: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("after.json")).unwrap())
                .unwrap();
        assert_eq!(record["id"], "after");
        assert_eq!(record["prompt"], "hello");
        assert!(!dir.join("before.json").exists());
        assert_eq!(agent.session_id(), "after");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn successful_session_fork_updates_the_record_id() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_fork_id_{stamp}"));
        let dir = root.join(".dcode/sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("source.json"),
            r#"{"id":"source","model":"m","prompt":"hello","messages":[]}"#,
        )
        .unwrap();

        let mut agent = session_test_agent(&root);
        agent.session_id = "source".into();
        assert_eq!(agent.fork_session("child"), "forked session as child");

        let record: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("child.json")).unwrap())
                .unwrap();
        assert_eq!(record["id"], "child");
        assert_eq!(record["prompt"], "hello");
        assert_eq!(agent.session_id(), "child");
        assert!(dir.join("source.json").exists());
        drop(agent);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn session_fallback_uses_most_recent_record_for_fork_and_rename() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("dcode_session_fallback_{stamp}"));

        for operation in ["fork", "rename"] {
            let root = base.join(operation);
            let dir = root.join(".dcode/sessions");
            std::fs::create_dir_all(&dir).unwrap();
            for (index, (id, final_text)) in [("aaa", "old"), ("zzz", "middle"), ("mmm", "newest")]
                .into_iter()
                .enumerate()
            {
                let record = json!({
                    "id": id,
                    "model": "m",
                    "prompt": final_text,
                    "final": final_text,
                    "messages": []
                });
                std::fs::write(
                    dir.join(format!("{id}.json")),
                    serde_json::to_vec(&record).unwrap(),
                )
                .unwrap();
                if index < 2 {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            assert_eq!(Agent::latest_session(&root).as_deref(), Some("mmm.json"));

            let mut agent = session_test_agent(&root);
            agent.session_id = "unsaved-current-session".into();
            let message = if operation == "fork" {
                agent.fork_session("chosen")
            } else {
                agent.rename_session("chosen")
            };
            assert_eq!(
                message,
                if operation == "fork" {
                    "forked session as chosen"
                } else {
                    "renamed session to chosen"
                }
            );

            let record: Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("chosen.json")).unwrap())
                    .unwrap();
            assert_eq!(
                record["final"], "newest",
                "{operation} selected the wrong session"
            );
            drop(agent);
            std::fs::remove_dir_all(root).unwrap();
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn session_persistence_rejects_symlinked_directories_before_lock_or_checkpoint() {
        use std::os::unix::fs::symlink;

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_symlink_{stamp}"));
        let outside = std::env::temp_dir().join(format!("dcode_session_outside_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let agent = session_test_agent(&root);

        symlink(&outside, root.join(".dcode")).unwrap();
        assert!(agent.save_session("prompt", "checkpoint").await.is_err());
        assert!(agent.acquire_session_lock(agent.session_id()).is_err());
        assert!(Agent::list_sessions(&root).is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

        std::fs::remove_file(root.join(".dcode")).unwrap();
        std::fs::create_dir(root.join(".dcode")).unwrap();
        symlink(&outside, root.join(".dcode/sessions")).unwrap();
        assert!(agent.save_session("prompt", "checkpoint").await.is_err());
        assert!(agent.acquire_session_lock(agent.session_id()).is_err());
        assert!(Agent::list_sessions(&root).is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn session_listing_ignores_directories_and_invalid_json() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_session_filter_{stamp}"));
        let dir = root.join(".dcode/sessions");
        std::fs::create_dir_all(dir.join("directory.json")).unwrap();
        std::fs::write(dir.join("broken.json"), "not json").unwrap();
        std::fs::write(
            dir.join("valid.json"),
            r#"{"messages":[{"role":"user","content":"prompt"}]}"#,
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(10));
        std::fs::write(dir.join("z-not-a-session.json"), r#"{"unrelated":true}"#).unwrap();
        std::fs::write(dir.join("z-empty-messages.json"), r#"{"messages":[]}"#).unwrap();
        std::fs::write(dir.join("ignored.txt"), "{}").unwrap();
        assert_eq!(Agent::list_sessions(&root).unwrap(), vec!["valid.json"]);
        assert_eq!(Agent::latest_session(&root), Some("valid.json".into()));
        std::fs::remove_dir_all(root).unwrap();
    }

    struct RejectingApprover;

    #[async_trait::async_trait]
    impl Approver for RejectingApprover {
        async fn approve(&self, _description: &str) -> bool {
            false
        }
    }

    struct WaitingApprover {
        requested: mpsc::UnboundedSender<()>,
    }

    #[async_trait::async_trait]
    impl Approver for WaitingApprover {
        async fn approve(&self, _description: &str) -> bool {
            false
        }

        async fn approve_command(&self, _description: &str, _key: Option<&str>) -> Approval {
            let _ = self.requested.send(());
            std::future::pending::<Approval>().await
        }
    }

    struct PendingTransport {
        started: mpsc::UnboundedSender<()>,
    }

    #[async_trait::async_trait]
    impl Transport for PendingTransport {
        async fn chat(
            &self,
            _messages: &[Value],
            _tools: &[Value],
            _events: &UnboundedSender<AgentEvent>,
        ) -> Result<dcode_core::StreamResult> {
            let _ = self.started.send(());
            std::future::pending().await
        }
    }

    struct PreparingTransport {
        seen_messages: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
    }

    #[async_trait::async_trait]
    impl Transport for PreparingTransport {
        async fn chat(
            &self,
            messages: &[Value],
            _tools: &[Value],
            _events: &UnboundedSender<AgentEvent>,
        ) -> Result<dcode_core::StreamResult> {
            self.seen_messages.lock().unwrap().push(messages.to_vec());
            Ok(dcode_core::StreamResult {
                text: "done".into(),
                prompt_tokens: 5,
                ..dcode_core::StreamResult::default()
            })
        }

        async fn prepare_user_content(
            &self,
            content: &Value,
        ) -> Result<(Value, Option<dcode_core::StreamResult>)> {
            assert!(content.to_string().contains("data:image/png;base64,"));
            Ok((
                json!("prepared image summary"),
                Some(dcode_core::StreamResult {
                    prompt_tokens: 3,
                    ..dcode_core::StreamResult::default()
                }),
            ))
        }
    }

    #[tokio::test]
    async fn image_preprocessing_precedes_primary_chat_and_counts_usage() {
        let root = std::env::temp_dir().join(format!(
            "dcode_vision_run_loop_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("screen.png"), b"png test bytes").unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        config.plan_mode = true;
        let seen_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(PreparingTransport {
                seen_messages: seen_messages.clone(),
            }),
            Arc::new(AutoApprover),
            events,
        );

        assert_eq!(agent.run("@screen.png summarize").await.unwrap(), "done");
        assert_eq!(agent.usage.prompt_tokens, 8);
        assert_eq!(agent.usage.calls, 2);
        let messages = seen_messages.lock().unwrap();
        let planning_user_content = messages[0]
            .iter()
            .find(|message| message["role"] == "user")
            .and_then(|message| message.get("content"))
            .unwrap();
        assert!(planning_user_content
            .as_str()
            .unwrap()
            .contains("prepared image summary"));
        assert!(planning_user_content
            .as_str()
            .unwrap()
            .contains("Return a short numbered plan only."));
        let user_content = messages[1]
            .iter()
            .find(|message| message["role"] == "user")
            .and_then(|message| message.get("content"))
            .unwrap();
        assert_eq!(user_content, "prepared image summary");
        std::fs::remove_dir_all(root).unwrap();
    }

    struct NativeImageTransport {
        seen_messages: Arc<std::sync::Mutex<Vec<Vec<Value>>>>,
    }
    #[async_trait::async_trait]
    impl Transport for NativeImageTransport {
        async fn chat(
            &self,
            messages: &[Value],
            _tools: &[Value],
            _events: &UnboundedSender<AgentEvent>,
        ) -> Result<dcode_core::StreamResult> {
            self.seen_messages.lock().unwrap().push(messages.to_vec());
            Ok(dcode_core::StreamResult {
                text: "done".into(),
                ..dcode_core::StreamResult::default()
            })
        }
    }
    #[tokio::test]
    async fn plan_mode_preserves_native_image_content() {
        let root = std::env::temp_dir().join(format!(
            "dcode_native_image_plan_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("screen.png"), b"native image bytes").unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        config.plan_mode = true;
        let seen_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(NativeImageTransport {
                seen_messages: seen_messages.clone(),
            }),
            Arc::new(AutoApprover),
            events,
        );

        assert_eq!(agent.run("@screen.png summarize").await.unwrap(), "done");
        let messages = seen_messages.lock().unwrap();
        let planning_content = messages[0]
            .iter()
            .find(|message| message["role"] == "user")
            .and_then(|message| message.get("content"))
            .unwrap();
        let parts = planning_content.as_array().unwrap();
        assert!(parts.iter().any(|part| part["type"] == "image_url"));
        assert!(parts.iter().any(|part| {
            part["type"] == "text" && part["text"] == "Return a short numbered plan only."
        }));
        std::fs::remove_dir_all(root).unwrap();
    }

    struct FailingPlanTransport;

    #[async_trait::async_trait]
    impl Transport for FailingPlanTransport {
        async fn chat(
            &self,
            _messages: &[Value],
            _tools: &[Value],
            _events: &UnboundedSender<AgentEvent>,
        ) -> Result<dcode_core::StreamResult> {
            Err(anyhow!("planned request failed"))
        }
    }

    #[tokio::test]
    async fn plan_mode_transport_failure_emits_an_error_event() {
        let root = std::env::temp_dir().join(format!(
            "dcode_plan_error_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        config.plan_mode = true;
        let (events, mut receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(FailingPlanTransport),
            Arc::new(AutoApprover),
            events,
        );

        let error = agent.run("plan this task").await.unwrap_err();
        assert!(error.to_string().contains("planned request failed"));
        assert!(matches!(
            receiver.try_recv(),
            Ok(AgentEvent::Error(message)) if message.contains("planned request failed")
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    struct GatedTransport {
        started: mpsc::UnboundedSender<()>,
        release: Arc<tokio::sync::Notify>,
        result: dcode_core::StreamResult,
    }

    #[async_trait::async_trait]
    impl Transport for GatedTransport {
        async fn chat(
            &self,
            _messages: &[Value],
            _tools: &[Value],
            _events: &UnboundedSender<AgentEvent>,
        ) -> Result<dcode_core::StreamResult> {
            let _ = self.started.send(());
            self.release.notified().await;
            Ok(self.result.clone())
        }
    }

    #[tokio::test]
    async fn parallel_children_run_concurrently_and_keep_input_order() {
        let barrier = Arc::new(tokio::sync::Barrier::new(3));
        let futures = (0..3).map(|index| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                index
            }
        });
        let results = tokio::time::timeout(Duration::from_secs(1), run_concurrently(futures))
            .await
            .expect("all children should be polled concurrently");
        assert_eq!(results, vec![0, 1, 2]);
    }

    #[test]
    fn isolated_delegate_inherits_approval_hooks_and_parent_denials() {
        let root = std::env::temp_dir().join(format!("dcode_child_policy_{}", std::process::id()));
        let mut config = Config::default();
        config.workspace = root.clone();
        config
            .denied
            .extend(["write_file".into(), "run_command".into()]);
        config.hooks.push(dcode_core::HookConfig {
            event: "before_tool".into(),
            command: "exit 1".into(),
            timeout_secs: Some(2),
        });
        let approver: Arc<dyn Approver> = Arc::new(AutoApprover);
        let (events, _receiver) = mpsc::unbounded_channel();
        let parent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            approver.clone(),
            events,
        );

        let child = parent.child_agent_at(root, true);
        assert!(!child.config.auto_approve);
        assert!(child.parent_cancel.is_some());
        assert!(child.config.is_denied("write_file"));
        assert!(child.config.is_denied("run_command"));
        assert!(child.config.is_denied("mcp_call"));
        assert!(!child.config.is_denied("append_file"));
        assert_eq!(child.config.hooks.len(), 1);
        assert!(Arc::ptr_eq(&child.approver, &approver));
    }

    #[test]
    fn interrupted_tool_calls_are_marked_unknown_without_replay() {
        let mut messages = vec![
            json!({"role":"assistant","tool_calls":[{"id":"done"},{"id":"pending"}]}),
            json!({"role":"tool","tool_call_id":"done","content":"completed"}),
            json!({"role":"user","content":"continue"}),
        ];
        assert_eq!(repair_pending_tool_calls(&mut messages), 1);
        assert_eq!(messages[2]["tool_call_id"], "pending");
        assert!(messages[2]["content"]
            .as_str()
            .unwrap()
            .contains("state is unknown"));
        assert_eq!(messages[3]["role"], "user");
    }

    #[tokio::test]
    async fn session_checkpoint_is_written_atomically_before_completion() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_checkpoint_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        let (events, _receiver) = mpsc::unbounded_channel();
        let agent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );

        agent.checkpoint_session("unfinished prompt", "").await;
        let session = agent
            .session_dir()
            .join(format!("{}.json", agent.session_id()));
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&session).unwrap()).unwrap();
        assert_eq!(value["prompt"], "unfinished prompt");
        assert!(!session
            .with_file_name(format!("{}.json.tmp", agent.session_id()))
            .exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn shared_batch_session_keeps_context_and_can_resume() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_shared_batch_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config.clone(),
            Box::new(ScriptedTransport::new(vec![
                dcode_core::StreamResult {
                    text: "first done".into(),
                    ..Default::default()
                },
                dcode_core::StreamResult {
                    text: "second done".into(),
                    ..Default::default()
                },
            ])),
            Arc::new(AutoApprover),
            events,
        );
        let session_id = agent.session_id().to_string();
        agent.run("first prompt").await.unwrap();
        agent.run("second prompt").await.unwrap();

        let session_path = root
            .join(".dcode/sessions")
            .join(format!("{session_id}.json"));
        let saved: Value = serde_json::from_slice(&std::fs::read(&session_path).unwrap()).unwrap();
        let users = saved["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "user")
            .collect::<Vec<_>>();
        assert_eq!(users.len(), 2);
        assert_eq!(users[0]["content"], "first prompt");
        assert_eq!(users[1]["content"], "second prompt");
        assert_eq!(saved["id"], session_id);

        drop(agent);
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut resumed = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
                text: "third done".into(),
                ..Default::default()
            }])),
            Arc::new(AutoApprover),
            events,
        );
        assert!(matches!(
            resumed.slash(&format!("/resume {session_id}")),
            SlashOutcome::Handled(_)
        ));
        assert_eq!(resumed.session_id(), session_id);
        resumed.run("third prompt").await.unwrap();

        let saved: Value = serde_json::from_slice(&std::fs::read(&session_path).unwrap()).unwrap();
        let user_count = saved["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "user")
            .count();
        assert_eq!(user_count, 3);
        assert_eq!(saved["prompt"], "third prompt");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn resume_rejects_symlinked_session_file() {
        use std::os::unix::fs::symlink;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_resume_symlink_{stamp}"));
        let outside = std::env::temp_dir().join(format!("dcode_resume_outside_{stamp}"));
        let sessions = root.join(".dcode").join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(
            outside.join("external.json"),
            serde_json::to_vec(&json!({
                "id": "external",
                "messages": [{"role":"assistant","content":"external conversation"}]
            }))
            .unwrap(),
        )
        .unwrap();
        symlink(outside.join("external.json"), sessions.join("linked.json")).unwrap();

        {
            let mut agent = session_test_agent(&root);
            let previous_id = agent.session_id().to_string();
            let text = match agent.slash("/resume linked") {
                SlashOutcome::Handled(text) => text,
                _ => panic!("resume should return a user-facing result"),
            };
            assert!(
                text.contains("regular file") || text.contains("symlink"),
                "unexpected response: {text}"
            );
            assert_eq!(agent.session_id(), previous_id);
            assert_eq!(agent.history.len(), 1);
            assert!(!agent
                .history
                .iter()
                .any(|message| message.to_string().contains("external conversation")));
        }
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[tokio::test]
    async fn repeated_tool_calls_across_prompts_do_not_trigger_loop_guard() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_loop_runs_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("same.txt"), "readable").unwrap();
        let read_file = || dcode_core::ToolCall {
            id: "same-tool-call-id".into(),
            name: "read_file".into(),
            arguments: json!({"path": "same.txt"}).to_string(),
        };
        let scripted = [
            (Some(read_file()), ""),
            (None, "first done"),
            (Some(read_file()), ""),
            (None, "second done"),
            (Some(read_file()), ""),
            (None, "third done"),
        ]
        .into_iter()
        .map(|(call, text)| dcode_core::StreamResult {
            text: text.into(),
            tool_calls: call.into_iter().collect(),
            ..Default::default()
        })
        .collect();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(scripted)),
            Arc::new(AutoApprover),
            events,
        );

        assert_eq!(agent.run("first prompt").await.unwrap(), "first done");
        assert_eq!(agent.run("second prompt").await.unwrap(), "second done");
        assert_eq!(agent.run("third prompt").await.unwrap(), "third done");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn resume_latest_restores_session_identity_and_continues_its_checkpoint() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_resume_latest_{stamp}"));
        let session_dir = root.join(".dcode").join("sessions");
        std::fs::create_dir_all(&session_dir).unwrap();
        std::fs::write(session_dir.join("older.json"), "{}").unwrap();
        std::thread::sleep(Duration::from_millis(10));
        std::fs::write(
            session_dir.join("latest.json"),
            serde_json::to_vec(&json!({
                "id": "latest",
                "prompt": "unfinished task",
                "final": "partial",
                "messages": [{"role": "user", "content": "continue this work"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5, "calls": 3}
            }))
            .unwrap(),
        )
        .unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        let previous_id = agent.session_id().to_string();

        match agent.slash("/resume latest") {
            SlashOutcome::Handled(text) => assert!(text.contains("latest.json")),
            _ => panic!("resume should complete without starting a model request"),
        }
        assert_eq!(agent.session_id(), "latest");
        assert_eq!(agent.history[1]["content"], "continue this work");
        assert_eq!(agent.usage.calls, 3);

        agent
            .checkpoint_session("follow-up prompt", "still working")
            .await;
        let saved: Value =
            serde_json::from_slice(&std::fs::read(session_dir.join("latest.json")).unwrap())
                .unwrap();
        assert_eq!(saved["id"], "latest");
        assert_eq!(saved["prompt"], "follow-up prompt");
        assert!(!session_dir.join(format!("{previous_id}.json")).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resume_final_only_replaces_old_context_and_adopts_session_id() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_resume_final_{stamp}"));
        let session_dir = root.join(".dcode").join("sessions");
        std::fs::create_dir_all(&session_dir).unwrap();
        std::fs::write(
            session_dir.join("finished.json"),
            serde_json::to_vec(&json!({"messages": [], "final": "done"})).unwrap(),
        )
        .unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        agent
            .history
            .push(json!({"role": "user", "content": "stale context"}));

        assert!(matches!(
            agent.slash("/resume finished"),
            SlashOutcome::Handled(_)
        ));
        assert_eq!(agent.session_id(), "finished");
        assert_eq!(agent.history.len(), 2);
        assert_eq!(agent.history[1]["content"], "done");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn run_records_rewind_checkpoint_for_mutated_files() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_rewind_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.txt"), "before\n").unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.auto_approve = true;
        config.persist_sessions = false;
        let script = vec![
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "edit-note".into(),
                    name: "write_file".into(),
                    arguments: json!({"path": "note.txt", "content": "after\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "note updated".into(),
                ..Default::default()
            },
        ];
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );
        agent.run("edit the note").await.unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("note.txt")).unwrap(),
            "after\n"
        );
        let points = dcode_core::rewind::list(&root).unwrap();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].files, 1);
        let report = dcode_core::rewind::restore(&root, "latest").unwrap();
        assert_eq!(report.restored, 1);
        assert_eq!(
            std::fs::read_to_string(root.join("note.txt")).unwrap(),
            "before\n"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn verify_mode_stops_after_three_test_runs() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_verify_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.auto_approve = true;
        config.persist_sessions = false;
        let mut script = Vec::new();
        for index in 0..4 {
            script.push(dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: format!("verify-{index}"),
                    name: "run_tests".into(),
                    arguments: json!({
                        "command": format!("printf '{index}\\n' >> attempts.txt")
                    })
                    .to_string(),
                }],
                ..Default::default()
            });
        }
        script.push(dcode_core::StreamResult {
            text: "verification stopped".into(),
            ..Default::default()
        });
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );
        let prompt = match agent.slash("/verify") {
            SlashOutcome::Retry(prompt) => prompt,
            _ => panic!("/verify should start a bounded agent run"),
        };
        assert_eq!(agent.run(&prompt).await.unwrap(), "verification stopped");
        let attempts = std::fs::read_to_string(root.join("attempts.txt")).unwrap();
        assert_eq!(attempts.lines().count(), VERIFY_RUN_LIMIT);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn auto_verification_script() -> Vec<dcode_core::StreamResult> {
        vec![
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "write-before-check".into(),
                    name: "write_file".into(),
                    arguments: json!({"path": "output.rs", "content": "fn main() {}\n"})
                        .to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "The file is ready.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "Finished.".into(),
                ..Default::default()
            },
        ]
    }

    fn auto_verification_workspace(name: &str, makefile: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_auto_verify_{name}_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Makefile"), makefile).unwrap();
        root
    }

    #[tokio::test]
    async fn auto_verifies_changes_once_before_final_response() {
        let root =
            auto_verification_workspace("pass", "test:\n\t@printf 'checked\\n' >> checks.log\n");
        let config = Config {
            workspace: root.clone(),
            auto_approve: true,
            max_steps: 2,
            persist_sessions: false,
            ..Config::default()
        };
        let (events, mut receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(auto_verification_script())),
            Arc::new(AutoApprover),
            events,
        );

        let result = agent.run("write and verify").await.unwrap();
        assert!(
            result.contains("Automatic verification: passed"),
            "{result}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("checks.log")).unwrap(),
            "checked\n"
        );
        let check_starts = std::iter::from_fn(|| receiver.try_recv().ok())
            .filter(|event| matches!(event, AgentEvent::ToolStart { name, .. } if name == "check"))
            .count();
        assert_eq!(check_starts, 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn failed_auto_check_gets_one_repair_and_recheck() {
        let root = auto_verification_workspace("repair", "test:\n\t@grep -q fixed output.rs\n");
        let config = Config {
            workspace: root.clone(),
            auto_approve: true,
            max_steps: 2,
            persist_sessions: false,
            ..Config::default()
        };
        let (events, mut receiver) = mpsc::unbounded_channel();
        let script = vec![
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "write-broken".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"broken\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "The file is ready.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "repair-output".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"fixed\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "The check failure is fixed.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "Finished.".into(),
                ..Default::default()
            },
        ];
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );

        let result = agent.run("write and verify").await.unwrap();
        assert!(
            result.contains("Automatic verification: passed after one automatic repair"),
            "{result}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("output.rs")).unwrap(),
            "fixed\n"
        );
        assert!(agent.history.iter().any(|message| {
            message.get("role").and_then(Value::as_str) == Some("user")
                && message
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|content| content.contains("Make one focused attempt"))
        }));
        let check_starts = std::iter::from_fn(|| receiver.try_recv().ok())
            .filter(|event| matches!(event, AgentEvent::ToolStart { name, .. } if name == "check"))
            .count();
        assert_eq!(check_starts, 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn failed_auto_check_recovery_stops_after_one_attempt() {
        let root = auto_verification_workspace("repair_limit", "test:\n\t@exit 1\n");
        let config = Config {
            workspace: root.clone(),
            auto_approve: true,
            max_steps: 2,
            persist_sessions: false,
            ..Config::default()
        };
        let (events, mut receiver) = mpsc::unbounded_channel();
        let script = vec![
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "write-broken".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"broken\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "The file is ready.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "repair-output".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"still broken\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "I tried a repair.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "Finished.".into(),
                ..Default::default()
            },
        ];
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );

        let result = agent.run("write and verify").await.unwrap();
        assert!(
            result.contains("Automatic verification: failed after one automatic repair"),
            "{result}"
        );
        let check_starts = std::iter::from_fn(|| receiver.try_recv().ok())
            .filter(|event| matches!(event, AgentEvent::ToolStart { name, .. } if name == "check"))
            .count();
        assert_eq!(check_starts, 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn automatic_check_does_not_bypass_approval() {
        let root = auto_verification_workspace(
            "denied",
            "test:\n\t@printf 'should not run' > check-ran.txt\n",
        );
        let config = Config {
            workspace: root.clone(),
            max_steps: 2,
            persist_sessions: false,
            ..Config::default()
        };
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(auto_verification_script())),
            Arc::new(RejectingApprover),
            events,
        );

        let result = agent.run("write and verify").await.unwrap();
        assert!(
            result.contains("Automatic verification: not run: user declined"),
            "{result}"
        );
        assert!(!root.join("check-ran.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn before_tool_hook_can_block_automatic_repair() {
        let root =
            auto_verification_workspace("repair_hook", "test:\n\t@touch check-failed\n\t@exit 1\n");
        let mut config = Config {
            workspace: root.clone(),
            auto_approve: true,
            max_steps: 2,
            persist_sessions: false,
            ..Config::default()
        };
        config.hooks.push(dcode_core::HookConfig {
            event: "before_tool".into(),
            command: "payload=$(cat); if [ -f check-failed ] && printf '%s' \"$payload\" | grep -q 'write_file'; then exit 1; fi".into(),
            timeout_secs: Some(2),
        });
        let (events, mut receiver) = mpsc::unbounded_channel();
        let script = vec![
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "write-broken".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"broken\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "The file is ready.".into(),
                ..Default::default()
            },
            dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "repair-output".into(),
                    name: "write_file".into(),
                    arguments: json!({"path":"output.rs","content":"fixed\n"}).to_string(),
                }],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "Finished.".into(),
                ..Default::default()
            },
        ];
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );

        let result = agent.run("write and verify").await.unwrap();
        assert!(
            result.contains("Automatic verification: failed"),
            "{result}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("output.rs")).unwrap(),
            "broken\n"
        );
        assert!(std::iter::from_fn(|| receiver.try_recv().ok()).any(|event| {
            matches!(event, AgentEvent::ToolEnd { name, output, ok: false } if name == "write_file" && output.contains("blocked by before_tool hook"))
        }));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancellation_state_is_reset_before_the_next_prompt() {
        let mut config = Config::default();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
                text: "next prompt ran".into(),
                ..Default::default()
            }])),
            Arc::new(AutoApprover),
            events,
        );
        agent.cancel();
        assert_eq!(
            agent.run("continue after cancellation").await.unwrap(),
            "next prompt ran"
        );
    }

    #[tokio::test]
    async fn cancellation_after_future_creation_is_not_lost_before_first_poll() {
        let mut config = Config::default();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
                text: "must not run".into(),
                ..Default::default()
            }])),
            Arc::new(AutoApprover),
            events,
        );
        let cancel = agent.canceller();
        let future = agent.run("cancel immediately");
        cancel.send_replace(true);
        assert_eq!(future.await.unwrap(), "cancelled by user");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellation_interrupts_user_prompt_hook() {
        let root = std::env::temp_dir().join(format!("dcode_hook_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ready = root.join("hook-ready");
        let finished = root.join("hook-finished");
        let mut config = Config {
            workspace: root.clone(),
            persist_sessions: false,
            ..Config::default()
        };
        config.hooks.push(dcode_core::HookConfig {
            event: "user_prompt".into(),
            command: format!(
                "touch '{}' ; sleep 1 ; touch '{}'",
                ready.display(),
                finished.display()
            ),
            timeout_secs: Some(5),
        });
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![dcode_core::StreamResult {
                text: "should not run".into(),
                ..Default::default()
            }])),
            Arc::new(AutoApprover),
            events,
        );
        let cancel = agent.canceller();
        let mut run = tokio::spawn(async move { agent.run("cancel while hook is active").await });
        for _ in 0..100 {
            if ready.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if !ready.exists() {
            run.abort();
            let _ = run.await;
            let _ = std::fs::remove_dir_all(&root);
            panic!("user_prompt hook did not start");
        }

        cancel.send_replace(true);
        let result = tokio::time::timeout(Duration::from_millis(200), &mut run).await;
        if result.is_err() {
            run.abort();
            let _ = run.await;
            tokio::time::sleep(Duration::from_millis(1_100)).await;
            let hook_survived = finished.exists();
            let _ = std::fs::remove_dir_all(&root);
            assert!(!hook_survived, "cancelled hook child continued running");
            panic!("run did not observe cancellation promptly while the hook was active");
        }
        match result.unwrap() {
            Ok(Ok(reply)) => assert_eq!(reply, "cancelled by user"),
            Ok(Err(error)) => panic!("agent returned an error: {error}"),
            Err(error) => panic!("agent task failed: {error}"),
        }
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        assert!(
            !finished.exists(),
            "cancelled hook child was not terminated"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn loop_guard_repairs_pending_tool_call_before_returning_error() {
        let root = std::env::temp_dir().join(format!("dcode_loop_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("fixture.txt"), "repeatable result").unwrap();
        let call = |id: &str| dcode_core::StreamResult {
            tool_calls: vec![ToolCall {
                id: id.into(),
                name: "read_file".into(),
                arguments: json!({"path":"fixture.txt"}).to_string(),
            }],
            ..Default::default()
        };
        let mut config = Config {
            workspace: root.clone(),
            auto_approve: true,
            persist_sessions: false,
            ..Config::default()
        };
        config.workspace = root.clone();
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![
                call("read-1"),
                call("read-2"),
                call("read-3"),
            ])),
            Arc::new(AutoApprover),
            events,
        );

        let error = agent.run("read the same file").await.unwrap_err();
        assert!(error.to_string().contains("loop detected"), "{error}");
        let mut history = agent.history.clone();
        assert_eq!(
            repair_pending_tool_calls(&mut history),
            0,
            "loop guard left an unmatched assistant tool call"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn parent_cancellation_propagates_to_all_child_agents() {
        let mut config = Config::default();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let parent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        let (started, mut starts) = mpsc::unbounded_channel();
        let children = (0..2)
            .map(|_| {
                let mut child = parent.child_agent();
                child.transport = Box::new(PendingTransport {
                    started: started.clone(),
                });
                child
            })
            .collect::<Vec<_>>();
        let running = tokio::spawn(async move {
            let mut children = children;
            let futures = children
                .iter_mut()
                .map(|child| child.run("wait for cancellation"));
            run_concurrently(futures).await
        });

        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(1), starts.recv())
                .await
                .expect("each child should start")
                .expect("child transport should remain connected");
        }
        parent.cancel();

        let results = tokio::time::timeout(Duration::from_secs(1), running)
            .await
            .expect("parent cancellation should stop every child")
            .expect("child task should not panic");
        assert_eq!(
            results.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            vec!["cancelled by user"; 2]
        );
    }

    #[tokio::test]
    async fn already_cancelled_parent_does_not_start_child_transport() {
        let mut config = Config::default();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let parent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        parent.cancel();
        let (started, mut starts) = mpsc::unbounded_channel();
        let mut child = parent.child_agent();
        child.config.plan_mode = true;
        child.transport = Box::new(PendingTransport { started });

        assert_eq!(
            child.run("do not start").await.unwrap(),
            "cancelled by user"
        );
        assert!(starts.try_recv().is_err());
    }

    #[tokio::test]
    async fn parent_cancellation_wins_when_child_response_and_write_are_ready() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_cancel_race_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let parent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        let (started, mut starts) = mpsc::unbounded_channel();
        let release = Arc::new(tokio::sync::Notify::new());
        let mut child = parent.child_agent_at(root.clone(), true);
        child.transport = Box::new(GatedTransport {
            started,
            release: release.clone(),
            result: dcode_core::StreamResult {
                tool_calls: vec![ToolCall {
                    id: "write-after-cancel".into(),
                    name: "write_file".into(),
                    arguments: json!({
                        "path": "must-not-exist.txt",
                        "content": "cancel should win"
                    })
                    .to_string(),
                }],
                ..Default::default()
            },
        });
        let running = tokio::spawn(async move { child.run("wait for a response").await });

        tokio::time::timeout(Duration::from_secs(1), starts.recv())
            .await
            .expect("child should reach its model request")
            .expect("child transport should remain connected");
        parent.cancel();
        release.notify_one();

        let result = tokio::time::timeout(Duration::from_secs(1), running)
            .await
            .expect("parent cancellation should finish the child")
            .expect("child task should not panic")
            .unwrap();
        assert_eq!(result, "cancelled by user");
        assert!(!root.join("must-not-exist.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancellation_interrupts_pending_approval_before_tool_execution() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_cancel_approval_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        let (requested, mut approval_started) = mpsc::unbounded_channel();
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![])),
            Arc::new(WaitingApprover { requested }),
            events,
        );
        let cancel = agent.canceller();
        let args = json!({"command": "touch should-not-exist"});
        let dispatch = agent.dispatch("run_command", &args, "touch should-not-exist");
        tokio::pin!(dispatch);
        tokio::select! {
            started = approval_started.recv() => assert_eq!(started, Some(())),
            result = &mut dispatch => panic!("dispatch finished before approval: {result:?}"),
        }

        cancel.send_replace(true);
        let result = tokio::time::timeout(Duration::from_secs(1), &mut dispatch)
            .await
            .expect("cancellation should release the pending approval");
        assert_eq!(result, ("cancelled".into(), false));
        assert!(!root.join("should-not-exist").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancelling_in_flight_tool_is_not_reported_as_success() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_cancel_tool_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.auto_approve = true;
        config.persist_sessions = false;
        config.command_timeout_secs = 120;
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![])),
            Arc::new(AutoApprover),
            events,
        );
        let cancel = agent.canceller();
        let mut dispatch = tokio::spawn(async move {
            agent
                .dispatch(
                    "run_command",
                    &json!({"command":"echo $$ > command.pid; exec sleep 60"}),
                    "sleep 60",
                )
                .await
        });
        let started = tokio::time::timeout(Duration::from_secs(2), async {
            while !root.join("command.pid").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .is_ok();
        cancel.send_replace(true);
        let outcome = tokio::time::timeout(Duration::from_secs(2), &mut dispatch).await;
        if outcome.is_err() {
            dispatch.abort();
        }
        let _ = std::fs::remove_dir_all(&root);

        assert!(started, "run_command never reached the executing shell");
        let result = outcome
            .expect("cancellation should stop the in-flight tool")
            .unwrap();
        assert_eq!(result, ("cancelled".into(), false));
    }

    #[tokio::test]
    async fn parallel_read_tool_results_keep_model_call_order() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_parallel_reads_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "alpha").unwrap();
        std::fs::write(root.join("b.txt"), "beta").unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        let script = vec![
            dcode_core::StreamResult {
                tool_calls: vec![
                    ToolCall {
                        id: "read-a".into(),
                        name: "read_file".into(),
                        arguments: json!({"path":"a.txt"}).to_string(),
                    },
                    ToolCall {
                        id: "read-b".into(),
                        name: "read_file".into(),
                        arguments: json!({"path":"b.txt"}).to_string(),
                    },
                ],
                ..Default::default()
            },
            dcode_core::StreamResult {
                text: "read complete".into(),
                ..Default::default()
            },
        ];
        let (events, mut receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(script)),
            Arc::new(AutoApprover),
            events,
        );
        assert_eq!(agent.run("read both files").await.unwrap(), "read complete");
        let outputs: Vec<&str> = agent
            .history
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
            .filter_map(|message| message.get("content").and_then(Value::as_str))
            .collect();
        assert_eq!(outputs, vec!["alpha", "beta"]);
        let mut announced = false;
        while let Ok(event) = receiver.try_recv() {
            if let AgentEvent::Notice(text) = event {
                announced |= text.contains("concurrently");
            }
        }
        assert!(announced);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cancelled_parallel_batch_completes_pending_tool_calls_in_history() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_cancel_parallel_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.persist_sessions = false;
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(ScriptedTransport::new(vec![])),
            Arc::new(AutoApprover),
            events,
        );
        let calls = vec![
            ToolCall {
                id: "read-a".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"a.txt"}"#.into(),
            },
            ToolCall {
                id: "read-b".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"b.txt"}"#.into(),
            },
        ];
        agent.history.push(json!({
            "role": "assistant",
            "content": null,
            "tool_calls": calls.iter().map(|call| json!({
                "id": call.id,
                "type": "function",
                "function": {"name": call.name, "arguments": call.arguments}
            })).collect::<Vec<_>>()
        }));
        let (_cancel, mut cancel_rx) = watch::channel(true);

        assert!(!agent
            .dispatch_parallel_tool_batch(&calls, &mut cancel_rx)
            .await
            .unwrap());

        let result_ids = agent
            .history
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
            .filter_map(|message| message.get("tool_call_id").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(result_ids, vec!["read-a", "read-b"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn base64_encodes_expected_bytes() {
        assert_eq!(base64_encode(b"h"), "aA==");
        assert_eq!(base64_encode(b"hi"), "aGk=");
        assert_eq!(base64_encode(b"hey"), "aGV5");
    }

    #[test]
    fn compact_args_flattens_and_caps() {
        assert_eq!(compact_args("a\nb"), "a b");
        let long = compact_args(&"x".repeat(120));
        assert!(long.ends_with('…'));
        assert!(long.chars().count() <= 81);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn create_worktree_rejects_symlinked_control_directories() {
        use std::os::unix::fs::symlink;
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_agent_symlink_{id}"));
        let external = std::env::temp_dir().join(format!("dcode_agent_outside_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&external).unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "a@b.c"],
            vec!["config", "user.name", "a"],
        ] {
            assert!(std::process::Command::new("git")
                .args(&args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(root.join("f"), "base").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "f"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-qm", "init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());

        let dcode = root.join(".dcode");
        std::fs::create_dir_all(&dcode).unwrap();
        let external_worktrees = external.join("worktrees");
        std::fs::create_dir(&external_worktrees).unwrap();
        symlink(&external_worktrees, dcode.join("worktrees")).unwrap();
        std::fs::create_dir(dcode.join("delegates")).unwrap();
        assert!(create_worktree(&root).await.is_err());
        assert!(std::fs::read_dir(&external_worktrees)
            .unwrap()
            .next()
            .is_none());

        std::fs::remove_file(dcode.join("worktrees")).unwrap();
        std::fs::create_dir(dcode.join("worktrees")).unwrap();
        std::fs::remove_dir(dcode.join("delegates")).unwrap();
        let external_metadata = external.join("delegates");
        std::fs::create_dir(&external_metadata).unwrap();
        symlink(&external_metadata, dcode.join("delegates")).unwrap();
        assert!(create_worktree(&root).await.is_err());
        assert!(std::fs::read_dir(&external_metadata)
            .unwrap()
            .next()
            .is_none());

        std::fs::remove_file(dcode.join("delegates")).unwrap();
        std::fs::remove_dir_all(&dcode).unwrap();
        std::fs::remove_dir_all(&external_worktrees).unwrap();
        std::fs::remove_dir_all(&external_metadata).unwrap();
        symlink(&external, &dcode).unwrap();
        assert!(create_worktree(&root).await.is_err());
        assert!(std::fs::read_dir(&external).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&external);
    }

    #[tokio::test]
    async fn isolated_worktree_gets_own_branch_and_diff() {
        let root = std::env::temp_dir().join(format!("dcode_agent_wt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "a@b.c"],
            vec!["config", "user.name", "a"],
        ] {
            assert!(std::process::Command::new("git")
                .args(&args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success());
        }
        std::fs::write(root.join("f"), "old").unwrap();
        assert!(std::process::Command::new("git")
            .args(["add", "f"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("git")
            .args(["commit", "-qm", "init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let (path, branch, base) = create_worktree(&root).await.unwrap();
        assert!(branch.starts_with("dcode/agent-"));
        assert!(matches!(base.len(), 40 | 64));
        assert!(base.bytes().all(|byte| byte.is_ascii_hexdigit()));
        std::fs::write(path.join("f"), "new").unwrap();
        let diff = worktree_diff(&path, &root).await;
        assert!(diff.contains("new"), "{diff}");
        let _ = std::process::Command::new("git")
            .args(["worktree", "remove", "--force", &path.to_string_lossy()])
            .current_dir(&root)
            .status();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skills_and_memory_load_from_workspace() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_skills_{id}"));
        let dir = root.join(".dcode").join("skills");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("review.md"), "# Review\nCheck every diff.\n").unwrap();
        std::fs::write(root.join(".dcode").join("memory.md"), "keep edits small\n").unwrap();
        let skills = load_skills(&root);
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].0, "review");
        assert!(skills[0].1.contains("Check every diff."));
        assert_eq!(load_memory(&root), "keep edits small");
        std::fs::write(root.join(".dcode").join("goal.md"), "ship the parser\n").unwrap();
        assert_eq!(load_goal(&root).as_deref(), Some("ship the parser"));
        assert!(goal_prompt("ship the parser").contains("Active goal"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn goal_slash_persists_updates_system_and_clears() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_goal_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let config = Config {
            workspace: root.clone(),
            ..Config::default()
        };
        let (events, _receiver) = mpsc::unbounded_channel();
        let mut agent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );
        assert!(matches!(
            agent.slash("/goal ship the parser"),
            SlashOutcome::Handled(text) if text.contains("goal set")
        ));
        assert_eq!(load_goal(&root).as_deref(), Some("ship the parser"));
        assert!(agent.history[0]["content"]
            .as_str()
            .unwrap()
            .contains("Active goal\nship the parser"));
        assert!(matches!(
            agent.slash("/goal"),
            SlashOutcome::Handled(text) if text.contains("ship the parser")
        ));
        assert!(matches!(
            agent.slash("/goal clear"),
            SlashOutcome::Handled(text) if text == "goal cleared"
        ));
        assert!(load_goal(&root).is_none());
        assert!(!agent.history[0]["content"]
            .as_str()
            .unwrap()
            .contains("Active goal"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timed_out_hook_process_is_killed() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_hook_timeout_{stamp}"));
        std::fs::create_dir_all(&root).unwrap();
        let mut config = Config::default();
        config.workspace = root.clone();
        config.hooks.push(dcode_core::HookConfig {
            event: "before_tool".into(),
            command: "sleep 2; touch hook-ran-after-timeout".into(),
            timeout_secs: Some(1),
        });
        let (events, _receiver) = mpsc::unbounded_channel();
        let agent = Agent::new(
            config,
            Box::new(HttpTransport::new(
                String::new(),
                String::new(),
                String::new(),
            )),
            Arc::new(AutoApprover),
            events,
        );

        assert!(!agent.hook("before_tool", &json!({})).await);
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        assert!(!root.join("hook-ran-after-timeout").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
