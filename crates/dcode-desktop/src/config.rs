use anyhow::{anyhow, Result};
use dcode_core::settings::{self, ResolvedModel, Settings};
use dcode_core::Config;
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
struct Overrides {
    model: Option<String>,
    base_url: Option<String>,
    protocol: Option<String>,
    api_key: Option<String>,
    openai_api_key: Option<String>,
}

pub fn load_config(workspace: &Path) -> Result<Config> {
    let workspace = workspace.canonicalize()?;
    let settings = settings::load(&workspace)?;
    let overrides = Overrides {
        model: std::env::var("DCODE_MODEL").ok(),
        base_url: std::env::var("DCODE_BASE_URL").ok(),
        protocol: std::env::var("DCODE_PROTOCOL").ok(),
        api_key: std::env::var("DCODE_API_KEY").ok(),
        openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
    };
    build_config_for(workspace, settings, overrides)
}

fn build_config_for(
    workspace: PathBuf,
    settings: Settings,
    overrides: Overrides,
) -> Result<Config> {
    let reference = overrides
        .model
        .or(settings.model.clone())
        .unwrap_or_else(|| "openai/gpt-4o-mini".into());
    let resolved = settings.resolve_model(&reference);
    let primary_provider = resolved.provider.clone();
    let model = resolved.model.clone();
    let base_url = overrides
        .base_url
        .filter(|value| !value.trim().is_empty())
        .or(resolved.base_url.clone())
        .unwrap_or_else(|| "https://api.openai.com/v1".into());
    let protocol = overrides
        .protocol
        .filter(|value| !value.trim().is_empty())
        .or(resolved.protocol.clone())
        .or(settings.protocol.clone())
        .unwrap_or_else(|| "openai".into());
    let api_key = choose_api_key(
        overrides.api_key,
        resolved.api_key.clone(),
        overrides.openai_api_key,
        &protocol,
    );
    let vision_model = resolve_vision_model(
        &settings,
        primary_provider.as_deref(),
        &base_url,
        &protocol,
        &api_key,
    )?;
    let mut instructions = settings.instructions.join("\n\n");
    let project = settings::project_instructions(&workspace);
    if !project.is_empty() {
        if !instructions.is_empty() {
            instructions.push_str("\n\n");
        }
        instructions.push_str(&project);
    }

    Ok(Config {
        model,
        base_url,
        api_key,
        workspace,
        auto_approve: settings.auto_approve.unwrap_or(false),
        denied: Vec::new(),
        max_steps: settings.max_steps.unwrap_or(12),
        max_chars: settings.max_chars.unwrap_or(24_000),
        command_timeout_secs: settings.command_timeout_secs.unwrap_or(120),
        allow_commands: settings.allow_commands,
        instructions,
        persist_sessions: settings.save_sessions.unwrap_or(true),
        mcp_servers: settings.mcp_servers,
        lsp_servers: settings.lsp_servers,
        permissions: settings.permissions,
        hooks: settings.hooks,
        web_allow_hosts: settings.web_allow_hosts,
        summarize: settings.summarize.unwrap_or(true),
        protocol,
        vision_model,
        plan_mode: settings.plan_mode.unwrap_or(false),
        sandbox_commands: settings.sandbox_commands.unwrap_or(false),
    })
}

fn choose_api_key(
    dcode_key: Option<String>,
    resolved_key: Option<String>,
    openai_key: Option<String>,
    protocol: &str,
) -> String {
    dcode_key
        .or(resolved_key.filter(|key| !key.is_empty()))
        .or_else(|| {
            protocol
                .eq_ignore_ascii_case("openai")
                .then_some(openai_key)
                .flatten()
        })
        .unwrap_or_default()
}

