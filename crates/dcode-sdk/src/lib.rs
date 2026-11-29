//! Embed dcode in another Rust program.
//!
//! ```no_run
//! use dcode_sdk::SessionBuilder;
//! use dcode_core::Config;
//!
//! # async fn demo() -> anyhow::Result<()> {
//! let mut session = SessionBuilder::new(Config::default()).open()?;
//! let answer = session.prompt("summarize this repo").await?;
//! println!("{answer}");
//! # Ok(())
//! # }
//! ```

use anyhow::Result;
use dcode_agent::{Agent, SlashOutcome};
use dcode_client::{transport_from_config, ApiProtocol};
use dcode_core::{AgentEvent, Approval, Approver, AutoApprover, Config};
use std::future::Future;
use std::sync::Arc;
use std::task::Poll;
use tokio::sync::mpsc::{self, UnboundedReceiver};

pub use dcode_agent::SlashOutcome as CommandOutcome;
pub use dcode_core::{AgentEvent as Event, Config as SessionConfig};

struct DenyApprover;

#[async_trait::async_trait]
impl Approver for DenyApprover {
    async fn approve(&self, _description: &str) -> bool {
        false
    }

    async fn approve_choice(&self, _description: &str) -> Approval {
        Approval::Deny
    }
}

/// Builder for an isolated agent session.
pub struct SessionBuilder {
    config: Config,
    protocol: Option<ApiProtocol>,
    approver: Option<Arc<dyn Approver>>,
}

impl SessionBuilder {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            protocol: None,
            approver: None,
        }
    }

    pub fn protocol(mut self, protocol: ApiProtocol) -> Self {
        self.protocol = Some(protocol);
        self
    }

    pub fn approver(mut self, approver: Arc<dyn Approver>) -> Self {
        self.approver = Some(approver);
        self
    }

    pub fn open(self) -> Result<Session> {
        let mut config = self.config;
        let protocol = match self.protocol {
            Some(protocol) => protocol,
            None => config.protocol.parse::<ApiProtocol>().map_err(|error| {
                anyhow::anyhow!("invalid API protocol '{}': {error}", config.protocol)
            })?,
        };
        config.protocol = protocol.to_string();
        let transport = transport_from_config(&config);
        let approver = self.approver.unwrap_or_else(|| {
            if config.auto_approve {
                Arc::new(AutoApprover)
            } else {
                Arc::new(DenyApprover)
            }
        });
        let (events, receiver) = mpsc::unbounded_channel();
        let agent = Agent::new(config, transport, approver, events);
        Ok(Session {
            agent,
            events: receiver,
        })
    }
}

/// A running dcode session with an unbounded event stream.
pub struct Session {
    agent: Agent,
    events: UnboundedReceiver<AgentEvent>,
}

impl Session {
    /// Stable identifier used by the local session checkpoint file.
    pub fn session_id(&self) -> &str {
        self.agent.session_id()
    }

    /// Clone a handle that can cancel the currently running prompt.
    pub fn canceller(&self) -> tokio::sync::watch::Sender<bool> {
        self.agent.canceller()
    }

    /// Run one prompt to completion. Events are queued for [`Session::next_event`].
    pub async fn prompt(&mut self, input: &str) -> Result<String> {
        self.agent.run(input).await
    }

