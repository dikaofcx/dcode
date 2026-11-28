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
use dcode_client::{ApiProtocol, HttpTransport};
use dcode_core::{AgentEvent, Approval, Approver, AutoApprover, Config};
use std::sync::Arc;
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
        let protocol = self
            .protocol
            .or_else(|| self.config.protocol.parse::<ApiProtocol>().ok())
            .unwrap_or_default();
        let transport = Box::new(HttpTransport::with_protocol(
            self.config.base_url.clone(),
            self.config.api_key.clone(),
            self.config.model.clone(),
            protocol,
        ));
        let approver = self.approver.unwrap_or_else(|| {
            if self.config.auto_approve {
                Arc::new(AutoApprover)
            } else {
                Arc::new(DenyApprover)
            }
        });
        let (events, receiver) = mpsc::unbounded_channel();
        let agent = Agent::new(self.config, transport, approver, events);
        Ok(Session {
            agent,
            events: receiver,
        })
    }
}

/// A running dcode session with a bounded event stream.
pub struct Session {
    agent: Agent,
    events: UnboundedReceiver<AgentEvent>,
}

impl Session {
    /// Stable identifier used by the local session checkpoint file.
    pub fn session_id(&self) -> &str {
        self.agent.session_id()
    }

    /// Run one prompt to completion. Events are queued for [`Session::next_event`].
    pub async fn prompt(&mut self, input: &str) -> Result<String> {
        self.agent.run(input).await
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
}
