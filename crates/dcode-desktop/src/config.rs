use anyhow::{anyhow, Result};
use dcode_core::settings::{self, ResolvedModel, Settings};
use dcode_core::Config;
use std::path::{Path, PathBuf};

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

#[cfg(test)]
mod tests {
    use super::{build_config_for, choose_api_key, Overrides};
    use dcode_core::settings::Settings;
    use serde_json::json;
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
