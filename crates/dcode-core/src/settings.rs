use crate::shared_provider::{load_project_provider_settings, ProjectProviderSettings};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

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

/// Provider endpoint and optional environment-based API key reference.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProviderConfig {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub protocol: Option<String>,
    pub models: Vec<String>,
}

/// A model resolved from dcode's own provider table.
#[derive(Clone)]
pub struct ResolvedModel {
    /// Model identifier sent to the provider API, without the dcode provider prefix.
    pub model: String,
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub protocol: Option<String>,
}

impl fmt::Debug for ResolvedModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedModel")
            .field("model", &self.model)
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[redacted]"))
            .field("protocol", &self.protocol)
            .finish()
    }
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

/// User defaults from `~/.config/dcode/dcode.json`, then project overrides from
/// `<workspace>/.dcode/config.json`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub model: Option<String>,
    pub vision_model: Option<String>,
    pub default_provider: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    pub protocol: Option<String>,
    pub models: Vec<String>,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub theme: String,
    pub auto_approve: Option<bool>,
    pub max_steps: Option<usize>,
    pub max_chars: Option<usize>,
    pub command_timeout_secs: Option<u64>,
    pub instructions: Vec<String>,
    pub allow_commands: Vec<String>,
    pub save_sessions: Option<bool>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub lsp_servers: Vec<LspServerConfig>,
    pub permissions: Vec<PermissionRule>,
    pub hooks: Vec<HookConfig>,
    pub web_allow_hosts: Vec<String>,
    pub summarize: Option<bool>,
    pub plan_mode: Option<bool>,
    pub sandbox_commands: Option<bool>,
    pub plugins: Vec<PluginConfig>,
}

impl Settings {
    fn merge(&mut self, local: Settings) {
        macro_rules! override_if_some {
            ($($field:ident),+ $(,)?) => {
                $(if local.$field.is_some() { self.$field = local.$field; })+
            };
        }
        override_if_some!(
            model,
            vision_model,
            default_provider,
            base_url,
            api_key,
            api_key_env,
            protocol,
            auto_approve,
            max_steps,
            max_chars,
            command_timeout_secs,
            save_sessions,
            summarize,
            plan_mode,
            sandbox_commands,
        );
        if !local.theme.is_empty() {
            self.theme = local.theme;
        }
        self.models.extend(local.models);
        for (name, provider) in local.providers {
            if let Some(existing) = self.providers.get_mut(&name) {
                if provider.base_url.is_some() {
                    existing.base_url = provider.base_url;
                }
                if provider.api_key.is_some() {
                    existing.api_key = provider.api_key;
                }
                if provider.api_key_env.is_some() {
                    existing.api_key_env = provider.api_key_env;
                }
                if provider.protocol.is_some() {
                    existing.protocol = provider.protocol;
                }
                existing.models.extend(provider.models);
            } else {
                self.providers.insert(name, provider);
            }
        }
        self.instructions.extend(local.instructions);
        self.allow_commands.extend(local.allow_commands);
        self.mcp_servers.extend(local.mcp_servers);
        self.lsp_servers.extend(local.lsp_servers);
        self.permissions.extend(local.permissions);
        self.hooks.extend(local.hooks);
        self.web_allow_hosts.extend(local.web_allow_hosts);
        self.plugins.extend(local.plugins);
    }

    fn merge_shared_provider(&mut self, shared: ProjectProviderSettings) {
        let provider_name = shared
            .model
            .split_once('/')
            .map(|(name, _)| name)
            .filter(|name| self.providers.contains_key(*name))
            .map(str::to_string)
            .or_else(|| self.default_provider.clone());
        if let Some(name) = provider_name {
            let provider = self.providers.entry(name).or_default();
            provider.base_url = Some(shared.base_url.clone());
            provider.protocol = Some(shared.protocol.clone());
        }
        self.model = Some(shared.model);
        self.base_url = Some(shared.base_url);
        self.protocol = Some(shared.protocol);
        self.vision_model = Some(shared.vision_model.unwrap_or_default());
    }

