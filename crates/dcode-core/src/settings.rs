use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LspServerConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub extensions: Vec<String>,
}

/// `action` is `allow` or `deny`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionRule {
    pub action: String,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
}

/// `event` is `before_tool`, `after_tool`, `user_prompt`, or `done`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HookConfig {
    pub event: String,
    pub command: String,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// Local plugin manifest. Drop JSON files in `<workspace>/.dcode/plugins/`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PluginConfig {
    pub name: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub lsp_servers: Vec<LspServerConfig>,
    #[serde(default)]
    pub permissions: Vec<PermissionRule>,
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
    #[serde(default)]
    pub web_allow_hosts: Vec<String>,
    #[serde(default)]
    pub instructions: Vec<String>,
}

/// User defaults, merged: `~/.config/dcode/config.json` then `<workspace>/.dcode/config.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub auto_approve: Option<bool>,
    #[serde(default)]
    pub max_steps: Option<usize>,
    #[serde(default)]
    pub max_chars: Option<usize>,
    #[serde(default)]
    pub command_timeout_secs: Option<u64>,
    #[serde(default)]
    pub instructions: Vec<String>,
    #[serde(default)]
    pub allow_commands: Vec<String>,
    #[serde(default)]
    pub save_sessions: Option<bool>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub lsp_servers: Vec<LspServerConfig>,
    #[serde(default)]
    pub permissions: Vec<PermissionRule>,
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
    #[serde(default)]
    pub web_allow_hosts: Vec<String>,
    #[serde(default)]
    pub summarize: Option<bool>,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub plan_mode: Option<bool>,
    #[serde(default)]
    pub sandbox_commands: Option<bool>,
    #[serde(default)]
    pub plugins: Vec<PluginConfig>,
}

fn config_path() -> std::path::PathBuf {
    if let Ok(home) = std::env::var("DCODE_HOME") {
        return std::path::PathBuf::from(home).join("config.json");
    }
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::var("HOME")
                .map(|h| std::path::PathBuf::from(h).join(".config"))
                .unwrap_or_else(|_| std::path::PathBuf::from(".config"))
        });
    base.join("dcode").join("config.json")
}

pub fn load(workspace: &Path) -> Result<Settings> {
    let mut settings = Settings::default();
    for path in [config_path(), workspace.join(".dcode").join("config.json")] {
        if !path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let local: Settings = serde_json::from_str(&text)?;
        if !local.theme.is_empty() {
            settings.theme = local.theme;
        }
        if local.auto_approve.is_some() {
            settings.auto_approve = local.auto_approve;
        }
        if local.max_steps.is_some() {
            settings.max_steps = local.max_steps;
        }
        if local.max_chars.is_some() {
            settings.max_chars = local.max_chars;
        }
        if local.command_timeout_secs.is_some() {
            settings.command_timeout_secs = local.command_timeout_secs;
        }
        if local.save_sessions.is_some() {
            settings.save_sessions = local.save_sessions;
        }
        settings.instructions.extend(local.instructions);
        settings.allow_commands.extend(local.allow_commands);
        settings.mcp_servers.extend(local.mcp_servers);
        settings.lsp_servers.extend(local.lsp_servers);
        settings.permissions.extend(local.permissions);
        settings.hooks.extend(local.hooks);
        settings.web_allow_hosts.extend(local.web_allow_hosts);
        if local.summarize.is_some() {
            settings.summarize = local.summarize;
        }
        if local.protocol.is_some() {
            settings.protocol = local.protocol;
        }
        if local.plan_mode.is_some() {
            settings.plan_mode = local.plan_mode;
        }
        if local.sandbox_commands.is_some() {
            settings.sandbox_commands = local.sandbox_commands;
        }
        settings.plugins.extend(local.plugins);
    }
    let mut plugin_dirs = vec![config_path().parent().map(|p| p.join("plugins"))];
    plugin_dirs.push(Some(workspace.join(".dcode").join("plugins")));
    for dir in plugin_dirs.into_iter().flatten() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        files.sort();
        for path in files {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(plugin) = serde_json::from_str::<PluginConfig>(&text) else {
                continue;
            };
            if plugin.enabled == Some(false) {
                continue;
            }
            settings.instructions.extend(plugin.instructions);
            settings.mcp_servers.extend(plugin.mcp_servers);
            settings.lsp_servers.extend(plugin.lsp_servers);
            settings.permissions.extend(plugin.permissions);
            settings.hooks.extend(plugin.hooks);
            settings.web_allow_hosts.extend(plugin.web_allow_hosts);
        }
    }
    Ok(settings)
}

/// Project memory, read from `AGENTS.md` or `.dcode/INSTRUCTIONS.md`.
pub fn project_instructions(workspace: &Path) -> String {
    for name in ["AGENTS.md", ".dcode/INSTRUCTIONS.md", "dcode.md"] {
        let path = workspace.join(name);
        if let Ok(text) = std::fs::read_to_string(path) {
            let text = text.trim();
            if !text.is_empty() {
                return format!("## Project instructions ({name})\n{text}");
            }
        }
    }
    String::new()
}
