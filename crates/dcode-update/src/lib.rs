//! Self-update from GitHub releases.
//!
//! The release tarball is verified against its published `.sha256` before any
//! file is replaced. Replacement is a same-directory rename, so a failed
//! download cannot leave a half-written binary.

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_REPO: &str = "dikaofcx/dcode";

#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Serialize)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub url: String,
    pub asset: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InstallReport {
    pub current: String,
    pub installed: String,
    pub binary: String,
    pub daemon: Option<String>,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn target_triple() -> Result<&'static str> {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => Ok("x86_64-unknown-linux-gnu"),
        ("aarch64", "linux") => Ok("aarch64-unknown-linux-gnu"),
        ("x86_64", "macos") => Ok("x86_64-apple-darwin"),
        ("aarch64", "macos") => Ok("aarch64-apple-darwin"),
        (arch, os) => Err(anyhow!("unsupported platform: {arch}-{os}")),
    }
}

fn parse_version(value: &str) -> Vec<u64> {
    value
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| {
            part.split('-')
                .next()
                .unwrap_or("0")
                .parse::<u64>()
                .unwrap_or(0)
        })
        .collect()
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let latest = parse_version(latest);
    let current = parse_version(current);
    for index in 0..latest.len().max(current.len()) {
        let left = latest.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

fn asset_for<'a>(release: &'a Release, triple: &str) -> Option<&'a Asset> {
    release
        .assets
        .iter()
        .find(|asset| asset.name.contains(triple) && asset.name.ends_with(".tar.gz"))
}

fn checksum_for<'a>(release: &'a Release, archive: &str) -> Option<&'a Asset> {
    release
        .assets
        .iter()
        .find(|asset| asset.name == format!("{archive}.sha256"))
}

async fn fetch_release(repo: &str, tag: Option<&str>) -> Result<Release> {
    let url = match tag {
        Some(tag) => format!("https://api.github.com/repos/{repo}/releases/tags/{tag}"),
        None => format!("https://api.github.com/repos/{repo}/releases/latest"),
    };
    let response = reqwest::Client::new()
        .get(url)
        .header("User-Agent", format!("dcode/{}", current_version()))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("contact GitHub releases")?;
    if !response.status().is_success() {
        return Err(anyhow!("GitHub releases: HTTP {}", response.status()));
    }
    response
        .json::<Release>()
        .await
        .context("parse GitHub release")
}

pub async fn check(repo: &str, tag: Option<&str>) -> Result<UpdateStatus> {
    let release = fetch_release(repo, tag).await?;
    let triple = target_triple()?;
    let asset = asset_for(&release, triple).map(|asset| asset.name.clone());
    Ok(UpdateStatus {
        current: current_version().to_string(),
        latest: release.tag_name.clone(),
        available: is_newer(&release.tag_name, current_version()),
        url: release.html_url,
        asset,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn find_file(root: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().and_then(|value| value.to_str()) == Some(name) {
                return Some(path);
            }
        }
    }
    None
}

fn replace_file(source: &Path, target: &Path) -> Result<()> {
    let temp = target.with_extension(format!("dcode-new-{}", std::process::id()));
    std::fs::copy(source, &temp).with_context(|| format!("copy {}", source.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&temp, target).with_context(|| format!("replace {}", target.display()))?;
    Ok(())
}

pub async fn install(repo: &str, tag: Option<&str>, force: bool) -> Result<InstallReport> {
    let release = fetch_release(repo, tag).await?;
    if !force && !is_newer(&release.tag_name, current_version()) {
        return Err(anyhow!(
            "dcode {} is already current (latest {})",
            current_version(),
            release.tag_name
        ));
    }
    let triple = target_triple()?;
    let asset =
        asset_for(&release, triple).ok_or_else(|| anyhow!("no release asset for {triple}"))?;
    let checksum = checksum_for(&release, &asset.name)
        .ok_or_else(|| anyhow!("no checksum asset for {}", asset.name))?;

    let client = reqwest::Client::new();
    let bytes = client
        .get(&asset.browser_download_url)
        .header("User-Agent", format!("dcode/{}", current_version()))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let checksum_text = client
        .get(&checksum.browser_download_url)
        .header("User-Agent", format!("dcode/{}", current_version()))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let expected = checksum_text
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow!("empty checksum file"))?;
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(anyhow!(
            "checksum mismatch: expected {expected}, got {actual}"
        ));
    }

    let stage = std::env::temp_dir().join(format!("dcode-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let archive = stage.join(&asset.name);
    std::fs::write(&archive, &bytes)?;
    let status = Command::new("tar")
        .args([
            "-xzf",
            &archive.to_string_lossy(),
            "-C",
            &stage.to_string_lossy(),
        ])
        .status()
        .context("run tar")?;
    if !status.success() {
        return Err(anyhow!("tar failed with {status}"));
    }

    let new_binary =
        find_file(&stage, "dcode").ok_or_else(|| anyhow!("dcode binary missing in archive"))?;
    let new_daemon = find_file(&stage, "dcode-daemon");
    let version = Command::new(&new_binary)
        .arg("--version")
        .output()
        .context("run downloaded dcode")?;
    let version_text = String::from_utf8_lossy(&version.stdout);
    if !version_text.contains(release.tag_name.trim_start_matches('v')) {
        return Err(anyhow!(
            "downloaded binary version mismatch: {version_text}"
        ));
    }

    let current = std::env::current_exe()?.canonicalize()?;
    let parent = current
        .parent()
        .ok_or_else(|| anyhow!("current binary has no parent"))?;
    replace_file(&new_binary, &current)?;
    let daemon_target = parent.join("dcode-daemon");
    let daemon_installed = if let Some(daemon) = new_daemon {
        let target = daemon_target.canonicalize().unwrap_or(daemon_target);
        replace_file(&daemon, &target)?;
        Some(target.display().to_string())
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&stage);
    Ok(InstallReport {
        current: current_version().to_string(),
        installed: release.tag_name,
        binary: current.display().to_string(),
        daemon: daemon_installed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_handles_prefix_and_patch() {
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
    }

    #[test]
    fn picks_platform_archive_and_checksum() {
        let release = Release {
            tag_name: "v0.2.1".into(),
            html_url: "https://example.test".into(),
            assets: vec![
                Asset {
                    name: "dcode-0.2.1-x86_64-unknown-linux-gnu.tar.gz".into(),
                    browser_download_url: "a".into(),
                },
                Asset {
                    name: "dcode-0.2.1-x86_64-unknown-linux-gnu.tar.gz.sha256".into(),
                    browser_download_url: "b".into(),
                },
            ],
        };
        let archive = asset_for(&release, "x86_64-unknown-linux-gnu").unwrap();
        assert!(archive.name.ends_with(".tar.gz"));
        assert!(checksum_for(&release, &archive.name).is_some());
    }
}