    /// Return configured model references such as `openai/gpt-4o-mini`.
    pub fn model_names(&self) -> Vec<String> {
        let mut models = self.models.clone();
        for (provider, config) in &self.providers {
            models.extend(
                config
                    .models
                    .iter()
                    .map(|model| format!("{provider}/{model}")),
            );
        }
        models.sort();
        models.dedup();
        models
    }

    /// Resolve a provider-qualified model, or use the configured default provider
    /// for an unqualified model ID. Unknown provider prefixes remain part of the ID.
    pub fn resolve_model(&self, reference: &str) -> ResolvedModel {
        let qualified = reference.split_once('/').and_then(|(name, model)| {
            self.providers
                .get(name)
                .map(|provider| (name, model, provider))
        });
        let defaulted = self.default_provider.as_deref().and_then(|name| {
            self.providers
                .get(name)
                .map(|provider| (name, reference, provider))
        });
        let selected = qualified.or(defaulted);

        if let Some((name, model, provider)) = selected {
            let api_key = provider
                .api_key_env
                .as_deref()
                .map(read_env_or_empty)
                .or_else(|| provider.api_key.clone())
                .or_else(|| self.api_key_env.as_deref().map(read_env_or_empty))
                .or_else(|| self.api_key.clone())
                .or_else(|| {
                    name.eq_ignore_ascii_case("openai")
                        .then(|| std::env::var("OPENAI_API_KEY").unwrap_or_default())
                })
                .or_else(|| Some(String::new()));
            ResolvedModel {
                model: model.to_string(),
                provider: Some(name.to_string()),
                base_url: provider
                    .base_url
                    .clone()
                    .filter(|url| !url.is_empty())
                    .or_else(|| self.base_url.clone().filter(|url| !url.is_empty())),
                api_key,
                protocol: provider.protocol.clone().or_else(|| self.protocol.clone()),
            }
        } else {
            ResolvedModel {
                model: reference.to_string(),
                provider: None,
                base_url: self.base_url.clone().filter(|url| !url.is_empty()),
                api_key: self
                    .api_key_env
                    .as_deref()
                    .map(read_env_or_empty)
                    .or_else(|| self.api_key.clone()),
                protocol: self.protocol.clone(),
            }
        }
    }
}

fn read_env_or_empty(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn config_directory_from(
    dcode_home: Option<&Path>,
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> PathBuf {
    if let Some(path) = dcode_home {
        return path.to_path_buf();
    }
    if let Some(path) = xdg_config_home {
        return path.join("dcode");
    }
    home.map(|path| path.join(".config").join("dcode"))
        .unwrap_or_else(|| PathBuf::from(".config").join("dcode"))
}

fn config_directory() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    config_directory_from(
        std::env::var_os("DCODE_HOME").as_deref().map(Path::new),
        std::env::var_os("XDG_CONFIG_HOME")
            .as_deref()
            .map(Path::new),
        home.as_deref().map(Path::new),
    )
}

/// The canonical user-level configuration file owned by dcode.
pub fn user_config_path() -> PathBuf {
    config_directory().join("dcode.json")
}

fn legacy_user_config_path() -> PathBuf {
    config_directory().join("config.json")
}

/// Create the user's dcode.json on `dcode init`, without overwriting an existing
/// file. Existing dcode config.json is copied forward as a one-time migration.
pub fn ensure_user_config() -> Result<PathBuf> {
    ensure_user_config_at(&config_directory())
}

fn ensure_user_config_at(directory: &Path) -> Result<PathBuf> {
    let path = directory.join("dcode.json");
    if path.exists() {
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let legacy_path = directory.join("config.json");
    let body = match std::fs::read(&legacy_path) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            include_str!("../../../examples/dcode.json")
                .as_bytes()
                .to_vec()
        }
        Err(error) => return Err(error.into()),
    };
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(path),
        Err(error) => return Err(error.into()),
    };
    #[cfg(unix)]
    if let Err(error) = file.set_permissions(std::fs::Permissions::from_mode(0o600)) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    if let Err(error) = file.write_all(&body).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}

pub fn load(workspace: &Path) -> Result<Settings> {
    let canonical = user_config_path();
    let global = if canonical.exists() {
        Some(canonical)
    } else {
        let legacy = legacy_user_config_path();
        legacy.exists().then_some(legacy)
    };
    load_from_paths(global.as_deref(), workspace)
}

