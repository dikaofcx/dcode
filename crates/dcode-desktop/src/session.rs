use anyhow::{anyhow, Result};
use async_trait::async_trait;
use dcode_core::{AgentEvent, Approval, Approver};
use dcode_sdk::{Session, SessionBuilder};
use std::path::{Path, PathBuf};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug)]
pub enum WorkerCommand {
    Prompt(String),
    Cancel,
    SwitchWorkspace(PathBuf),
    NewChat(PathBuf),
    Shutdown,
}

pub enum UiEvent {
    WorkspaceReady {
        workspace: PathBuf,
        model: String,
        provider_name: String,
        base_url: String,
        protocol: String,
        api_key_env: String,
        missing_api_key: bool,
    },
    PromptStarted,
    PromptFinished {
        answer: String,
        streamed: bool,
    },
    PromptCancelled,
    PromptFailed(String),
    Status(String),
    Delta(String),
    ToolStart {
        name: String,
    },
    ToolEnd {
        name: String,
        ok: bool,
    },
    Notice(String),
    Error {
        message: String,
        session_available: bool,
    },
    ApprovalRequested {
        description: String,
        key: Option<String>,
        reply: oneshot::Sender<Approval>,
    },
}

struct GuiApprover {
    ui: std_mpsc::Sender<UiEvent>,
}

#[async_trait]
impl Approver for GuiApprover {
    async fn approve(&self, description: &str) -> bool {
        matches!(
            self.request(description, None).await,
            Approval::Once | Approval::Always(_)
        )
    }

    async fn approve_choice(&self, description: &str) -> Approval {
        self.request(description, None).await
    }

    async fn approve_command(&self, description: &str, key: Option<&str>) -> Approval {
        self.request(description, key.map(str::to_owned)).await
    }
}

impl GuiApprover {
    async fn request(&self, description: &str, key: Option<String>) -> Approval {
        let (reply, response) = oneshot::channel();
        if self
            .ui
            .send(UiEvent::ApprovalRequested {
                description: description.to_owned(),
                key,
                reply,
            })
            .is_err()
        {
            return Approval::Deny;
        }
        response.await.unwrap_or(Approval::Deny)
    }
}

pub fn spawn_worker(
    initial_workspace: PathBuf,
    ui: std_mpsc::Sender<UiEvent>,
) -> mpsc::UnboundedSender<WorkerCommand> {
    let (commands, command_rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("dcode-desktop-session".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = ui.send(UiEvent::Error {
                        message: format!("Could not start runtime: {error}"),
                        session_available: false,
                    });
                    return;
                }
            };
            runtime.block_on(worker_loop(initial_workspace, command_rx, ui));
        })
        .expect("start Dcode background session thread");
    commands
}

async fn worker_loop(
    initial_workspace: PathBuf,
    mut commands: mpsc::UnboundedReceiver<WorkerCommand>,
    ui: std_mpsc::Sender<UiEvent>,
) {
    let mut session = match open_session(&initial_workspace, &ui) {
        Ok(session) => Some(session),
        Err(error) => {
            let _ = ui.send(UiEvent::Error {
                message: format!("Could not open project: {error:#}"),
                session_available: false,
            });
            None
        }
    };

    while let Some(command) = commands.recv().await {
        match command {
            WorkerCommand::Shutdown => break,
            WorkerCommand::Cancel => {
                let _ = ui.send(UiEvent::Notice("No prompt is running.".into()));
            }
            WorkerCommand::NewChat(workspace) => {
                session = None;
                match open_session(&workspace, &ui) {
                    Ok(next_session) => session = Some(next_session),
                    Err(error) => {
                        let _ = ui.send(UiEvent::Error {
                            message: format!("Could not open project: {error:#}"),
                            session_available: false,
                        });
                    }
                }
            }
            WorkerCommand::SwitchWorkspace(workspace) => match open_session(&workspace, &ui) {
                Ok(next_session) => session = Some(next_session),
                Err(error) => {
                    let _ = ui.send(UiEvent::Error {
                        message: format!("Could not open project: {error:#}"),
                        session_available: session.is_some(),
                    });
                }
            },
            WorkerCommand::Prompt(prompt) => {
                let Some(active_session) = session.as_mut() else {
                    let _ = ui.send(UiEvent::Error {
                        message:
                            "No Dcode session is available. Choose a valid project folder first."
                                .into(),
                        session_available: false,
                    });
                    continue;
                };
                let outcome = drive_prompt(active_session, prompt, &mut commands, &ui).await;
                if let Some(workspace) = outcome.switch_workspace {
                    match open_session(&workspace, &ui) {
                        Ok(next_session) => session = Some(next_session),
                        Err(error) => {
                            session = None;
                            let _ = ui.send(UiEvent::Error {
                                message: format!("Could not open project: {error:#}"),
                                session_available: false,
                            });
                        }
                    }
                }
                if outcome.shutdown {
                    break;
                }
            }
        }
    }
}