fn resolve_vision_model(
    settings: &Settings,
    primary_provider: Option<&str>,
    primary_base_url: &str,
    primary_protocol: &str,
    primary_api_key: &str,
) -> Result<Option<ResolvedModel>> {
    let Some(reference) = settings.vision_model.as_deref() else {
        return Ok(None);
    };
    let mut vision = settings.resolve_model(reference);
    let vision_protocol = vision
        .protocol
        .clone()
        .unwrap_or_else(|| primary_protocol.to_string());
    let same_provider = match (vision.provider.as_deref(), primary_provider) {
        (Some(vision_provider), Some(primary_provider)) => {
            vision_provider.eq_ignore_ascii_case(primary_provider)
        }
        (None, _) => true,
        _ => false,
    };
    if !same_provider {
        let provider_name = vision.provider.as_deref().unwrap_or_default();
        let provider_url = settings
            .providers
            .get(provider_name)
            .and_then(|provider| provider.base_url.as_ref())
            .filter(|url| !url.trim().is_empty())
            .ok_or_else(|| {
                anyhow!("vision provider '{provider_name}' requires its own base_url")
            })?;
        vision.base_url = Some(provider_url.clone());
    } else if vision.base_url.is_none() {
        vision.base_url = Some(primary_base_url.to_string());
    }
    if vision.provider.is_none() || same_provider {
        vision.api_key = Some(primary_api_key.to_string());
    } else if let Some(provider_name) = vision.provider.as_deref() {
        let has_provider_credentials = settings
            .providers
            .get(provider_name)
            .is_some_and(|provider| provider.api_key.is_some() || provider.api_key_env.is_some());
        if !has_provider_credentials {
            vision.api_key = Some(String::new());
        }
    }
    vision.protocol = Some(vision_protocol);
    Ok(Some(vision))
}

#[derive(Clone, Debug)]
pub struct ProviderPrefill {
    pub name: String,
    pub model: String,
    pub base_url: String,
    pub protocol: String,
    pub api_key_env: String,
}

/// Non-secret values used to prefill the GTK provider dialog. API key bytes are
/// deliberately excluded; the entry is always blank when the dialog opens.
pub fn provider_prefill(workspace: &Path, config: &Config) -> Result<ProviderPrefill> {
    let settings = settings::load(workspace)?;
    let reference = std::env::var("DCODE_MODEL")
        .ok()
        .or(settings.model.clone())
        .unwrap_or_else(|| format!("openai/{}", config.model));
    let resolved = settings.resolve_model(&reference);
    let name = resolved
        .provider
        .or(settings.default_provider.clone())
        .unwrap_or_else(|| "desktop".into());
    let api_key_env = settings
        .providers
        .get(&name)
        .and_then(|provider| provider.api_key_env.clone())
        .or(settings.api_key_env.clone())
        .unwrap_or_default();
    Ok(ProviderPrefill {
        name,
        model: config.model.clone(),
        base_url: config.base_url.clone(),
        protocol: config.protocol.clone(),
        api_key_env,
    })
}

static SETTINGS_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Save provider settings to the same user-level file consumed by the CLI.
/// Credentials are never written into the selected project directory.
pub fn save_provider_settings(
    provider_name: &str,
    protocol: &str,
    model: &str,
    base_url: &str,
    api_key: &str,
    api_key_env: &str,
) -> Result<PathBuf> {
    let path = settings::user_config_path();
    save_provider_settings_to(
        &path,
        provider_name,
        protocol,
        model,
        base_url,
        api_key,
        api_key_env,
    )?;
    Ok(path)
}

