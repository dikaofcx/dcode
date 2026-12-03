//! Crash-safe, per-turn file checkpoints that outlive the process.
//!
//! Each turn stores the *before* image of every file the agent mutates under
//! `.dcode/rewind/<id>/`. `restore` takes a safety checkpoint first, so a
//! rewind is itself undoable with another rewind.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2_000_000;
const MAX_FILES: usize = 64;
const MAX_TOTAL: u64 = 16_000_000;
const KEEP: usize = 40;
const IGNORED: [&str; 8] = [
    ".dcode/rewind",
    ".dcode/sessions",
    ".dcode/checkpoints",
    ".dcode/batches",
    ".dcode/processes",
    ".dcode/worktrees",
    ".dcode/index.json",
    ".dcode/export.md",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub existed: bool,
    #[serde(default)]
    pub blob: Option<String>,
    #[serde(default)]
    pub mode: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub id: String,
    pub created_at: u64,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub files: Vec<Entry>,
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub id: String,
    pub created_at: u64,
    pub prompt: String,
    pub files: usize,
    pub complete: bool,
}

#[derive(Debug, Default)]
pub struct RestoreReport {
    pub id: String,
    pub restored: usize,
    pub removed: usize,
    pub safety: Option<String>,
}

pub struct Turn {
    workspace: PathBuf,
    dir: PathBuf,
    manifest: Manifest,
    bytes: u64,
    saved: bool,
}

fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("rewind storage contains symlink: {}", path.display())
        }
        _ => Ok(()),
    }
}

fn validate_id(id: &str) -> Result<()> {
    let Some((secs, nanos)) = id.split_once('-') else {
        bail!("invalid rewind id")
    };
    if secs.is_empty()
        || !secs.bytes().all(|b| b.is_ascii_digit())
        || nanos.len() != 9
        || !nanos.bytes().all(|b| b.is_ascii_digit())
        || id.matches('-').count() != 1
    {
        bail!("invalid rewind id");
    }
    Ok(())
}

fn valid_blob(blob: &str) -> bool {
    blob.len() == 7
        && blob.as_bytes()[..3].iter().all(|b| b.is_ascii_digit())
        && &blob[3..] == ".bin"
}

