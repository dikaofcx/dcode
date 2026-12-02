//! Self-update from GitHub releases.
//!
//! The release tarball is verified against its published `.sha256` before any
//! file is replaced. Replacement is a same-directory rename, so a failed
//! download cannot leave a half-written binary.

use anyhow::{anyhow, Context, Result};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use tar::Archive;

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

impl UpdateStatus {
    pub fn has_newer_release(&self) -> bool {
        is_newer(&self.latest, &self.current)
    }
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
    target_triple_for(std::env::consts::ARCH, std::env::consts::OS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateMethod {
    ReleaseAsset(&'static str),
    AndroidSource,
}

fn update_method_for(arch: &str, os: &str) -> Result<UpdateMethod> {
    let method = match (arch, os) {
        ("x86_64", "linux") => UpdateMethod::ReleaseAsset("x86_64-unknown-linux-gnu"),
        ("aarch64", "linux") => UpdateMethod::ReleaseAsset("aarch64-unknown-linux-gnu"),
        ("x86_64", "macos") => UpdateMethod::ReleaseAsset("x86_64-apple-darwin"),
        ("aarch64", "macos") => UpdateMethod::ReleaseAsset("aarch64-apple-darwin"),
        ("x86_64", "windows") => UpdateMethod::ReleaseAsset("x86_64-pc-windows-msvc"),
        ("aarch64", "windows") => UpdateMethod::ReleaseAsset("aarch64-pc-windows-msvc"),
        (_, "android") => UpdateMethod::AndroidSource,
        (arch, os) => return Err(anyhow!("unsupported platform: {arch}-{os}")),
    };
    Ok(method)
}

/// True when this executable must be rebuilt from the Android/Termux source checkout.
pub fn uses_android_source_update() -> bool {
    matches!(
        update_method_for(std::env::consts::ARCH, std::env::consts::OS),
        Ok(UpdateMethod::AndroidSource)
    )
}

fn target_triple_for(arch: &str, os: &str) -> Result<&'static str> {
    match update_method_for(arch, os)? {
        UpdateMethod::ReleaseAsset(triple) => Ok(triple),
        UpdateMethod::AndroidSource => Err(anyhow!(
            "Android/Termux uses the source-rebuild update route; no Android or Linux release asset is selected. Run `dcode update` from a clean Dcode source checkout, or update once with `git pull --ff-only` followed by `./packaging/install.sh`."
        )),
    }
}

/// Release binaries carry `.exe` on Windows; the installed daemon path must match.
fn binary_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedVersion {
    core: [u64; 3],
    prerelease: Option<Vec<VersionIdentifier>>,
}

#[derive(Debug, PartialEq, Eq)]
enum VersionIdentifier {
    Numeric(String),
    Text(String),
}

fn valid_identifiers(value: &str, reject_numeric_leading_zero: bool) -> bool {
    !value.is_empty()
        && value.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
                && !(reject_numeric_leading_zero
                    && part.len() > 1
                    && part.starts_with('0')
                    && part.chars().all(|character| character.is_ascii_digit()))
        })
}

fn parse_version(value: &str) -> Option<ParsedVersion> {
    let value = value.trim();
    let value = value
        .strip_prefix('v')
        .or_else(|| value.strip_prefix('V'))
        .unwrap_or(value);
    let (without_build, build) = value
        .split_once('+')
        .map(|(version, metadata)| (version, Some(metadata)))
        .unwrap_or((value, None));
    if build.is_some_and(|metadata| !valid_identifiers(metadata, false)) {
        return None;
    }

    let (core, prerelease) = without_build
        .split_once('-')
        .map(|(version, prerelease)| (version, Some(prerelease)))
        .unwrap_or((without_build, None));
    let mut components = core.split('.');
    let mut parsed_core = [0; 3];
    for component in &mut parsed_core {
        let value = components.next()?;
        if value.is_empty()
            || !value.chars().all(|character| character.is_ascii_digit())
            || (value.len() > 1 && value.starts_with('0'))
        {
            return None;
        }
        *component = value.parse().ok()?;
    }
    if components.next().is_some() {
        return None;
    }

    let prerelease = match prerelease {
        None => None,
        Some(value) if valid_identifiers(value, true) => Some(
            value
                .split('.')
                .map(|identifier| {
                    if identifier
                        .chars()
                        .all(|character| character.is_ascii_digit())
                    {
                        VersionIdentifier::Numeric(identifier.to_string())
                    } else {
                        VersionIdentifier::Text(identifier.to_string())
                    }
                })
                .collect(),
        ),
        Some(_) => return None,
    };

    Some(ParsedVersion {
        core: parsed_core,
        prerelease,
    })
}

