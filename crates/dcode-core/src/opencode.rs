use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A provider definition read from OpenCode's config.
#[derive(Clone, Debug, Default)]
pub struct ProviderInfo {
    pub base_url: String,
    pub api_key: String,
    /// alias -> actual model id
    pub aliases: BTreeMap<String, String>,
}

/// Models and endpoints read from `~/.config/opencode/opencode.json`.
#[derive(Clone, Debug, Default)]
pub struct OpenCode {
    pub source: PathBuf,
    pub default_provider: String,
    pub default_model: String,
    pub providers: BTreeMap<String, ProviderInfo>,
}

impl OpenCode {
    /// Resolve a reference like `9router/cent-ai/deepseek-v4.1-flash` or
    /// `local9router/qwen-coder-3b` into (model id, base url, api key).
    pub fn resolve(&self, reference: &str) -> (String, String, String) {
        if let Some((provider, model)) = reference.split_once('/') {
            if let Some(info) = self.providers.get(provider) {
                let model = info
                    .aliases
                    .get(model)
                    .cloned()
                    .unwrap_or_else(|| model.to_string());
                return (model, info.base_url.clone(), info.api_key.clone());
            }
        }
        if let Some(info) = self.providers.get(&self.default_provider) {
            return (
                reference.to_string(),
                info.base_url.clone(),
                info.api_key.clone(),
            );
        }
        (reference.to_string(), String::new(), String::new())
    }

    pub fn all_models(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (provider, info) in &self.providers {
            for alias in info.aliases.keys() {
                out.push(format!("{provider}/{alias}"));
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Load OpenCode config. Returns `None` when no config file exists.
pub fn load() -> Result<Option<OpenCode>> {
    let path = config_path();
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path)?;
    let root: Value = serde_json::from_str(&text)?;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));

    let mut result = OpenCode {
        source: path.clone(),
        ..OpenCode::default()
    };

    // Custom providers live under `providers`, with settings that may use
    // `{file:...}` references for the API key.
    if let Some(custom) = root.get("providers").and_then(Value::as_object) {
        for (name, def) in custom {
            let settings = def.get("settings").unwrap_or(&Value::Null);
            let info = ProviderInfo {
                base_url: json_str(settings, "baseURL")
                    .unwrap_or_default()
                    .to_string(),
                api_key: resolve_secret(json_str(settings, "apiKey").unwrap_or_default(), dir),
                aliases: model_aliases(def.get("models"), true),
            };
            result.providers.insert(name.clone(), info);
        }
    }

    // Main providers live under `provider`; each may carry 500+ model ids.
    if let Some(providers) = root.get("provider").and_then(Value::as_object) {
        for (name, def) in providers {
            let options = def.get("options").unwrap_or(&Value::Null);
            let info = ProviderInfo {
                base_url: json_str(options, "baseURL")
                    .or_else(|| json_str(options, "base_url"))
                    .unwrap_or_default()
                    .to_string(),
                api_key: resolve_secret(
                    json_str(options, "apiKey")
                        .or_else(|| json_str(options, "api_key"))
                        .unwrap_or_default(),
                    dir,
                ),
                aliases: model_aliases(def.get("models"), false),
            };
            result.providers.insert(name.clone(), info);
        }
    }

    if let Some(reference) = root.get("model").and_then(Value::as_str) {
        if let Some((provider, model)) = reference.split_once('/') {
            result.default_provider = provider.to_string();
            result.default_model = model.to_string();
        } else {
            result.default_model = reference.to_string();
        }
    }
    Ok(Some(result))
}

fn config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let p = Path::new(&xdg).join("opencode").join("opencode.json");
        if p.exists() {
            return p;
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return Path::new(&home)
            .join(".config")
            .join("opencode")
            .join("opencode.json");
    }
    PathBuf::from(".config/opencode/opencode.json")
}

fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn resolve_secret(raw: &str, dir: &Path) -> String {
    if let Some(name) = raw.strip_prefix("{file:").and_then(|s| s.strip_suffix('}')) {
        return std::fs::read_to_string(dir.join(name))
            .unwrap_or_default()
            .trim()
            .to_string();
    }
    raw.to_string()
}

fn model_aliases(value: Option<&Value>, use_model_id: bool) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(models) = value.and_then(Value::as_object) else {
        return out;
    };
    for (alias, def) in models {
        let id = if use_model_id {
            json_str(def, "modelID").unwrap_or(alias.as_str())
        } else {
            alias.as_str()
        };
        out.insert(alias.clone(), id.to_string());
    }
    out
}

pub fn describe(config: &OpenCode) -> Result<String> {
    Ok(format!(
        "source: {}\ndefault: {}/{}\nproviders: {}\nmodels: {}",
        config.source.display(),
        config.default_provider,
        config.default_model,
        config.providers.len(),
        config.all_models().len()
    ))
}

pub fn require(config: Option<OpenCode>) -> Result<OpenCode> {
    config.ok_or_else(|| anyhow!("no OpenCode config found at ~/.config/opencode/opencode.json"))
}
