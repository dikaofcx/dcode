pub mod opencode;
pub mod rewind;
pub mod settings;

pub use settings::{HookConfig, LspServerConfig, McpServerConfig, PermissionRule};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    pub model: String,
    pub base_url: String,
    pub api_key: String,
    pub workspace: PathBuf,
    pub auto_approve: bool,
    pub denied: Vec<String>,
    pub max_steps: usize,
    pub max_chars: usize,
    pub command_timeout_secs: u64,
    pub allow_commands: Vec<String>,
    pub instructions: String,
    pub persist_sessions: bool,
    pub mcp_servers: Vec<McpServerConfig>,
    pub lsp_servers: Vec<LspServerConfig>,
    pub permissions: Vec<PermissionRule>,
    pub hooks: Vec<HookConfig>,
    pub web_allow_hosts: Vec<String>,
    pub summarize: bool,
    pub protocol: String,
    pub plan_mode: bool,
    pub sandbox_commands: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "gpt-4o-mini".into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            workspace: std::path::PathBuf::from("."),
            auto_approve: false,
            denied: Vec::new(),
            max_steps: 12,
            max_chars: 24_000,
            command_timeout_secs: 120,
            allow_commands: Vec::new(),
            instructions: String::new(),
            persist_sessions: true,
            mcp_servers: Vec::new(),
            lsp_servers: Vec::new(),
            permissions: Vec::new(),
            hooks: Vec::new(),
            web_allow_hosts: Vec::new(),
            summarize: true,
            protocol: "openai".into(),
            plan_mode: false,
            sandbox_commands: false,
        }
    }
}

impl Config {
    pub fn is_denied(&self, tool: &str) -> bool {
        self.denied.iter().any(|d| d == tool)
    }

    /// Explicit permission rule: `Some(true)` allow without prompt,
    /// `Some(false)` deny, `None` no rule (fall back to approval flow).
    pub fn permission(&self, tool: &str, args: &serde_json::Value) -> Option<bool> {
        let paths: Vec<&str> = ["path", "src", "dst"]
            .iter()
            .filter_map(|key| args.get(*key).and_then(serde_json::Value::as_str))
            .collect();
        let command = args.get("command").and_then(serde_json::Value::as_str);
        for rule in &self.permissions {
            let action = rule.action.eq_ignore_ascii_case("allow");
            if !action && !rule.action.eq_ignore_ascii_case("deny") {
                continue;
            }
            if let Some(expected) = &rule.tool {
                if expected != "*" && expected != tool {
                    continue;
                }
            }
            if let Some(expected) = &rule.path {
                let hit = paths.iter().any(|p| {
                    if let Some(prefix) = expected.strip_suffix("**") {
                        p.starts_with(prefix)
                    } else {
                        p == expected
                    }
                });
                if !hit {
                    continue;
                }
            }
            if let Some(expected) = &rule.command {
                let hit = command
                    .map(|c| {
                        if let Some(prefix) = expected.strip_suffix("*") {
                            c.starts_with(prefix)
                        } else {
                            c.contains(expected)
                        }
                    })
                    .unwrap_or(false);
                if !hit {
                    continue;
                }
            }
            return Some(action);
        }
        None
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StreamResult {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub calls: u64,
}

impl Usage {
    pub fn add(&mut self, result: &StreamResult) {
        self.prompt_tokens += result.prompt_tokens;
        self.completion_tokens += result.completion_tokens;
        self.calls += 1;
    }
}

/// Live updates from the agent to the CLI or TUI.
pub enum AgentEvent {
    Delta(String),
    Step(usize),
    ToolStart {
        name: String,
        args: String,
    },
    ToolEnd {
        name: String,
        output: String,
        ok: bool,
    },
    ApprovalRequired {
        description: String,
        key: Option<String>,
    },
    Usage(Usage),
    Notice(String),
    ModelChanged(String),
    Theme(String),
    Done(String),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    Safe,
    Write,
    Destructive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Approval {
    Deny,
    Once,
    /// Remember this command prefix for the rest of the session.
    Always(String),
}

#[async_trait]
pub trait Approver: Send + Sync {
    async fn approve(&self, description: &str) -> bool;
    async fn approve_choice(&self, description: &str) -> Approval {
        if self.approve(description).await {
            Approval::Once
        } else {
            Approval::Deny
        }
    }
    async fn approve_command(&self, description: &str, _key: Option<&str>) -> Approval {
        self.approve_choice(description).await
    }
}

pub struct AutoApprover;

#[async_trait]
impl Approver for AutoApprover {
    async fn approve(&self, _description: &str) -> bool {
        true
    }
}

pub fn cap(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_string()
    } else {
        format!("{}... [truncated]", &s[..n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_keeps_short_text_and_truncates_long_text() {
        assert_eq!(cap("abc", 10), "abc");
        assert!(cap("abcdefghij", 3).starts_with("abc"));
    }

    fn rule(
        action: &str,
        tool: Option<&str>,
        path: Option<&str>,
        command: Option<&str>,
    ) -> crate::settings::PermissionRule {
        crate::settings::PermissionRule {
            action: action.into(),
            tool: tool.map(str::to_string),
            path: path.map(str::to_string),
            command: command.map(str::to_string),
        }
    }

    #[test]
    fn permission_denies_path_prefix() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("deny", Some("delete_file"), Some("secret/**"), None));
        assert_eq!(
            config.permission("delete_file", &serde_json::json!({"path":"secret/a.txt"})),
            Some(false)
        );
        assert_eq!(
            config.permission("delete_file", &serde_json::json!({"path":"public/a.txt"})),
            None
        );
    }

    #[test]
    fn permission_allows_command_prefix() {
        let mut config = Config::default();
        config
            .permissions
            .push(rule("allow", Some("run_command"), None, Some("cargo *")));
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"cargo test"})),
            Some(true)
        );
        assert_eq!(
            config.permission("run_command", &serde_json::json!({"command":"rm -rf x"})),
            None
        );
    }
}