/// Clap's default `--version` output is `dcode <version>\n`. Compare the
/// complete version token with the release tag (ignoring only its `v` prefix)
/// so a shorter tag can never match a longer binary version by substring.
fn version_output_matches_tag(output: &str, tag: &str) -> bool {
    let trimmed_tag = tag.trim();
    let expected = trimmed_tag
        .strip_prefix('v')
        .or_else(|| trimmed_tag.strip_prefix('V'))
        .unwrap_or(trimmed_tag);
    if parse_version(expected).is_none() {
        return false;
    }

    let mut lines = output.lines();
    let Some(line) = lines.next() else {
        return false;
    };
    if lines.any(|line| !line.trim().is_empty()) {
        return false;
    }
    let mut fields = line.split_whitespace();
    matches!(
        (fields.next(), fields.next(), fields.next()),
        (Some("dcode"), Some(version), None)
            if parse_version(version).is_some() && version == expected
    )
}

fn version_command_matches_tag(output: &std::process::Output, tag: &str) -> bool {
    output.status.success()
        && version_output_matches_tag(&String::from_utf8_lossy(&output.stdout), tag)
}

fn prerelease_is_newer(
    latest: Option<&[VersionIdentifier]>,
    current: Option<&[VersionIdentifier]>,
) -> bool {
    use std::cmp::Ordering;

    match (latest, current) {
        (None, Some(_)) => true,
        (Some(_), None) | (None, None) => false,
        (Some(latest), Some(current)) => {
            for (left, right) in latest.iter().zip(current) {
                let ordering = match (left, right) {
                    (VersionIdentifier::Numeric(left), VersionIdentifier::Numeric(right)) => {
                        left.len().cmp(&right.len()).then_with(|| left.cmp(right))
                    }
                    (VersionIdentifier::Numeric(_), VersionIdentifier::Text(_)) => Ordering::Less,
                    (VersionIdentifier::Text(_), VersionIdentifier::Numeric(_)) => {
                        Ordering::Greater
                    }
                    (VersionIdentifier::Text(left), VersionIdentifier::Text(right)) => {
                        left.cmp(right)
                    }
                };
                if ordering != Ordering::Equal {
                    return ordering == Ordering::Greater;
                }
            }
            latest.len() > current.len()
        }
    }
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    use std::cmp::Ordering;

    let (Some(latest), Some(current)) = (parse_version(latest), parse_version(current)) else {
        return false;
    };
    match latest.core.cmp(&current.core) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => {
            prerelease_is_newer(latest.prerelease.as_deref(), current.prerelease.as_deref())
        }
    }
}

fn asset_for<'a>(release: &'a Release, triple: &str) -> Option<&'a Asset> {
    // The updater reads tar.gz on every platform (Windows ships one too), so no
    // zip decoder is needed; .zip assets exist for manual downloads only.
    release
        .assets
        .iter()
        .find(|asset| asset.name.contains(triple) && asset.name.ends_with(".tar.gz"))
}

fn asset_for_family<'a>(release: &'a Release, triple: &str) -> Option<&'a Asset> {
    asset_for(release, triple).or_else(|| {
        // A gnu-built Windows binary reports x86_64-pc-windows-gnu at runtime but
        // GitHub may publish only the msvc triple; match arch + OS family instead.
        let mut parts = triple.split('-');
        let arch = parts.next()?;
        let family = parts.nth(1)?;
        release.assets.iter().find(|asset| {
            asset.name.ends_with(".tar.gz")
                && asset.name.contains(arch)
                && asset.name.contains(family)
        })
    })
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
    fetch_release_url(&url).await
}

async fn fetch_release_url(url: &str) -> Result<Release> {
    let mut response = reqwest::Client::new()
        .get(url)
        .header("User-Agent", format!("dcode/{}", current_version()))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("contact GitHub releases")?;
    if !response.status().is_success() {
        let status = response.status();
        let remaining = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let reset = response
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        // Avoid buffering an untrusted error response without limit.
        let chunk = response.chunk().await.ok().flatten().unwrap_or_default();
        let body = String::from_utf8_lossy(&chunk[..chunk.len().min(2048)]);
        return Err(anyhow!(format_github_http_error(
            status.as_u16(),
            status.canonical_reason(),
            remaining.as_deref(),
            reset.as_deref(),
            &body,
        )));
    }
    response
        .json::<Release>()
        .await
        .context("parse GitHub release")
}

fn status_for_release(release: &Release, current: &str, triple: &str) -> UpdateStatus {
    let asset = asset_for_family(release, triple);
    let installable = asset.is_some_and(|archive| checksum_for(release, &archive.name).is_some());
    UpdateStatus {
        current: current.to_owned(),
        latest: release.tag_name.clone(),
        available: is_newer(&release.tag_name, current) && installable,
        url: release.html_url.clone(),
        asset: asset.map(|archive| archive.name.clone()),
    }
}

pub async fn check(repo: &str, tag: Option<&str>) -> Result<UpdateStatus> {
    // Avoid an unnecessary network request on platforms without release assets.
    let triple = target_triple()?;
    let release = fetch_release(repo, tag).await?;
    Ok(status_for_release(&release, current_version(), triple))
}

