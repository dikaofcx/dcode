use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PROJECT_PROVIDER_FILE: &str = "provider.json";
const MAX_PROVIDER_FILE_BYTES: u64 = 16 * 1024;

/// Explicitly shared, non-secret provider metadata for the current project.
/// Unknown JSON fields are rejected so credentials and unrelated settings cannot
/// be smuggled into the shared file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectProviderSettings {
    pub model: String,
    pub base_url: String,
    pub protocol: String,
    #[serde(default)]
    pub vision_model: Option<String>,
}

impl ProjectProviderSettings {
    pub fn validate(&self) -> Result<()> {
        let model = self.model.trim();
        if model.is_empty()
            || model != self.model
            || model.len() > 512
            || model.chars().any(char::is_control)
        {
            bail!("shared provider model must be non-empty and at most 512 characters");
        }
        if let Some(vision) = &self.vision_model {
            if vision.trim() != vision || vision.len() > 512 || vision.chars().any(char::is_control)
            {
                bail!("shared vision model must be at most 512 characters");
            }
        }

        let protocol = self.protocol.trim().to_ascii_lowercase();
        if !matches!(
            protocol.as_str(),
            "openai" | "anthropic" | "google" | "ollama"
        ) {
            bail!("unsupported shared provider protocol");
        }
        if protocol != self.protocol {
            bail!("shared provider protocol must be lowercase without surrounding spaces");
        }
        let url = self.base_url.trim();
        if url.is_empty()
            || url != self.base_url
            || url.len() > 2048
            || url.chars().any(char::is_whitespace)
            || url.contains('?')
            || url.contains('#')
            || url.contains('\\')
        {
            bail!("shared provider endpoint is invalid or contains query/fragment data");
        }
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| anyhow::anyhow!("shared provider endpoint must be an absolute URL"))?;
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') {
            bail!("shared provider endpoint must not contain URL credentials");
        }
        if !is_valid_authority(authority) {
            bail!("shared provider endpoint must contain a valid host and port");
        }
        let secure = scheme.eq_ignore_ascii_case("https");
        let local_ollama_http = scheme.eq_ignore_ascii_case("http")
            && protocol == "ollama"
            && is_loopback_authority(authority);
        if !secure && !local_ollama_http {
            bail!("shared endpoints must use HTTPS; HTTP is allowed only for loopback Ollama");
        }
        Ok(())
    }
}

fn is_loopback_authority(authority: &str) -> bool {
    let host = if authority.starts_with('[') {
        authority
            .split_once(']')
            .map(|(host, _)| host.trim_start_matches('['))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn is_valid_authority(authority: &str) -> bool {
    let valid_port = |port: &str| port.parse::<u16>().is_ok_and(|value| value > 0);
    if let Some(literal) = authority.strip_prefix('[') {
        let Some((host, suffix)) = literal.split_once(']') else {
            return false;
        };
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        return suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port);
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) => {
            if host.contains(':') || !valid_port(port) {
                return false;
            }
            host
        }
        None => authority,
    };
    !host.is_empty()
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

fn project_provider_path(workspace: &Path, create: bool) -> Result<Option<(PathBuf, PathBuf)>> {
    let root = workspace.canonicalize()?;
    if !root.is_dir() {
        bail!("project workspace is not a directory");
    }
    let directory = root.join(".dcode");
    match std::fs::symlink_metadata(&directory) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("project .dcode directory must not be a symlink")
        }
        Ok(metadata) if !metadata.is_dir() => bail!("project .dcode path is not a directory"),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(&directory)?;
        }
        Err(error) => return Err(error.into()),
    }
    if !directory.canonicalize()?.starts_with(&root) {
        bail!("project .dcode directory escapes the workspace");
    }
    let path = directory.join(PROJECT_PROVIDER_FILE);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("project provider settings file must not be a symlink")
        }
        Ok(metadata) if !metadata.is_file() => {
            bail!("project provider settings path is not a file")
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(Some((root, path)))
}