struct PromptOutcome {
    switch_workspace: Option<PathBuf>,
    shutdown: bool,
}

async fn drive_prompt(
    session: &mut Session,
    prompt: String,
    commands: &mut mpsc::UnboundedReceiver<WorkerCommand>,
    ui: &std_mpsc::Sender<UiEvent>,
) -> PromptOutcome {
    let (agent_events, mut event_rx) = mpsc::unbounded_channel();
    let canceller = session.canceller();
    let _ = ui.send(UiEvent::PromptStarted);
    let _ = ui.send(UiEvent::Status("Sending prompt to model…".into()));
    let mut prompt_future = Box::pin(session.prompt_with_events(&prompt, &agent_events));
    let mut streamed = false;
    let mut switch_workspace = None;
    let mut shutdown = false;
    let mut cancellation_requested = false;

    let result = loop {
        tokio::select! {
            result = &mut prompt_future => break result,
            event = event_rx.recv() => {
                if let Some(event) = event {
                    if matches!(event, AgentEvent::Delta(_)) {
                        streamed = true;
                    }
                    forward_event(event, ui);
                }
            }
            command = commands.recv() => {
                match command {
                    Some(WorkerCommand::Cancel) => {
                        cancellation_requested = true;
                        let _ = canceller.send(true);
                        let _ = ui.send(UiEvent::Status("Cancelling current task…".into()));
                    }
                    Some(WorkerCommand::SwitchWorkspace(workspace))
                    | Some(WorkerCommand::NewChat(workspace)) => {
                        switch_workspace = Some(workspace);
                        cancellation_requested = true;
                        let _ = canceller.send(true);
                        let _ = ui.send(UiEvent::Status("Cancelling to switch project…".into()));
                    }
                    Some(WorkerCommand::Shutdown) | None => {
                        shutdown = true;
                        cancellation_requested = true;
                        let _ = canceller.send(true);
                    }
                    Some(WorkerCommand::Prompt(_)) => {
                        let _ = ui.send(UiEvent::Notice("A prompt is already running; wait or cancel it first.".into()));
                    }
                }
            }
        }
    };

    while let Ok(event) = event_rx.try_recv() {
        if matches!(event, AgentEvent::Delta(_)) {
            streamed = true;
        }
        forward_event(event, ui);
    }
    finish_prompt_result(result, streamed, cancellation_requested, ui);
    PromptOutcome {
        switch_workspace,
        shutdown,
    }
}

fn finish_prompt_result(
    result: Result<String>,
    streamed: bool,
    cancellation_requested: bool,
    ui: &std_mpsc::Sender<UiEvent>,
) {
    match result {
        Ok(answer) => {
            let _ = ui.send(UiEvent::PromptFinished { answer, streamed });
        }
        Err(_) if cancellation_requested => {
            let _ = ui.send(UiEvent::PromptCancelled);
        }
        Err(error) => {
            let _ = ui.send(UiEvent::PromptFailed(error.to_string()));
        }
    }
}

fn forward_event(event: AgentEvent, ui: &std_mpsc::Sender<UiEvent>) {
    match event {
        AgentEvent::Delta(text) => {
            let _ = ui.send(UiEvent::Delta(text));
        }
        AgentEvent::Step(step) => {
            let _ = ui.send(UiEvent::Status(format!("Agent step {step}")));
        }
        AgentEvent::ToolStart { name, .. } => {
            let _ = ui.send(UiEvent::ToolStart { name });
        }
        AgentEvent::ToolEnd { name, ok, .. } => {
            let _ = ui.send(UiEvent::ToolEnd { name, ok });
        }
        AgentEvent::ApprovalRequired { .. } => {
            let _ = ui.send(UiEvent::Status("Approval requested".into()));
        }
        AgentEvent::Notice(message) => {
            let _ = ui.send(UiEvent::Notice(message));
        }
        AgentEvent::ModelChanged(model) => {
            let _ = ui.send(UiEvent::Status(format!("Model: {model}")));
        }
        AgentEvent::Error(message) => {
            let _ = ui.send(UiEvent::Notice(format!("Agent error: {message}")));
        }
        AgentEvent::Theme(_) | AgentEvent::Usage(_) | AgentEvent::Done(_) => {}
    }
}