fn ensure_checkpoint_dir(workspace: &Path, id: &str) -> Result<PathBuf> {
    validate_id(id)?;
    let dcode = workspace.join(".dcode");
    let rewind = dcode.join("rewind");
    for path in [&dcode, &rewind] {
        reject_symlink(path)?;
        if !path.exists() {
            fs::create_dir(path)?;
        }
        if !fs::symlink_metadata(path)?.is_dir() {
            bail!("rewind storage is not a directory: {}", path.display());
        }
    }
    #[cfg(unix)]
    fs::set_permissions(&rewind, fs::Permissions::from_mode(0o700))?;
    let dir = rewind.join(id);
    reject_symlink(&dir)?;
    if !dir.exists() {
        fs::create_dir(&dir)?;
    }
    if !fs::symlink_metadata(&dir)?.is_dir() {
        bail!("checkpoint is not a directory");
    }
    #[cfg(unix)]
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

impl Turn {
    pub fn new(workspace: &Path, prompt: &str) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let id = format!("{}-{:09}", now.as_secs(), now.subsec_nanos());
        Self {
            workspace: workspace.to_path_buf(),
            dir: workspace.join(".dcode/rewind").join(&id),
            manifest: Manifest {
                version: 1,
                id,
                created_at: now.as_secs(),
                prompt: prompt.chars().take(200).collect(),
                complete: true,
                files: Vec::new(),
            },
            bytes: 0,
            saved: false,
        }
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    pub fn complete(&self) -> bool {
        self.manifest.complete
    }

    /// Record the state of `reference` before a mutation. The first record for
    /// a path wins: later edits in the same turn must not overwrite the image
    /// that a rewind needs.
    pub fn record(&mut self, reference: &str, before: Option<&[u8]>, existed: bool) -> Result<()> {
        if ignored(reference) {
            return Ok(());
        }
        let rel = relative(reference)?;
        if self.manifest.files.iter().any(|entry| {
            relative(&entry.path)
                .map(|stored| stored == rel)
                .unwrap_or(false)
        }) {
            return Ok(());
        }
        let normalized_reference = rel.to_string_lossy().into_owned();
        let oversize = self.manifest.files.len() >= MAX_FILES
            || self.bytes >= MAX_TOTAL
            || existed && before.is_none()
            || before
                .map(|b| b.len() as u64 > MAX_BYTES || self.bytes + b.len() as u64 > MAX_TOTAL)
                .unwrap_or(false);
        let full = self.workspace.join(&rel);
        let symlink = has_symlink_component(&self.workspace, &rel);
        #[cfg(unix)]
        let mode = fs::metadata(&full)
            .ok()
            .map(|metadata| metadata.permissions().mode() & 0o777);
        #[cfg(not(unix))]
        let mode = None;
        let mut entry = Entry {
            path: normalized_reference,
            existed,
            blob: None,
            mode,
        };
        if oversize || symlink {
            self.manifest.complete = false;
            self.manifest.files.push(entry);
            return self.save();
        }
        if let Some(bytes) = before {
            ensure_checkpoint_dir(&self.workspace, &self.manifest.id)
                .with_context(|| format!("create rewind dir {}", self.dir.display()))?;
            let name = format!("{:03}.bin", self.manifest.files.len());
            write_atomic(&self.dir.join(&name), bytes)?;
            self.bytes += bytes.len() as u64;
            entry.blob = Some(name);
        }
        self.manifest.files.push(entry);
        self.save()?;
        prune(&self.workspace);
        Ok(())
    }

    fn save(&mut self) -> Result<()> {
        if self.manifest.files.is_empty() {
            return Ok(());
        }
        ensure_checkpoint_dir(&self.workspace, &self.manifest.id)?;
        let body = serde_json::to_vec_pretty(&self.manifest)?;
        write_atomic(&self.dir.join("manifest.json"), &body)?;
        self.saved = true;
        Ok(())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.save();
    }
}

fn ignored(reference: &str) -> bool {
    let normalized: PathBuf = Path::new(reference)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let path = normalized.to_string_lossy();
    IGNORED.iter().any(|prefix| {
        path == *prefix
            || path.starts_with(&format!("{prefix}/"))
            || path.starts_with(&format!("{prefix}\\"))
    })
}

fn relative(reference: &str) -> Result<PathBuf> {
    let path = Path::new(reference);
    if path.as_os_str().is_empty() || path.is_absolute() {
        bail!("unsafe rewind path: {reference}");
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => normalized.push(name),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("unsafe rewind path: {reference}");
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        bail!("unsafe rewind path: {reference}");
    }
    Ok(normalized)
}

fn has_symlink_component(workspace: &Path, relative: &Path) -> bool {
    let mut path = workspace.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return true;
        };
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return true,
        }
    }
    false
}

fn checked(workspace: &Path, reference: &str) -> Result<PathBuf> {
    let rel = relative(reference)?;
    let mut component = workspace.to_path_buf();
    for part in rel.components() {
        component.push(part.as_os_str());
        reject_symlink(&component)?;
    }
    let full = workspace.join(&rel);
    let root = fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let probe = fs::canonicalize(&full).or_else(|_| {
        full.parent()
            .map(fs::canonicalize)
            .unwrap_or_else(|| Err(std::io::Error::from(std::io::ErrorKind::NotFound)))
    });
    if let Ok(path) = probe {
        if !path.starts_with(&root) {
            bail!("rewind path escapes workspace: {reference}");
        }
    }
    Ok(full)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        write_atomic_with_mode(path, bytes, 0o600)
    }
    #[cfg(not(unix))]
    {
        crate::atomic_write_file(path, bytes).with_context(|| format!("replace {}", path.display()))
    }
}