    /// Run a prompt while forwarding agent events to another consumer.
    /// Events still queued when the prompt completes are forwarded before return.
    pub fn prompt_with_events<'a>(
        &'a mut self,
        input: &'a str,
        forward: &'a tokio::sync::mpsc::UnboundedSender<AgentEvent>,
    ) -> impl std::future::Future<Output = Result<String>> + 'a {
        let Session { agent, events } = self;
        let run = agent.run(input);
        async move {
            tokio::pin!(run);
            std::future::poll_fn(|cx| {
                let result = run.as_mut().poll(cx);
                while let Poll::Ready(Some(event)) = events.poll_recv(cx) {
                    let _ = forward.send(event);
                }
                match result {
                    Poll::Ready(result) => Poll::Ready(result),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await
        }
    }

    /// Handle a slash command without touching the model unless it returns `Model`.
    pub fn slash(&mut self, input: &str) -> SlashOutcome {
        self.agent.slash(input)
    }

    /// Next event from the running session, if any.
    pub async fn next_event(&mut self) -> Option<AgentEvent> {
        self.events.recv().await
    }

    /// Direct access for callers that need the full agent API.
    pub fn agent(&mut self) -> &mut Agent {
        &mut self.agent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcode_client::Transport;
    use dcode_core::{StreamResult, ToolCall};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use tokio::sync::oneshot;

    struct ToolThenTextTransport(AtomicUsize);

    #[async_trait::async_trait]
    impl Transport for ToolThenTextTransport {
        async fn chat(
            &self,
            _messages: &[Value],
            _tools: &[Value],
            _events: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
        ) -> anyhow::Result<StreamResult> {
            if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                Ok(StreamResult {
                    tool_calls: vec![ToolCall {
                        id: "call-1".into(),
                        name: "run_command".into(),
                        arguments: json!({"command": "touch .sdk-approval-test-marker"})
                            .to_string(),
                    }],
                    ..StreamResult::default()
                })
            } else {
                Ok(StreamResult {
                    text: "complete".into(),
                    ..StreamResult::default()
                })
            }
        }
    }

    struct CapturingTransport {
        calls: AtomicUsize,
        requests: Arc<Mutex<Vec<Vec<Value>>>>,
    }

    #[async_trait::async_trait]
    impl Transport for CapturingTransport {
        async fn chat(
            &self,
            messages: &[Value],
            _tools: &[Value],
            _events: &tokio::sync::mpsc::UnboundedSender<AgentEvent>,
        ) -> anyhow::Result<StreamResult> {
            self.requests.lock().unwrap().push(messages.to_vec());
            let call = self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(StreamResult {
                text: format!("answer-{call}"),
                ..StreamResult::default()
            })
        }
    }

    struct DeferredApprover {
        requests: tokio::sync::mpsc::UnboundedSender<oneshot::Sender<Approval>>,
    }

    #[async_trait::async_trait]
    impl Approver for DeferredApprover {
        async fn approve(&self, _description: &str) -> bool {
            false
        }

        async fn approve_command(&self, _description: &str, _key: Option<&str>) -> Approval {
            let (reply, response) = oneshot::channel();
            if self.requests.send(reply).is_err() {
                return Approval::Deny;
            }
            response.await.unwrap_or(Approval::Deny)
        }
    }

    #[test]
    fn session_opens_and_handles_slash() {
        let mut session = SessionBuilder::new(Config::default()).open().unwrap();
        assert!(!session.session_id().is_empty());
        match session.slash("/tools") {
            SlashOutcome::Handled(text) => assert!(text.contains("tools (")),
            _ => panic!("expected handled slash outcome"),
        }
        match session.slash("/not-a-command") {
            SlashOutcome::Handled(text) => assert!(text.contains("unknown command")),
            _ => panic!("expected handled slash outcome"),
        }
    }

    #[test]
    fn invalid_configured_protocol_is_rejected() {
        let config = Config {
            protocol: "not-a-supported-protocol".into(),
            ..Config::default()
        };
        let error = match SessionBuilder::new(config).open() {
            Ok(_) => panic!("invalid protocol should be rejected"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("invalid API protocol"));
    }

    #[tokio::test]
    async fn consecutive_prompts_reuse_the_same_conversation_history() {
        let config = Config {
            persist_sessions: false,
            ..Config::default()
        };
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (agent_events, receiver) = mpsc::unbounded_channel();
        let agent = Agent::new(
            config,
            Box::new(CapturingTransport {
                calls: AtomicUsize::new(0),
                requests: requests.clone(),
            }),
            Arc::new(DenyApprover),
            agent_events,
        );
        let mut session = Session {
            agent,
            events: receiver,
        };

        assert_eq!(
            session.prompt("Remember the color: indigo.").await.unwrap(),
            "answer-0"
        );
        assert_eq!(
            session
                .prompt("What color did I ask you to remember?")
                .await
                .unwrap(),
            "answer-1"
        );

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2, "one model request per simple turn");
        let second_turn = &requests[1];
        assert!(second_turn.iter().any(|message| {
            message.get("role").and_then(Value::as_str) == Some("user")
                && message
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|content| content.contains("Remember the color: indigo."))
        }));
        assert!(second_turn.iter().any(|message| {
            message.get("role").and_then(Value::as_str) == Some("assistant")
                && message
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|content| content.contains("answer-0"))
        }));
        assert!(second_turn.iter().any(|message| {
            message.get("role").and_then(Value::as_str) == Some("user")
                && message
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|content| {
                        content.contains("What color did I ask you to remember?")
                    })
        }));
    }

    #[tokio::test]
    async fn tool_start_is_forwarded_before_waiting_for_approval() {
        let config = Config {
            persist_sessions: false,
            ..Config::default()
        };
        let (agent_events, receiver) = mpsc::unbounded_channel();
        let (approval_tx, mut approval_rx) = mpsc::unbounded_channel();
        let agent = Agent::new(
            config,
            Box::new(ToolThenTextTransport(AtomicUsize::new(0))),
            Arc::new(DeferredApprover {
                requests: approval_tx,
            }),
            agent_events,
        );
        let mut session = Session {
            agent,
            events: receiver,
        };
        let (forward_tx, mut forward_rx) = mpsc::unbounded_channel();
        let prompt = tokio::spawn(async move {
            session
                .prompt_with_events("run a command", &forward_tx)
                .await
        });

        let approval_reply = approval_rx
            .recv()
            .await
            .expect("agent should request approval for run_command");
        let mut saw_tool_start = false;
        while let Ok(event) = forward_rx.try_recv() {
            if matches!(event, AgentEvent::ToolStart { name, .. } if name == "run_command") {
                saw_tool_start = true;
            }
        }
        approval_reply.send(Approval::Deny).unwrap();
        assert_eq!(prompt.await.unwrap().unwrap(), "complete");
        assert!(
            saw_tool_start,
            "ToolStart must be forwarded before the prompt yields at approval"
        );
    }
}