fn open_session(workspace: &Path, ui: &std_mpsc::Sender<UiEvent>) -> Result<Session> {
    let workspace = workspace.canonicalize()?;
    if !workspace.is_dir() {
        return Err(anyhow!("selected project path is not a directory"));
    }
    let config = crate::config::load_config(&workspace)?;
    let provider = crate::config::provider_prefill(&workspace, &config)?;
    let model = config.model.clone();
    let missing_api_key = provider_requires_api_key(&config.protocol, &config.api_key);
    let session = SessionBuilder::new(config)
        .approver(Arc::new(GuiApprover { ui: ui.clone() }))
        .open()?;
    let _ = ui.send(UiEvent::WorkspaceReady {
        workspace,
        model,
        provider_name: provider.name,
        base_url: provider.base_url,
        protocol: provider.protocol,
        api_key_env: provider.api_key_env,
        missing_api_key,
    });
    Ok(session)
}

fn provider_requires_api_key(protocol: &str, key: &str) -> bool {
    !protocol.eq_ignore_ascii_case("ollama") && key.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::{
        finish_prompt_result, provider_requires_api_key, spawn_worker, GuiApprover, UiEvent,
        WorkerCommand,
    };
    use dcode_core::{Approval, Approver};
    use std::sync::mpsc;

    #[tokio::test]
    async fn approval_defaults_to_deny_when_ui_channel_is_closed() {
        let (sender, receiver) = mpsc::channel();
        drop(receiver);
        let approver = GuiApprover { ui: sender };
        assert_eq!(approver.approve_choice("run command").await, Approval::Deny);
        assert!(!approver.approve("run command").await);
    }

    #[tokio::test]
    async fn approval_request_round_trips_explicit_allow_once() {
        let (sender, receiver) = mpsc::channel();
        let approver = GuiApprover { ui: sender };
        let responder = std::thread::spawn(move || {
            let event = receiver
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap();
            match event {
                UiEvent::ApprovalRequested {
                    description,
                    key,
                    reply,
                } => {
                    assert_eq!(description, "run safe command");
                    assert_eq!(key.as_deref(), Some("echo"));
                    reply.send(Approval::Once).unwrap();
                }
                _ => panic!("expected an approval request"),
            }
        });
        let decision = approver
            .approve_command("run safe command", Some("echo"))
            .await;
        responder.join().unwrap();
        assert_eq!(decision, Approval::Once);
    }

    #[test]
    fn local_ollama_does_not_show_missing_cloud_api_key_warning() {
        assert!(!provider_requires_api_key("ollama", ""));
        assert!(!provider_requires_api_key("OLLAMA", " "));
        assert!(provider_requires_api_key("openai", ""));
        assert!(!provider_requires_api_key("anthropic", "configured"));
    }

    #[test]
    fn prompt_error_text_does_not_override_explicit_cancellation_state() {
        let (ui, events) = mpsc::channel();
        finish_prompt_result(
            Err(anyhow::anyhow!(
                "provider rejected request: subscription cancelled"
            )),
            false,
            false,
            &ui,
        );
        match events.recv().unwrap() {
            UiEvent::PromptFailed(message) => assert!(message.contains("subscription cancelled")),
            _ => panic!("provider rejection must not be reported as a user cancellation"),
        }

        let (ui, events) = mpsc::channel();
        finish_prompt_result(
            Err(anyhow::anyhow!("request interrupted")),
            false,
            true,
            &ui,
        );
        assert!(matches!(events.recv().unwrap(), UiEvent::PromptCancelled));
    }

    #[test]
    fn failed_new_chat_does_not_leave_previous_session_active() {
        let root =
            std::env::temp_dir().join(format!("dcode_new_chat_session_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (ui, events) = mpsc::channel();
        let worker = spawn_worker(root.clone(), ui);

        loop {
            match events
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
            {
                UiEvent::WorkspaceReady { .. } => break,
                UiEvent::Error { message, .. } => {
                    panic!("could not initialize the test session: {message}")
                }
                _ => {}
            }
        }

        worker
            .send(WorkerCommand::NewChat(root.join("missing-project")))
            .unwrap();
        match events
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
        {
            UiEvent::Error {
                session_available, ..
            } => assert!(!session_available),
            _ => panic!("expected an error for the missing new-chat project"),
        }

        worker
            .send(WorkerCommand::Prompt("must not be sent".into()))
            .unwrap();
        match events
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
        {
            UiEvent::Error {
                message,
                session_available,
            } => {
                assert!(!session_available);
                assert!(message.contains("No Dcode session is available"));
            }
            _ => panic!("expected a no-session error instead of a model request"),
        }

        worker.send(WorkerCommand::Shutdown).unwrap();
        drop(worker);
        let _ = std::fs::remove_dir_all(root);
    }
}