#[cfg(unix)]
fn write_atomic_with_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    crate::atomic_write_file_with_mode(path, bytes, mode)
        .with_context(|| format!("replace {}", path.display()))
}

fn prune(workspace: &Path) {
    let dir = workspace.join(".dcode/rewind");
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut runs: Vec<(u64, String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let body = fs::read(path.join("manifest.json")).ok()?;
            let manifest: Manifest = serde_json::from_slice(&body).ok()?;
            Some((manifest.created_at, manifest.id, path))
        })
        .collect();
    runs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, path) in runs.into_iter().skip(KEEP) {
        let _ = fs::remove_dir_all(path);
    }
}

fn load(workspace: &Path, id: &str) -> Result<(Manifest, PathBuf)> {
    let id = if id == "latest" {
        list(workspace)?
            .into_iter()
            .find(|summary| summary.complete)
            .map(|s| s.id)
            .context("no complete rewind checkpoints")?
    } else {
        id.to_string()
    };
    validate_id(&id)?;
    let dcode = workspace.join(".dcode");
    let rewind = dcode.join("rewind");
    reject_symlink(&dcode)?;
    reject_symlink(&rewind)?;
    let dir = workspace.join(".dcode/rewind").join(&id);
    reject_symlink(&dir)?;
    if !fs::symlink_metadata(&dir)?.is_dir() {
        bail!("checkpoint is not a directory");
    }
    let manifest_path = dir.join("manifest.json");
    reject_symlink(&manifest_path)?;
    let body =
        fs::read(&manifest_path).with_context(|| format!("rewind checkpoint {id} not found"))?;
    let manifest: Manifest = serde_json::from_slice(&body)?;
    validate_id(&manifest.id)?;
    if manifest.id != id || dir.file_name().and_then(|n| n.to_str()) != Some(manifest.id.as_str()) {
        bail!("rewind manifest id does not match checkpoint directory");
    }
    Ok((manifest, dir))
}

pub fn list(workspace: &Path) -> Result<Vec<Summary>> {
    let dir = workspace.join(".dcode/rewind");
    reject_symlink(&workspace.join(".dcode"))?;
    reject_symlink(&dir)?;
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if validate_id(&id).is_err() {
            continue;
        }
        let Ok((manifest, _)) = load(workspace, &id) else {
            continue;
        };
        out.push(Summary {
            id: manifest.id,
            created_at: manifest.created_at,
            prompt: manifest.prompt,
            files: manifest.files.len(),
            complete: manifest.complete,
        });
    }
    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(out)
}