fn load_from_paths(global: Option<&Path>, workspace: &Path) -> Result<Settings> {
    let mut settings = Settings::default();
    let project_config = workspace.join(".dcode").join("config.json");
    let paths = global
        .map(Path::to_path_buf)
        .into_iter()
        .chain(std::iter::once(project_config));
    for path in paths {
        if !path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let local: Settings = serde_json::from_str(&text)?;
        settings.merge(local);
    }
    if let Some(shared) = load_project_provider_settings(workspace)? {
        settings.merge_shared_provider(shared);
    }
    let mut plugin_dirs = vec![config_directory().join("plugins")];
    plugin_dirs.push(workspace.join(".dcode").join("plugins"));
    for dir in plugin_dirs {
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

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[cfg(test)]
mod tests {
    use super::{config_directory_from, ensure_user_config_at, load_from_paths, Settings};
    use std::path::Path;

    #[test]
    fn config_path_prefers_dcode_home_then_xdg_then_home() {
        assert_eq!(
            config_directory_from(
                Some(Path::new("/tmp/custom")),
                Some(Path::new("/tmp/xdg")),
                Some(Path::new("/home/test"))
            ),
            Path::new("/tmp/custom")
        );
        assert_eq!(
            config_directory_from(
                None,
                Some(Path::new("/tmp/xdg")),
                Some(Path::new("/home/test"))
            ),
            Path::new("/tmp/xdg/dcode")
        );
        assert_eq!(
            config_directory_from(None, None, Some(Path::new("/home/test"))),
            Path::new("/home/test/.config/dcode")
        );
    }

    #[test]
    fn failed_legacy_config_read_does_not_leave_canonical_config_file() {
        let root = std::env::temp_dir().join(format!(
            "dcode-config-migration-failure-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("config.json")).unwrap();

        let result = ensure_user_config_at(&root);
        let canonical = root.join("dcode.json");
        let canonical_was_left_behind = canonical.exists();
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            result.is_err(),
            "reading a legacy config directory must fail"
        );
        assert!(
            !canonical_was_left_behind,
            "failed migration must not leave an empty canonical config that masks the legacy config"
        );
    }

    #[test]
    fn bundled_dcode_json_example_matches_settings_schema() {
        let settings: Settings =
            serde_json::from_str(include_str!("../../../examples/dcode.json")).unwrap();
        assert_eq!(settings.model.as_deref(), Some("openai/gpt-4o-mini"));
        assert_eq!(settings.default_provider.as_deref(), Some("openai"));
    }

    #[test]
    fn model_resolution_uses_dcode_provider_table() {
        let settings: Settings = serde_json::from_value(serde_json::json!({
            "default_provider": "openai",
            "providers": {
                "openai": {
                    "base_url": "https://api.example.test/v1",
                    "api_key_env": "MISSING_DCODE_TEST_KEY",
                    "protocol": "openai",
                    "models": ["gpt-test"]
                }
            }
        }))
        .unwrap();
        let resolved = settings.resolve_model("openai/gpt-test");
        assert_eq!(resolved.model, "gpt-test");
        assert_eq!(resolved.provider.as_deref(), Some("openai"));
        assert_eq!(
            resolved.base_url.as_deref(),
            Some("https://api.example.test/v1")
        );
        assert_eq!(resolved.api_key.as_deref(), Some(""));
        assert_eq!(settings.model_names(), vec!["openai/gpt-test"]);
    }

    #[test]
    fn project_settings_override_user_defaults_without_dropping_other_fields() {
        let root = std::env::temp_dir().join(format!("dcode-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home_file = root.join("dcode.json");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
        std::fs::write(
            &home_file,
            r#"{"model":"openai/large","theme":"dark","max_steps":20}"#,
        )
        .unwrap();
        std::fs::write(
            workspace.join(".dcode/config.json"),
            r#"{"theme":"mint","max_steps":8}"#,
        )
        .unwrap();
        let settings = load_from_paths(Some(&home_file), &workspace).unwrap();
        assert_eq!(settings.model.as_deref(), Some("openai/large"));
        assert_eq!(settings.theme, "mint");
        assert_eq!(settings.max_steps, Some(8));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn project_provider_fields_merge_without_dropping_global_fields() {
        let root =
            std::env::temp_dir().join(format!("dcode-provider-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home_file = root.join("dcode.json");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
        std::fs::write(
            &home_file,
            r#"{"providers":{"acme":{"base_url":"https://global.test/v1","api_key":"global-key","protocol":"anthropic","models":["global-model"]}}}"#,
        ).unwrap();
        std::fs::write(
            workspace.join(".dcode/config.json"),
            r#"{"providers":{"acme":{"api_key_env":"PROJECT_KEY","models":["project-model"]}}}"#,
        )
        .unwrap();
        let settings = load_from_paths(Some(&home_file), &workspace).unwrap();
        let provider = settings.providers.get("acme").unwrap();
        assert_eq!(provider.base_url.as_deref(), Some("https://global.test/v1"));
        assert_eq!(provider.api_key.as_deref(), Some("global-key"));
        assert_eq!(provider.api_key_env.as_deref(), Some("PROJECT_KEY"));
        assert_eq!(provider.protocol.as_deref(), Some("anthropic"));
        assert_eq!(provider.models, vec!["global-model", "project-model"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explicitly_shared_provider_overrides_only_non_secret_settings() {
        let root = std::env::temp_dir().join(format!(
            "dcode-provider-share-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home_file = root.join("dcode.json");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
        std::fs::write(
            &home_file,
            r#"{"model":"private-model","base_url":"https://private.example/v1","api_key":"local-only-key","protocol":"openai"}"#,
        )
        .unwrap();
        std::fs::write(
            workspace.join(".dcode/provider.json"),
            r#"{"model":"shared-model","base_url":"https://shared.example/v1","protocol":"anthropic","vision_model":null}"#,
        )
        .unwrap();

        let settings = load_from_paths(Some(&home_file), &workspace).unwrap();
        assert_eq!(settings.model.as_deref(), Some("shared-model"));
        assert_eq!(
            settings.base_url.as_deref(),
            Some("https://shared.example/v1")
        );
        assert_eq!(settings.protocol.as_deref(), Some("anthropic"));
        assert_eq!(settings.vision_model.as_deref(), Some(""));
        assert_eq!(settings.api_key.as_deref(), Some("local-only-key"));
        assert_eq!(
            settings.resolve_model("shared-model").api_key.as_deref(),
            Some("local-only-key")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_project_provider_overrides_default_provider_route_without_losing_key() {
        let root = std::env::temp_dir().join(format!(
            "dcode-provider-precedence-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home_file = root.join("dcode.json");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
        std::fs::write(
            &home_file,
            r#"{"default_provider":"openai","providers":{"openai":{"base_url":"https://global.example/v1","api_key":"local-openai-key","protocol":"openai"}}}"#,
        )
        .unwrap();
        std::fs::write(
            workspace.join(".dcode/provider.json"),
            r#"{"model":"project-model","base_url":"https://project.example/v1","protocol":"anthropic","vision_model":null}"#,
        )
        .unwrap();

        let settings = load_from_paths(Some(&home_file), &workspace).unwrap();
        let resolved = settings.resolve_model(settings.model.as_deref().unwrap());

        assert_eq!(
            resolved.base_url.as_deref(),
            Some("https://project.example/v1")
        );
        assert_eq!(resolved.protocol.as_deref(), Some("anthropic"));
        assert_eq!(resolved.api_key.as_deref(), Some("local-openai-key"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_vision_model_overrides_global_setting() {
        let root =
            std::env::temp_dir().join(format!("dcode-vision-setting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home_file = root.join("dcode.json");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(workspace.join(".dcode")).unwrap();
        std::fs::write(&home_file, r#"{"vision_model":"openai/vision-small"}"#).unwrap();
        std::fs::write(
            workspace.join(".dcode/config.json"),
            r#"{"vision_model":"local/vision"}"#,
        )
        .unwrap();

        let settings = load_from_paths(Some(&home_file), &workspace).unwrap();
        assert_eq!(settings.vision_model.as_deref(), Some("local/vision"));
        let _ = std::fs::remove_dir_all(root);
    }
}