fn format_github_http_error(
    code: u16,
    reason: Option<&str>,
    rate_remaining: Option<&str>,
    rate_reset: Option<&str>,
    body: &str,
) -> String {
    let mut message = format!(
        "GitHub releases request failed: HTTP {code}{}",
        reason.map(|value| format!(" {value}")).unwrap_or_default()
    );
    if let Some(remaining) = rate_remaining {
        message.push_str(&format!("; x-ratelimit-remaining={remaining}"));
    }
    if let Some(reset) = rate_reset {
        message.push_str(&format!("; x-ratelimit-reset={reset} (Unix timestamp)"));
    }
    let printable: String = body
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect();
    let excerpt = printable.split_whitespace().collect::<Vec<_>>().join(" ");
    if !excerpt.is_empty() {
        message.push_str(&format!(
            "; response body: {}",
            excerpt.chars().take(400).collect::<String>()
        ));
    }
    message.push_str(". The status and response text are reported as received; they do not by themselves identify the cause.");
    message
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn safe_archive_path(path: &Path) -> Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(anyhow!(
                    "unsafe path in release archive: {}",
                    path.display()
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(anyhow!("empty path in release archive"));
    }
    Ok(normalized)
}

fn unpack_release_archive<R: Read>(reader: R, destination: &Path) -> Result<()> {
    let mut archive = Archive::new(GzDecoder::new(reader));
    let entries = archive.entries().context("read release archive")?;
    let mut seen = HashSet::new();
    for entry in entries {
        let mut entry = entry.context("read release archive entry")?;
        let path = entry
            .path()
            .context("read path from release archive")?
            .into_owned();
        let normalized = safe_archive_path(&path)?;
        if !seen.insert(normalized.clone()) {
            return Err(anyhow!(
                "duplicate path in release archive: {}",
                normalized.display()
            ));
        }

        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            return Err(anyhow!(
                "unsupported link or special entry in release archive: {}",
                normalized.display()
            ));
        }
        if !entry
            .unpack_in(destination)
            .with_context(|| format!("extract {} from release archive", normalized.display()))?
        {
            return Err(anyhow!(
                "refused to extract unsafe path from release archive: {}",
                normalized.display()
            ));
        }
    }
    Ok(())
}

fn find_file(root: &Path, name: &str) -> Result<Option<PathBuf>> {
    let mut stack = vec![root.to_path_buf()];
    let mut found = None;
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir)
            .with_context(|| format!("read staged directory {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_symlink() {
                return Err(anyhow!(
                    "unexpected symlink in staged update: {}",
                    path.display()
                ));
            } else if file_type.is_file() && entry.file_name().to_str() == Some(name) {
                if found.replace(path).is_some() {
                    return Err(anyhow!("multiple {name} files in release archive"));
                }
            } else if !file_type.is_file() {
                return Err(anyhow!(
                    "unexpected special file in staged update: {}",
                    path.display()
                ));
            }
        }
    }
    Ok(found)
}

static STAGING_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn stage_copy(source: &Path, target: &Path) -> Result<PathBuf> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .ok_or_else(|| anyhow!("target has no file name: {}", target.display()))?;
    let mut input =
        std::fs::File::open(source).with_context(|| format!("open {}", source.display()))?;
    let (temp, mut output) = loop {
        let sequence = STAGING_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(".dcode-new-{}-{sequence}", std::process::id()));
        let candidate = parent.join(temp_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("create staging file beside {}", target.display()))
            }
        }
    };
    if let Err(error) = std::io::copy(&mut input, &mut output) {
        let _ = std::fs::remove_file(&temp);
        return Err(error).with_context(|| format!("copy {}", source.display()));
    }
    if let Err(error) = output.flush() {
        let _ = std::fs::remove_file(&temp);
        return Err(error).context("flush staged update");
    }
    drop(output);
    Ok(temp)
}

fn replace_file(source: &Path, target: &Path) -> Result<()> {
    let temp = stage_copy(source, target)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
        {
            let _ = std::fs::remove_file(&temp);
            return Err(error).context("set staged binary permissions");
        }
    }
    if let Err(error) = std::fs::rename(&temp, target) {
        let _ = std::fs::remove_file(&temp);
        return Err(error).with_context(|| format!("replace {}", target.display()));
    }
    Ok(())
}

fn unused_backup_path(
    target: &Path,
    index: usize,
    reserved: &mut HashSet<PathBuf>,
) -> Result<PathBuf> {
    let mut suffix = index;
    loop {
        let candidate =
            target.with_extension(format!("dcode-backup-{}-{suffix}", std::process::id()));
        if !reserved.contains(&candidate) {
            match std::fs::symlink_metadata(&candidate) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    reserved.insert(candidate.clone());
                    return Ok(candidate);
                }
                Ok(_) => {}
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("inspect backup path {}", candidate.display()))
                }
            }
        }
        suffix = suffix
            .checked_add(1)
            .ok_or_else(|| anyhow!("no unused backup path for {}", target.display()))?;
    }
}

/// Prepare every replacement before touching installed files, then commit both
/// paths as one best-effort transaction. Backups remain available until every
/// staged binary has been moved into place.
fn replace_files_transactionally(files: &[(&Path, &Path)]) -> Result<()> {
    replace_files_transactionally_with(files, |from: &Path, to: &Path| std::fs::rename(from, to))
}

