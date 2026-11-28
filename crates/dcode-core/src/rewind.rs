//! Crash-safe, per-turn file checkpoints that outlive the process.
//!
//! Each turn stores the *before* image of every file the agent mutates under
//! `.dcode/rewind/<id>/`. `restore` takes a safety checkpoint first, so a
//! rewind is itself undoable with another rewind.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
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
        if self.manifest.files.iter().any(|e| e.path == reference) {
            return Ok(());
        }
        let oversize = self.manifest.files.len() >= MAX_FILES
            || self.bytes >= MAX_TOTAL
            || existed && before.is_none()
            || before
                .map(|b| b.len() as u64 > MAX_BYTES || self.bytes + b.len() as u64 > MAX_TOTAL)
                .unwrap_or(false);
        let full = self.workspace.join(&rel);
        let symlink = fs::symlink_metadata(&full)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let mut entry = Entry {
            path: reference.to_string(),
            existed,
            blob: None,
        };
        if oversize || symlink {
            self.manifest.complete = false;
            self.manifest.files.push(entry);
            return self.save();
        }
        if let Some(bytes) = before {
            fs::create_dir_all(&self.dir)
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
        fs::create_dir_all(&self.dir)?;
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
    let path = reference.trim_start_matches("./");
    IGNORED.iter().any(|prefix| {
        path == *prefix
            || path.starts_with(&format!("{prefix}/"))
            || path.starts_with(&format!("{prefix}\\"))
    })
}

fn relative(reference: &str) -> Result<PathBuf> {
    let path = Path::new(reference);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        bail!("unsafe rewind path: {reference}");
    }
    Ok(path.to_path_buf())
}

fn checked(workspace: &Path, reference: &str) -> Result<PathBuf> {
    let rel = relative(reference)?;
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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    if let Err(error) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("replace {}", path.display()));
    }
    Ok(())
}

fn prune(workspace: &Path) {
    let dir = workspace.join(".dcode/rewind");
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut runs: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let body = fs::read(path.join("manifest.json")).ok()?;
            let manifest: Manifest = serde_json::from_slice(&body).ok()?;
            Some((manifest.created_at, path))
        })
        .collect();
    runs.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in runs.into_iter().skip(KEEP) {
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
        relative(id)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| String::new())
    };
    if id.is_empty() {
        bail!("invalid rewind id");
    }
    let dir = workspace.join(".dcode/rewind").join(&id);
    let body = fs::read(dir.join("manifest.json"))
        .with_context(|| format!("rewind checkpoint {id} not found"))?;
    let manifest: Manifest = serde_json::from_slice(&body)?;
    Ok((manifest, dir))
}

pub fn list(workspace: &Path) -> Result<Vec<Summary>> {
    let dir = workspace.join(".dcode/rewind");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let body = match fs::read(entry.path().join("manifest.json")) {
            Ok(body) => body,
            Err(_) => continue,
        };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&body) else {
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
    let mut safety = Turn::new(workspace, &format!("before rewind {}", manifest.id));
    for entry in &manifest.files {
        let full = checked(workspace, &entry.path)?;
        let meta = fs::symlink_metadata(&full);
        let existed = meta.is_ok();
        let before = if existed && !meta?.file_type().is_symlink() {
            fs::read(&full).ok()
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
    for entry in &manifest.files {
        let full = checked(workspace, &entry.path)?;
        if entry.existed {
            let blob = entry
                .blob
                .as_deref()
                .context("checkpoint entry has no blob")?;
            let bytes = fs::read(dir.join(blob))?;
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
}