/// Read and validate explicitly shared provider metadata, if present.
pub fn load_project_provider_settings(workspace: &Path) -> Result<Option<ProjectProviderSettings>> {
    let Some((_root, path)) = project_provider_path(workspace, false)? else {
        return Ok(None);
    };
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if metadata.len() > MAX_PROVIDER_FILE_BYTES {
        bail!("project provider settings exceed the 16 KiB limit");
    }
    let settings: ProjectProviderSettings = serde_json::from_slice(&std::fs::read(path)?)?;
    settings.validate()?;
    Ok(Some(settings))
}

/// Export only model, endpoint, protocol, and optional vision model into the
/// project. API keys and environment-variable references are not accepted.
pub fn save_project_provider_settings(
    workspace: &Path,
    settings: &ProjectProviderSettings,
) -> Result<()> {
    settings.validate()?;
    let Some((_root, path)) = project_provider_path(workspace, true)? else {
        bail!("project provider settings path is unavailable");
    };
    // Do not silently overwrite an existing malformed file or unknown fields.
    if path.exists() {
        let _ = load_project_provider_settings(workspace)?;
    }
    let body = serde_json::to_vec_pretty(settings)?;
    crate::atomic_write_file(&path, &body)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        load_project_provider_settings, save_project_provider_settings, ProjectProviderSettings,
    };
    use std::path::Path;

    fn temp_workspace(label: &str) -> std::path::PathBuf {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dcode_shared_provider_{label}_{id}"));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn example() -> ProjectProviderSettings {
        ProjectProviderSettings {
            model: "gpt-4o-mini".into(),
            base_url: "https://api.example.test/v1".into(),
            protocol: "openai".into(),
            vision_model: Some("vision-small".into()),
        }
    }

    #[test]
    fn export_import_round_trip_contains_only_non_secret_fields() {
        let root = temp_workspace("roundtrip");
        save_project_provider_settings(&root, &example()).unwrap();
        let path = root.join(".dcode/provider.json");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("api_key"));
        assert!(!text.contains("secret"));
        let keys: Vec<_> = serde_json::from_str::<serde_json::Value>(&text)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys, vec!["base_url", "model", "protocol", "vision_model"]);
        assert_eq!(
            load_project_provider_settings(&root).unwrap(),
            Some(example())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_credentials_unknown_fields_and_remote_plain_http() {
        let root = temp_workspace("invalid");
        let path = root.join(".dcode/provider.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"model":"m","base_url":"https://example.test","protocol":"openai","api_key":"must-not-load"}"#,
        )
        .unwrap();
        assert!(load_project_provider_settings(&root).is_err());
        let mut settings = example();
        settings.base_url = "http://provider.example/v1".into();
        assert!(save_project_provider_settings(&root, &settings).is_err());
        settings.base_url = "https://user:pass@example.test/v1".into();
        assert!(save_project_provider_settings(&root, &settings).is_err());
        settings.base_url = "https://example.test/v1?token=secret".into();
        assert!(save_project_provider_settings(&root, &settings).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn permits_only_loopback_http_for_ollama() {
        let root = temp_workspace("ollama");
        let mut settings = example();
        settings.protocol = "ollama".into();
        settings.base_url = "http://localhost:11434".into();
        save_project_provider_settings(&root, &settings).unwrap();
        assert_eq!(
            load_project_provider_settings(&root).unwrap(),
            Some(settings)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_project_metadata_paths() {
        use std::os::unix::fs::symlink;
        let root = temp_workspace("symlink");
        let outside = temp_workspace("outside");
        symlink(&outside, root.join(".dcode")).unwrap();
        assert!(save_project_provider_settings(&root, &example()).is_err());
        assert!(!outside.join("provider.json").exists());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn nonexistent_provider_file_is_absent_not_an_error() {
        let root = temp_workspace("missing");
        assert_eq!(
            load_project_provider_settings(Path::new(&root)).unwrap(),
            None
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