fn save_provider_settings_to(
    path: &Path,
    provider_name: &str,
    protocol: &str,
    model: &str,
    base_url: &str,
    api_key: &str,
    api_key_env: &str,
) -> Result<()> {
    let provider_name = provider_name.trim();
    if provider_name.is_empty()
        || provider_name.len() > 48
        || !provider_name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(anyhow!(
            "provider name must use 1–48 letters, numbers, dots, dashes, or underscores"
        ));
    }
    let protocol = protocol.trim().to_ascii_lowercase();
    if !matches!(
        protocol.as_str(),
        "openai" | "anthropic" | "google" | "ollama"
    ) {
        return Err(anyhow!("unsupported provider protocol: {protocol}"));
    }
    let model = model.trim();
    if model.is_empty() {
        return Err(anyhow!("model name cannot be empty"));
    }
    if !api_key.trim().is_empty() && !api_key_env.trim().is_empty() {
        return Err(anyhow!(
            "enter an API key or an environment variable name, not both"
        ));
    }
    let api_key_env = api_key_env.trim();
    if !api_key_env.is_empty() && !valid_env_name(api_key_env) {
        return Err(anyhow!("environment variable name is not valid"));
    }
    let base_url = if base_url.trim().is_empty() {
        default_provider_url(&protocol)
    } else {
        base_url.trim().to_owned()
    };
    if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
        return Err(anyhow!("base URL must start with http:// or https://"));
    }

    let mut root = if path.exists() {
        let text = fs::read_to_string(path)?;
        serde_json::from_str::<Value>(&text)
            .map_err(|error| anyhow!("could not read existing Dcode settings: {error}"))?
    } else {
        json!({})
    };
    let root_object = root
        .as_object_mut()
        .ok_or_else(|| anyhow!("Dcode settings must contain a JSON object"))?;
    let providers = root_object.entry("providers").or_insert_with(|| json!({}));
    let providers = providers
        .as_object_mut()
        .ok_or_else(|| anyhow!("providers in Dcode settings must be an object"))?;
    let provider = providers
        .entry(provider_name.to_owned())
        .or_insert_with(|| json!({}));
    let provider = provider
        .as_object_mut()
        .ok_or_else(|| anyhow!("the selected provider settings must be an object"))?;

    provider.insert("protocol".into(), json!(protocol));
    provider.insert("base_url".into(), json!(base_url));
    let models = provider.entry("models").or_insert_with(|| json!([]));
    let models = models
        .as_array_mut()
        .ok_or_else(|| anyhow!("provider models in Dcode settings must be an array"))?;
    if !models.iter().any(|value| value.as_str() == Some(model)) {
        models.push(json!(model));
    }
    if protocol == "ollama" {
        provider.remove("api_key");
        provider.remove("api_key_env");
    } else if !api_key.trim().is_empty() {
        provider.insert("api_key".into(), json!(api_key));
        provider.remove("api_key_env");
    } else if !api_key_env.is_empty() {
        provider.insert("api_key_env".into(), json!(api_key_env));
        provider.remove("api_key");
    }
    root_object.insert("model".into(), json!(format!("{provider_name}/{model}")));
    root_object.insert("default_provider".into(), json!(provider_name));

    let serialized = format!("{}\n", serde_json::to_string_pretty(&root)?);
    atomic_write_private(path, serialized.as_bytes())
}