/// Restore every file in a turn to its state before that turn, after saving a
/// safety checkpoint of the current state.
pub fn restore(workspace: &Path, id: &str) -> Result<RestoreReport> {
    let (manifest, dir) = load(workspace, id)?;
    if !manifest.complete {
        bail!(
            "rewind checkpoint {} is incomplete; refusing partial restore",
            manifest.id
        );
    }
    if manifest.version != 1 || manifest.files.len() > MAX_FILES {
        bail!("unsupported or oversized rewind manifest");
    }
    // Validate every target and checkpoint blob before any restore-side writes.
    let mut validated = Vec::with_capacity(manifest.files.len());
    let mut seen = std::collections::HashSet::new();
    let mut total = 0_u64;
    for entry in &manifest.files {
        if ignored(&entry.path) {
            bail!("checkpoint cannot restore internal state: {}", entry.path);
        }
        let full = checked(workspace, &entry.path)?;
        if !seen.insert(full.clone()) {
            bail!("duplicate rewind target: {}", entry.path);
        }
        reject_symlink(&full)?;
        if entry.existed {
            let blob = entry
                .blob
                .as_deref()
                .context("checkpoint entry has no blob")?;
            if !valid_blob(blob) || blob[..3].parse::<usize>().ok() != Some(validated.len()) {
                bail!("invalid checkpoint blob name: {blob}");
            }
            let path = dir.join(blob);
            reject_symlink(&path)?;
            let len = fs::metadata(&path)?.len();
            total = total.saturating_add(len);
            if len > MAX_BYTES || total > MAX_TOTAL {
                bail!("rewind blob data exceeds limits");
            }
            let bytes = fs::read(&path)
                .with_context(|| format!("read checkpoint blob {}", path.display()))?;
            validated.push((full, Some(bytes)));
        } else {
            if entry.blob.is_some() {
                bail!("nonexistent checkpoint entry unexpectedly has a blob");
            }
            validated.push((full, None));
        }
    }
    let mut safety = Turn::new(workspace, &format!("before rewind {}", manifest.id));
    for (entry, (full, _)) in manifest.files.iter().zip(&validated) {
        let meta = fs::symlink_metadata(full);
        let existed = meta.is_ok();
        let before = if existed && !meta?.file_type().is_symlink() {
            fs::read(full).ok()
        } else {
            None
        };
        safety.record(&entry.path, before.as_deref(), existed)?;
    }
    let safety_id = if safety.complete() && !safety.manifest.files.is_empty() {
        safety.save()?;
        Some(safety.id().to_string())
    } else {
        // An incomplete safety copy would make the rewind irreversible.
        bail!("could not create a complete safety checkpoint; nothing restored");
    };
    let mut report = RestoreReport {
        id: manifest.id.clone(),
        safety: safety_id,
        ..Default::default()
    };
    for (entry, (full, bytes)) in manifest.files.iter().zip(validated) {
        if entry.existed {
            let bytes = bytes.expect("prevalidated existing entry has data");
            #[cfg(unix)]
            {
                // Older manifests lack mode metadata; preserve the current mode rather than
                // silently replacing it with the temporary file's umask-derived mode.
                let mode = entry.mode.or_else(|| {
                    fs::metadata(&full)
                        .ok()
                        .map(|metadata| metadata.permissions().mode() & 0o777)
                });
                if let Some(mode) = mode {
                    write_atomic_with_mode(&full, &bytes, mode)?;
                } else {
                    write_atomic(&full, &bytes)?;
                }
            }
            #[cfg(not(unix))]
            write_atomic(&full, &bytes)?;
            report.restored += 1;
        } else {
            match fs::remove_file(&full) {
                Ok(()) => report.removed += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("remove {}", full.display()))
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch() -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dcode-rewind-{n}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prune_keeps_newest_ids_when_checkpoint_timestamps_tie() {
        let dir = scratch();
        let rewind = dir.join(".dcode/rewind");
        fs::create_dir_all(&rewind).unwrap();
        let created_at = 1_700_000_000;
        let ids: Vec<String> = (0..=KEEP)
            .map(|nanos| format!("{created_at}-{nanos:09}"))
            .collect();
        for id in &ids {
            let checkpoint = rewind.join(id);
            fs::create_dir_all(&checkpoint).unwrap();
            let manifest = Manifest {
                version: 1,
                id: id.clone(),
                created_at,
                prompt: String::new(),
                complete: true,
                files: Vec::new(),
            };
            fs::write(
                checkpoint.join("manifest.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
        }

        prune(&dir);

        assert!(!rewind.join(&ids[0]).exists());
        assert!(ids[1..].iter().all(|id| rewind.join(id).exists()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn restores_old_files_and_deletes_new_ones() {
        let dir = scratch();
        fs::write(dir.join("old.txt"), b"before").unwrap();
        let mut turn = Turn::new(&dir, "edit files");
        turn.record("old.txt", Some(b"before"), true).unwrap();
        turn.record("new.txt", None, false).unwrap();
        fs::write(dir.join("old.txt"), b"after").unwrap();
        fs::write(dir.join("new.txt"), b"created").unwrap();

        let report = restore(&dir, "latest").unwrap();
        assert_eq!(report.restored, 1);
        assert_eq!(report.removed, 1);
        assert_eq!(fs::read(dir.join("old.txt")).unwrap(), b"before");
        assert!(!dir.join("new.txt").exists());
        // The restore itself is undoable.
        assert!(report.safety.is_some());
        let undo = restore(&dir, report.safety.as_deref().unwrap()).unwrap();
        assert_eq!(undo.restored, 2);
        assert_eq!(undo.removed, 0);
        assert_eq!(fs::read(dir.join("old.txt")).unwrap(), b"after");
        assert_eq!(fs::read(dir.join("new.txt")).unwrap(), b"created");
    }

    #[cfg(unix)]
    #[test]
    fn restore_recovers_file_mode_and_safety_rewind_recovers_current_mode() {
        let dir = scratch();
        let path = dir.join("script.sh");
        fs::write(&path, b"before").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let mut turn = Turn::new(&dir, "change script");
        turn.record("script.sh", Some(b"before"), true).unwrap();
        let id = turn.id().to_string();
        drop(turn);

        fs::write(&path, b"after").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let report = restore(&dir, &id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"before");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );

        restore(&dir, report.safety.as_deref().unwrap()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"after");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o755
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn checkpoint_directories_and_before_images_are_private() {
        let dir = scratch();
        let path = dir.join("private.txt");
        fs::write(&path, b"private contents").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut turn = Turn::new(&dir, "private prompt");
        turn.record("private.txt", Some(b"private contents"), true)
            .unwrap();
        let checkpoint = turn.dir.clone();
        let blob = checkpoint.join("000.bin");
        let rewind = dir.join(".dcode/rewind");

        assert_eq!(
            fs::metadata(&rewind).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&checkpoint).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&blob).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(turn);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_record_wins_and_paths_are_confined() {
        let dir = scratch();
        fs::write(dir.join("a.txt"), b"one").unwrap();
        let mut turn = Turn::new(&dir, "");
        turn.record("a.txt", Some(b"one"), true).unwrap();
        turn.record("a.txt", Some(b"two"), true).unwrap();
        turn.record("../escape", None, false).unwrap_err();
        assert_eq!(turn.manifest.files.len(), 1);
        let list = list(&dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].files, 1);
    }

    #[test]
    fn equivalent_relative_paths_share_one_restorable_entry() {
        let dir = scratch();
        let path = dir.join("a.txt");
        fs::write(&path, b"before").unwrap();
        let mut turn = Turn::new(&dir, "same file twice");
        turn.record("./a.txt", Some(b"before"), true).unwrap();
        turn.record("a.txt", Some(b"before"), true).unwrap();
        assert_eq!(turn.manifest.files.len(), 1);
        assert_eq!(turn.manifest.files[0].path, "a.txt");
        let id = turn.id().to_string();
        drop(turn);

        fs::write(&path, b"after").unwrap();
        restore(&dir, &id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"before");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_parent_never_produces_a_complete_checkpoint() {
        use std::os::unix::fs::symlink;

        let dir = scratch();
        let outside = scratch();
        let path = outside.join("file.txt");
        fs::write(&path, b"before").unwrap();
        symlink(&outside, dir.join("linked")).unwrap();

        let mut turn = Turn::new(&dir, "edit through linked parent");
        turn.record("linked/file.txt", Some(b"before"), true)
            .unwrap();
        assert!(!turn.complete());
        let id = turn.id().to_string();
        drop(turn);

        fs::write(&path, b"after").unwrap();
        let error = restore(&dir, &id).unwrap_err();
        assert!(error.to_string().contains("incomplete"));
        assert_eq!(fs::read(&path).unwrap(), b"after");
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn latest_skips_incomplete_turns() {
        let dir = scratch();
        fs::write(dir.join("a.txt"), b"one").unwrap();
        let mut good = Turn::new(&dir, "good");
        good.record("a.txt", Some(b"one"), true).unwrap();
        let good_id = good.id().to_string();
        drop(good);
        fs::write(dir.join("a.txt"), b"two").unwrap();
        let mut bad = Turn::new(&dir, "too big");
        bad.record("a.txt", None, true).unwrap();
        assert!(!bad.complete());
        assert_eq!(list(&dir).unwrap()[0].id, bad.id());
        drop(bad);
        let report = restore(&dir, "latest").unwrap();
        assert_eq!(report.id, good_id);
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"one");
    }

    #[test]
    fn rejects_traversal_blob_before_any_restore_mutation() {
        let dir = scratch();
        fs::write(dir.join("a.txt"), b"changed").unwrap();
        fs::write(dir.join("outside.bin"), b"hostile").unwrap();
        let mut turn = Turn::new(&dir, "test");
        turn.record("a.txt", Some(b"before"), true).unwrap();
        let checkpoint = turn.dir.clone();
        let id = turn.id().to_string();
        drop(turn);
        let manifest_path = checkpoint.join("manifest.json");
        let mut manifest: Manifest =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest.files[0].blob = Some("../outside.bin".into());
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(restore(&dir, &id).is_err());
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"changed");
        assert!(!list(&dir)
            .unwrap()
            .iter()
            .any(|s| s.prompt.contains("before rewind")));
    }

    #[test]
    fn rejects_manifest_id_mismatch_and_non_component_ids() {
        let dir = scratch();
        let mut turn = Turn::new(&dir, "test");
        turn.record("a.txt", None, false).unwrap();
        let id = turn.id().to_string();
        let checkpoint = turn.dir.clone();
        drop(turn);
        let path = checkpoint.join("manifest.json");
        let mut manifest: Manifest = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest.id = "../escape".into();
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(restore(&dir, &id).is_err());
        assert!(restore(&dir, "../escape").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_rewind_directory_and_blob() {
        use std::os::unix::fs::symlink;
        let dir = scratch();
        let outside = scratch();
        symlink(&outside, dir.join(".dcode")).unwrap();
        let mut turn = Turn::new(&dir, "blocked");
        assert!(turn.record("a", Some(b"x"), true).is_err());
        drop(turn);

        let dir = scratch();
        let mut turn = Turn::new(&dir, "test");
        turn.record("a.txt", Some(b"before"), true).unwrap();
        let id = turn.id().to_string();
        let checkpoint = turn.dir.clone();
        drop(turn);
        fs::remove_file(checkpoint.join("000.bin")).unwrap();
        symlink(outside.join("missing"), checkpoint.join("000.bin")).unwrap();
        assert!(restore(&dir, &id).is_err());

        let dir = scratch();
        let outside = scratch();
        fs::create_dir_all(dir.join(".dcode")).unwrap();
        symlink(&outside, dir.join(".dcode/rewind")).unwrap();
        assert!(restore(&dir, "1700000000-000000001").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_target_and_manifest() {
        use std::os::unix::fs::symlink;
        let dir = scratch();
        let outside = scratch();
        let mut turn = Turn::new(&dir, "test");
        turn.record("target", Some(b"safe"), true).unwrap();
        let id = turn.id().to_string();
        let checkpoint = turn.dir.clone();
        drop(turn);
        symlink(outside.join("file"), dir.join("target")).unwrap();
        assert!(restore(&dir, &id).is_err());

        fs::remove_file(dir.join("target")).unwrap();
        fs::write(dir.join("target"), b"unchanged").unwrap();
        let manifest = checkpoint.join("manifest.json");
        let copy = outside.join("manifest-copy");
        fs::copy(&manifest, &copy).unwrap();
        fs::remove_file(&manifest).unwrap();
        symlink(copy, &manifest).unwrap();
        assert!(restore(&dir, &id).is_err());
        assert_eq!(fs::read(dir.join("target")).unwrap(), b"unchanged");
    }
}