fn replace_files_transactionally_with<F>(files: &[(&Path, &Path)], mut rename: F) -> Result<()>
where
    F: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let mut staged = Vec::new();
    for (source, target) in files {
        let temp = match stage_copy(source, target) {
            Ok(temp) => temp,
            Err(error) => {
                for path in &staged {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error);
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(error) =
                std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
            {
                let _ = std::fs::remove_file(&temp);
                for path in &staged {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error).context("set staged binary permissions");
            }
        }
        staged.push(temp);
    }

    let mut reserved_backups = HashSet::new();
    let mut backups = Vec::with_capacity(files.len());
    for (index, (_, target)) in files.iter().enumerate() {
        match unused_backup_path(target, index, &mut reserved_backups) {
            Ok(backup) => backups.push(backup),
            Err(error) => {
                for path in &staged {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error);
            }
        }
    }
    let mut backed_up = 0usize;
    for ((_, target), backup) in files.iter().zip(&backups) {
        if target.exists() {
            if let Err(error) = rename(target, backup) {
                for index in (0..backed_up).rev() {
                    let _ = rename(&backups[index], files[index].1);
                }
                for path in &staged {
                    let _ = std::fs::remove_file(path);
                }
                return Err(error).with_context(|| format!("backup {}", target.display()));
            }
        }
        backed_up += 1;
    }

    for (index, ((_, target), temp)) in files.iter().zip(&staged).enumerate() {
        if let Err(error) = rename(temp, target) {
            // Remove any newly installed versions before restoring all originals.
            for (_, installed_target) in files.iter().take(index) {
                let _ = std::fs::remove_file(installed_target);
            }
            let mut rollback_error = None;
            for backup_index in (0..backed_up).rev() {
                if files[backup_index].1.exists() {
                    let _ = std::fs::remove_file(files[backup_index].1);
                }
                if backups[backup_index].exists() {
                    if let Err(rollback) = rename(&backups[backup_index], files[backup_index].1) {
                        rollback_error = Some(rollback);
                    }
                }
            }
            for path in staged.iter().skip(index) {
                let _ = std::fs::remove_file(path);
            }
            let failure = anyhow!("install {}: {error}", target.display());
            return match rollback_error {
                Some(rollback) => Err(failure.context(format!("rollback also failed: {rollback}"))),
                None => Err(failure),
            };
        }
    }
    for backup in backups {
        let _ = std::fs::remove_file(backup);
    }
    Ok(())
}

fn source_checkout_root() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("DCODE_SOURCE_DIR") {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("could not locate the source checkout used to build this Dcode CLI"))
}

fn run_git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("run git for the Termux source update")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(anyhow!("git {} failed: {}", args.join(" "), stderr));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn remote_matches_repo(remote: &str, repo: &str) -> bool {
    let repo = repo.trim_matches('/');
    [
        format!("https://github.com/{repo}"),
        format!("https://github.com/{repo}.git"),
        format!("git@github.com:{repo}"),
        format!("git@github.com:{repo}.git"),
        format!("ssh://git@github.com/{repo}"),
        format!("ssh://git@github.com/{repo}.git"),
    ]
    .iter()
    .any(|expected| remote.trim_end_matches('/').eq_ignore_ascii_case(expected))
}

/// Fast-forward and rebuild a Termux install from its verified source checkout.
/// No Android or Linux release binary is downloaded or installed on this route.
pub fn install_from_source_checkout(repo: &str) -> Result<InstallReport> {
    let root = source_checkout_root()
        .context("Termux/Android uses a source rebuild; set DCODE_SOURCE_DIR to the checkout if it moved")?
        .canonicalize()
        .context("Dcode source checkout is unavailable; from the checkout run `git pull --ff-only` then `./packaging/install.sh`")?;
    if !root.join("packaging/install.sh").is_file() {
        return Err(anyhow!(
            "Dcode source checkout is missing packaging/install.sh; update once from a checkout with `git pull --ff-only` and `./packaging/install.sh`"
        ));
    }
    let git_root = run_git(&root, &["rev-parse", "--show-toplevel"])
        .context("Termux source update requires a Git checkout")?;
    if Path::new(&git_root).canonicalize().ok().as_deref() != Some(root.as_path()) {
        return Err(anyhow!(
            "the selected Dcode source directory is not the Git repository root"
        ));
    }
    let remote = run_git(&root, &["remote", "get-url", "origin"])
        .context("Dcode source checkout has no origin remote")?;
    if !remote_matches_repo(&remote, repo) {
        return Err(anyhow!(
            "refusing to update a source checkout whose origin is not https://github.com/{repo}"
        ));
    }
    let changes = run_git(
        &root,
        &["status", "--porcelain", "--untracked-files=normal"],
    )?;
    if !changes.is_empty() {
        return Err(anyhow!(
            "Dcode source checkout has local or untracked changes; commit or move them before `dcode update` so the source rebuild does not overwrite your work"
        ));
    }
    let upstream = run_git(
        &root,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .context(
        "Dcode source branch has no upstream; configure its intended upstream before updating",
    )?;
    if upstream.is_empty() {
        return Err(anyhow!(
            "Dcode source branch has no upstream; configure its intended upstream before updating"
        ));
    }

    let current_exe = std::env::current_exe().context("locate installed Dcode executable")?;
    let pull = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["pull", "--ff-only"])
        .status()
        .context("fast-forward the Dcode source checkout")?;
    if !pull.success() {
        return Err(anyhow!(
            "git pull --ff-only did not complete; no source rebuild was installed"
        ));
    }
    let install = Command::new("bash")
        .arg("packaging/install.sh")
        .current_dir(&root)
        .status()
        .context("run the supported Termux source installer")?;
    if !install.success() {
        return Err(anyhow!("source rebuild or installation failed; rerun `./packaging/install.sh` from the Dcode checkout after resolving the reported build error"));
    }
    let installed = Command::new(&current_exe)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|output| !output.is_empty())
        .unwrap_or_else(|| "source rebuild completed".to_string());
    let daemon = current_exe
        .parent()
        .map(|parent| parent.join(binary_name("dcode-daemon")))
        .filter(|path| path.is_file())
        .map(|path| path.display().to_string());
    Ok(InstallReport {
        current: current_version().to_string(),
        installed,
        binary: current_exe.display().to_string(),
        daemon,
    })
}