fn valid_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'A'..=b'Z' | b'a'..=b'z' | b'_'))
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn default_provider_url(protocol: &str) -> String {
    match protocol {
        "anthropic" => "https://api.anthropic.com/v1".into(),
        "google" => "https://generativelanguage.googleapis.com/v1beta".into(),
        "ollama" => "http://localhost:11434".into(),
        _ => "https://api.openai.com/v1".into(),
    }
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| anyhow!("settings path has no file name"))?
        .to_string_lossy();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let mut staged = None;
    for _ in 0..128 {
        let sequence = SETTINGS_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(
            ".{file_name}.dcode-{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&temporary) {
            Ok(file) => {
                staged = Some((temporary, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    let (temporary, mut file) =
        staged.ok_or_else(|| anyhow!("could not create a private settings temp file"))?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    drop(file);
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{build_config_for, choose_api_key, Overrides};
    use dcode_core::settings::Settings;
    use serde_json::json;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    #[test]
    fn api_key_precedence_matches_cli_and_does_not_leak_openai_key_to_other_protocols() {
        assert_eq!(
            choose_api_key(
                Some("explicit".into()),
                Some("provider".into()),
                Some("openai".into()),
                "openai"
            ),
            "explicit"
        );
        assert_eq!(
            choose_api_key(
                None,
                Some("provider".into()),
                Some("openai".into()),
                "anthropic"
            ),
            "provider"
        );
        assert_eq!(
            choose_api_key(None, None, Some("openai".into()), "anthropic"),
            ""
        );
        assert_eq!(
            choose_api_key(None, None, Some("openai".into()), "openai"),
            "openai"
        );
    }

    #[test]
    fn project_settings_and_provider_fields_are_mapped_into_session_config() {
        let settings: Settings = serde_json::from_value(json!({
            "model": "acme/code-model",
            "providers": {
                "acme": {
                    "base_url": "https://provider.example/v1",
                    "api_key": "provider-key",
                    "protocol": "openai",
                    "models": ["code-model"]
                }
            },
            "instructions": ["global instruction", "project preference"],
            "max_steps": 7,
            "save_sessions": true,
            "sandbox_commands": true
        }))
        .unwrap();
        let workspace = std::env::current_dir().unwrap();
        let config = build_config_for(workspace.clone(), settings, Overrides::default()).unwrap();
        assert_eq!(config.model, "code-model");
        assert_eq!(config.base_url, "https://provider.example/v1");
        assert_eq!(config.api_key, "provider-key");
        assert_eq!(config.protocol, "openai");
        assert_eq!(config.workspace, workspace);
        assert_eq!(config.max_steps, 7);
        assert!(config.instructions.contains("global instruction"));
        assert!(config.instructions.contains("project preference"));
        assert!(config.sandbox_commands);
    }

    fn temporary_settings_path(label: &str) -> (PathBuf, PathBuf) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "dcode-desktop-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        (directory.clone(), directory.join("dcode.json"))
    }

    #[test]
    fn provider_settings_preserve_other_fields_and_write_private_config() {
        let (directory, path) = temporary_settings_path("provider-save");
        std::fs::write(
            &path,
            r#"{"max_steps":7,"providers":{"other":{"base_url":"https://other.example/v1"}}}"#,
        )
        .unwrap();
        super::save_provider_settings_to(&path, "local", "ollama", "qwen2.5-coder:7b", "", "", "")
            .unwrap();

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["model"], "local/qwen2.5-coder:7b");
        assert_eq!(saved["default_provider"], "local");
        assert_eq!(saved["max_steps"], 7);
        assert_eq!(
            saved["providers"]["other"]["base_url"],
            "https://other.example/v1"
        );
        assert_eq!(
            saved["providers"]["local"]["base_url"],
            "http://localhost:11434"
        );
        assert_eq!(saved["providers"]["local"]["protocol"], "ollama");
        assert!(saved["providers"]["local"].get("api_key").is_none());
        #[cfg(unix)]
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn provider_settings_store_environment_key_without_plaintext_secret() {
        let (directory, path) = temporary_settings_path("provider-env");
        super::save_provider_settings_to(
            &path,
            "cloud",
            "openai",
            "gpt-4o-mini",
            "https://api.openai.com/v1",
            "",
            "DCODE_TEST_KEY",
        )
        .unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["providers"]["cloud"]["api_key_env"], "DCODE_TEST_KEY");
        assert!(saved["providers"]["cloud"].get("api_key").is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn provider_settings_reject_invalid_env_names_and_multiple_credentials() {
        let (directory, path) = temporary_settings_path("provider-invalid");
        assert!(super::save_provider_settings_to(
            &path,
            "cloud",
            "openai",
            "gpt-4o-mini",
            "https://api.openai.com/v1",
            "secret",
            "INVALID NAME",
        )
        .is_err());
        assert!(super::save_provider_settings_to(
            &path,
            "cloud",
            "openai",
            "gpt-4o-mini",
            "https://api.openai.com/v1",
            "secret",
            "DCODE_TEST_KEY",
        )
        .is_err());
        assert!(!path.exists());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn vision_model_on_another_provider_requires_its_own_endpoint() {
        let settings: Settings = serde_json::from_value(json!({
            "vision_model": "vision/vision-model",
            "providers": {
                "main": {"base_url": "https://main.example/v1", "models": ["chat"]},
                "vision": {"models": ["vision-model"]}
            }
        }))
        .unwrap();
        let result = build_config_for(
            PathBuf::from("."),
            settings,
            Overrides {
                model: Some("main/chat".into()),
                ..Overrides::default()
            },
        );
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("requires its own base_url"));
    }
}