pub async fn install(repo: &str, tag: Option<&str>, force: bool) -> Result<InstallReport> {
    if uses_android_source_update() {
        if tag.is_some() {
            return Err(anyhow!("Termux source updates follow the checkout's configured branch; select a source branch/tag manually before running `dcode update`"));
        }
        return install_from_source_checkout(repo);
    }
    let triple = target_triple()?;
    let release = fetch_release(repo, tag).await?;
    if !force && !is_newer(&release.tag_name, current_version()) {
        return Err(anyhow!(
            "dcode {} is already current (latest {})",
            current_version(),
            release.tag_name
        ));
    }
    let asset = asset_for_family(&release, triple)
        .ok_or_else(|| anyhow!("no release asset for {triple}"))?;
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

    let stage = tempfile::Builder::new()
        .prefix("dcode-update-")
        .tempdir()
        .context("create private update staging directory")?;
    let stage_path = stage.path();
    unpack_release_archive(bytes.as_ref(), stage_path)?;

    let new_binary = find_file(stage_path, "dcode")?
        .or_else(|| find_file(stage_path, "dcode.exe").ok().flatten())
        .ok_or_else(|| anyhow!("dcode binary missing in archive"))?;
    let new_daemon = find_file(stage_path, "dcode-daemon")?
        .or_else(|| find_file(stage_path, "dcode-daemon.exe").ok().flatten());
    let version = Command::new(&new_binary)
        .arg("--version")
        .output()
        .context("run downloaded dcode")?;
    let version_text = String::from_utf8_lossy(&version.stdout);
    if !version_command_matches_tag(&version, &release.tag_name) {
        return Err(anyhow!(
            "downloaded binary version mismatch: {version_text}"
        ));
    }

    let current = std::env::current_exe()?.canonicalize()?;
    let parent = current
        .parent()
        .ok_or_else(|| anyhow!("current binary has no parent"))?;
    let daemon_target = parent.join(binary_name("dcode-daemon"));
    let daemon_installed = if let Some(daemon) = new_daemon {
        let target = daemon_target.canonicalize().unwrap_or(daemon_target);
        replace_files_transactionally(&[(&new_binary, &current), (&daemon, &target)])?;
        Some(target.display().to_string())
    } else {
        replace_file(&new_binary, &current)?;
        None
    };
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
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Cursor;

    #[test]
    fn android_target_selects_source_rebuild_and_never_selects_linux_release_asset() {
        assert!(matches!(
            update_method_for("aarch64", "android"),
            Ok(UpdateMethod::AndroidSource)
        ));
        let error = target_triple_for("aarch64", "android")
            .unwrap_err()
            .to_string();
        assert!(error.contains("source-rebuild update route"));
        assert!(error.contains("./packaging/install.sh"));
        assert!(error.contains("no Android or Linux release asset is selected"));
        assert!(!error.contains("aarch64-unknown-linux-gnu"));
        assert!(matches!(
            update_method_for("arm", "android"),
            Ok(UpdateMethod::AndroidSource)
        ));
        assert!(matches!(
            update_method_for("aarch64", "linux"),
            Ok(UpdateMethod::ReleaseAsset("aarch64-unknown-linux-gnu"))
        ));
        assert!(target_triple_for("aarch64", "linux").is_ok());
    }

    #[test]
    fn source_update_accepts_only_the_expected_github_origin() {
        assert!(remote_matches_repo(
            "https://github.com/dikaofcx/dcode.git",
            DEFAULT_REPO
        ));
        assert!(remote_matches_repo(
            "git@github.com:dikaofcx/dcode.git",
            DEFAULT_REPO
        ));
        assert!(!remote_matches_repo(
            "https://example.com/dikaofcx/dcode.git",
            DEFAULT_REPO
        ));
        assert!(!remote_matches_repo(
            "https://github.com/someone-else/dcode.git",
            DEFAULT_REPO
        ));
    }

    #[test]
    fn github_http_error_reports_observed_details_without_asserting_a_cause() {
        let message = format_github_http_error(
            403,
            Some("Forbidden"),
            Some("0"),
            Some("1790000000"),
            r#"{"message":"API rate limit exceeded"}"#,
        );
        assert!(message.contains("HTTP 403 Forbidden"));
        assert!(message.contains("x-ratelimit-remaining=0"));
        assert!(message.contains("x-ratelimit-reset=1790000000"));
        assert!(message.contains("API rate limit exceeded"));
        assert!(message.contains("do not by themselves identify the cause"));
        let no_evidence = format_github_http_error(403, Some("Forbidden"), None, None, "");
        assert!(!no_evidence.contains("rate limit"));
    }

    #[tokio::test]
    async fn github_403_response_exposes_available_diagnostic_headers_and_body() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).unwrap();
            let body = r#"{"message":"API rate limit exceeded"}"#;
            write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: 1790000000\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let error = fetch_release_url(&format!("http://{address}/releases/latest"))
            .await
            .unwrap_err()
            .to_string();
        server.join().unwrap();
        assert!(error.contains("HTTP 403 Forbidden"));
        assert!(error.contains("x-ratelimit-remaining=0"));
        assert!(error.contains("x-ratelimit-reset=1790000000"));
        assert!(error.contains("API rate limit exceeded"));
    }

    #[test]
    fn updater_matches_targets_published_by_the_release_workflow() {
        assert_eq!(
            target_triple_for("x86_64", "linux").unwrap(),
            "x86_64-unknown-linux-gnu"
        );
        for (arch, os, triple) in [
            ("aarch64", "linux", "aarch64-unknown-linux-gnu"),
            ("x86_64", "macos", "x86_64-apple-darwin"),
            ("aarch64", "macos", "aarch64-apple-darwin"),
            ("x86_64", "windows", "x86_64-pc-windows-msvc"),
            ("aarch64", "windows", "aarch64-pc-windows-msvc"),
        ] {
            assert_eq!(target_triple_for(arch, os).unwrap(), triple);
        }
        assert!(target_triple_for("mips", "linux").is_err());
    }

    fn gzip_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (path, contents) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, *contents)
                .expect("append test archive entry");
        }
        builder
            .into_inner()
            .expect("finish test tar archive")
            .finish()
            .expect("finish test gzip archive")
    }

    fn gzip_archive_with_raw_paths(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (path, contents) in entries {
            let path_bytes = path.as_bytes();
            assert!(
                path_bytes.len() <= 100,
                "test path must fit in a TAR header"
            );
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.as_mut_bytes()[..path_bytes.len()].copy_from_slice(path_bytes);
            header.set_cksum();
            builder
                .append(&header, *contents)
                .expect("append raw test archive entry");
        }
        builder
            .into_inner()
            .expect("finish test tar archive")
            .finish()
            .expect("finish test gzip archive")
    }

    fn gzip_link(name: &str, target: &str, kind: tar::EntryType) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name(target).expect("set link target");
        header.set_cksum();
        builder
            .append_data(&mut header, name, std::io::empty())
            .expect("append test link entry");
        builder
            .into_inner()
            .expect("finish test tar archive")
            .finish()
            .expect("finish test gzip archive")
    }

    #[test]
    fn failed_second_binary_rename_restores_both_originals() {
        let temp = tempfile::tempdir().unwrap();
        let old_binary = temp.path().join("dcode");
        let old_daemon = temp.path().join("dcode-daemon");
        let new_binary = temp.path().join("new-dcode");
        let new_daemon = temp.path().join("new-daemon");
        std::fs::write(&old_binary, b"old dcode").unwrap();
        std::fs::write(&old_daemon, b"old daemon").unwrap();
        std::fs::write(&new_binary, b"new dcode").unwrap();
        std::fs::write(&new_daemon, b"new daemon").unwrap();

        let mut calls = 0;
        let result = replace_files_transactionally_with(
            &[(&new_binary, &old_binary), (&new_daemon, &old_daemon)],
            |from, to| {
                calls += 1;
                if calls == 4 {
                    return Err(std::io::Error::other(
                        "injected second install rename failure",
                    ));
                }
                std::fs::rename(from, to)
            },
        );

        assert!(result.is_err());
        assert_eq!(std::fs::read(old_binary).unwrap(), b"old dcode");
        assert_eq!(std::fs::read(old_daemon).unwrap(), b"old daemon");
    }

    #[test]
    fn staging_copy_failure_leaves_both_originals_untouched() {
        let temp = tempfile::tempdir().unwrap();
        let old_binary = temp.path().join("dcode");
        let old_daemon = temp.path().join("dcode-daemon");
        let new_binary = temp.path().join("new-dcode");
        let missing_daemon = temp.path().join("missing-daemon");
        std::fs::write(&old_binary, b"old dcode").unwrap();
        std::fs::write(&old_daemon, b"old daemon").unwrap();
        std::fs::write(&new_binary, b"new dcode").unwrap();

        assert!(replace_files_transactionally(&[
            (&new_binary, &old_binary),
            (&missing_daemon, &old_daemon),
        ])
        .is_err());
        assert_eq!(std::fs::read(old_binary).unwrap(), b"old dcode");
        assert_eq!(std::fs::read(old_daemon).unwrap(), b"old daemon");
    }

    #[test]
    fn replace_file_ignores_preexisting_deterministic_temp_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("new-binary");
        let target = temp.path().join("dcode");
        let outside = temp.path().join("outside");
        std::fs::write(&source, b"new binary").unwrap();
        std::fs::write(&target, b"old binary").unwrap();
        std::fs::write(&outside, b"must stay unchanged").unwrap();
        let legacy_temp = target.with_extension(format!("dcode-new-{}", std::process::id()));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &legacy_temp).unwrap();
            replace_file(&source, &target).unwrap();
            assert_eq!(std::fs::read(&outside).unwrap(), b"must stay unchanged");
            assert_eq!(std::fs::read(&legacy_temp).unwrap(), b"must stay unchanged");
            assert_eq!(std::fs::read(&target).unwrap(), b"new binary");
        }

        #[cfg(not(unix))]
        {
            std::fs::write(&legacy_temp, b"preexisting temp").unwrap();
            replace_file(&source, &target).unwrap();
            assert_eq!(std::fs::read(&legacy_temp).unwrap(), b"preexisting temp");
            assert_eq!(std::fs::read(&outside).unwrap(), b"must stay unchanged");
            assert_eq!(std::fs::read(&target).unwrap(), b"new binary");
        }
    }

    #[test]
    fn replace_file_cleans_staging_copy_when_replacement_fails() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("new-binary");
        let target = temp.path().join("dcode");
        std::fs::write(&source, b"new binary").unwrap();
        std::fs::create_dir(&target).unwrap();

        assert!(replace_file(&source, &target).is_err());

        let leftovers = std::fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with("dcode.dcode-new-"))
            .collect::<Vec<_>>();
        assert!(
            leftovers.is_empty(),
            "staging files left behind: {leftovers:?}"
        );
    }

    #[test]
    fn transactional_staging_ignores_preexisting_deterministic_temp_file() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("new-binary");
        let target = temp.path().join("dcode");
        let outside = temp.path().join("outside");
        std::fs::write(&source, b"new binary").unwrap();
        std::fs::write(&target, b"old binary").unwrap();
        std::fs::write(&outside, b"must stay unchanged").unwrap();
        let legacy_temp = target.with_extension(format!("dcode-new-{}-0", std::process::id()));
        std::fs::write(&legacy_temp, b"preexisting temp").unwrap();

        replace_files_transactionally(&[(&source, &target)]).unwrap();

        assert_eq!(std::fs::read(&legacy_temp).unwrap(), b"preexisting temp");
        assert_eq!(std::fs::read(&outside).unwrap(), b"must stay unchanged");
        assert_eq!(std::fs::read(&target).unwrap(), b"new binary");
    }

    #[test]
    fn transactional_replace_preserves_preexisting_backup_file() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("new-binary");
        let target = temp.path().join("dcode");
        let backup = target.with_extension(format!("dcode-backup-{}-0", std::process::id()));
        std::fs::write(&source, b"new binary").unwrap();
        std::fs::write(&target, b"old binary").unwrap();
        std::fs::write(&backup, b"unrelated user data").unwrap();

        replace_files_transactionally(&[(&source, &target)]).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new binary");
        assert_eq!(std::fs::read(&backup).unwrap(), b"unrelated user data");
    }

    #[test]
    fn version_compare_handles_prefix_and_patch() {
        assert!(is_newer("v0.2.1", "0.2.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
    }

    #[test]
    fn version_output_must_exactly_match_release_tag() {
        assert!(version_output_matches_tag("dcode 0.2.1\n", "v0.2.1"));
        assert!(version_output_matches_tag("dcode 0.2.1", "0.2.1"));
        assert!(version_output_matches_tag(
            "dcode 0.2.1-rc.1+build.7\n",
            "v0.2.1-rc.1+build.7"
        ));

        // A substring match accepted this wrong binary for the shorter tag.
        assert!(!version_output_matches_tag("dcode 0.2.18\n", "v0.2.1"));
        assert!(!version_output_matches_tag(
            "dcode 0.2.1-rc.2\n",
            "v0.2.1-rc.1"
        ));
        assert!(!version_output_matches_tag(
            "dcode 0.2.1+build.8\n",
            "v0.2.1+build.7"
        ));
        assert!(!version_output_matches_tag("dcode 0.2.1 extra\n", "v0.2.1"));
        assert!(!version_output_matches_tag("other 0.2.1\n", "v0.2.1"));
        assert!(!version_output_matches_tag(
            "dcode 0.2.1\n0.2.1\n",
            "v0.2.1"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn failed_version_process_cannot_validate_downloaded_binary() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let binary = temp.path().join("dcode");
        std::fs::write(&binary, "#!/bin/sh\nprintf 'dcode 0.2.1\\n'\nexit 17\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let output = Command::new(&binary).arg("--version").output().unwrap();

        assert!(!output.status.success());
        assert!(version_output_matches_tag(
            &String::from_utf8_lossy(&output.stdout),
            "v0.2.1"
        ));
        assert!(!version_command_matches_tag(&output, "v0.2.1"));
    }

    #[test]
    fn version_compare_obeys_prerelease_precedence() {
        assert!(is_newer("v0.3.0", "v0.3.0-rc.1"));
        assert!(!is_newer("v0.3.0-alpha.1", "v0.3.0"));
        assert!(is_newer("v0.3.0-rc.10", "v0.3.0-rc.2"));
        assert!(!is_newer("v0.3.0-rc.2", "v0.3.0-rc.10"));
    }

    #[test]
    fn malformed_version_tags_are_not_treated_as_updates() {
        assert!(!is_newer("v0.invalid.1", "v0.2.0"));
        assert!(!is_newer("v0.03.0", "v0.2.0"));
        assert!(!is_newer("v0.3.0-", "v0.2.0"));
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

    #[test]
    fn newer_release_is_not_available_without_target_archive_or_checksum() {
        let release_without_target = Release {
            tag_name: "v0.4.0".into(),
            html_url: "https://example.test/release".into(),
            assets: vec![],
        };
        let status =
            status_for_release(&release_without_target, "0.3.3", "x86_64-unknown-linux-gnu");
        assert!(status.has_newer_release());
        assert!(!status.available);
        assert!(status.asset.is_none());

        let release_without_checksum = Release {
            tag_name: "v0.4.0".into(),
            html_url: "https://example.test/release".into(),
            assets: vec![Asset {
                name: "dcode-0.4.0-x86_64-unknown-linux-gnu.tar.gz".into(),
                browser_download_url: "https://example.test/archive".into(),
            }],
        };
        let status = status_for_release(
            &release_without_checksum,
            "0.3.3",
            "x86_64-unknown-linux-gnu",
        );
        assert!(status.has_newer_release());
        assert!(!status.available);
        assert!(status.asset.is_some());
    }

    #[test]
    fn extracts_normal_release_files() {
        let archive = gzip_archive(&[
            ("dcode-v1/dcode", b"binary"),
            ("dcode-v1/README.md", b"readme"),
        ]);
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path().join("stage");
        std::fs::create_dir(&stage).unwrap();

        unpack_release_archive(Cursor::new(archive), &stage).unwrap();

        assert_eq!(
            std::fs::read(stage.join("dcode-v1/dcode")).unwrap(),
            b"binary"
        );
        assert_eq!(
            std::fs::read(stage.join("dcode-v1/README.md")).unwrap(),
            b"readme"
        );
    }

    #[test]
    fn rejects_parent_and_absolute_archive_paths_without_writing_outside_stage() {
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path().join("stage");
        std::fs::create_dir(&stage).unwrap();
        let escaped = temp.path().join("escaped");
        let absolute = temp.path().join("absolute-escaped");
        let absolute_entry = absolute.to_str().unwrap();
        let parent_archive = gzip_archive_with_raw_paths(&[("../escaped", b"parent traversal")]);
        let absolute_archive = gzip_archive_with_raw_paths(&[(absolute_entry, b"absolute path")]);

        for archive in [parent_archive, absolute_archive] {
            assert!(unpack_release_archive(Cursor::new(archive), &stage).is_err());
            assert!(!escaped.exists());
            assert!(!absolute.exists());
        }
    }

    #[test]
    fn rejects_symlinks_hardlinks_and_duplicate_paths() {
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path().join("stage");
        std::fs::create_dir(&stage).unwrap();

        let symlink = gzip_link("dcode", "../../outside", tar::EntryType::Symlink);
        let hardlink = gzip_link("dcode", "../../outside", tar::EntryType::Link);
        let duplicate = gzip_archive(&[("root/dcode", b"first"), ("root/dcode", b"second")]);
        for archive in [symlink, hardlink, duplicate] {
            assert!(unpack_release_archive(Cursor::new(archive), &stage).is_err());
            assert!(!stage.join("dcode").exists());
        }
    }

    #[test]
    fn file_search_rejects_duplicate_binaries_and_does_not_follow_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let stage = temp.path().join("stage");
        std::fs::create_dir_all(stage.join("a")).unwrap();
        std::fs::create_dir_all(stage.join("b")).unwrap();
        std::fs::write(stage.join("a/dcode"), b"one").unwrap();
        std::fs::write(stage.join("b/dcode"), b"two").unwrap();
        assert!(find_file(&stage, "dcode").is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = temp.path().join("outside");
            std::fs::create_dir(&outside).unwrap();
            std::fs::write(outside.join("dcode"), b"outside").unwrap();
            std::fs::remove_dir_all(&stage).unwrap();
            std::fs::create_dir(&stage).unwrap();
            symlink(&outside, stage.join("linked")).unwrap();
            assert!(find_file(&stage, "dcode").is_err());
        }
    }
}
