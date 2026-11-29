//! Incremental workspace index for term search.
//!
//! The index stores per-file term counts and reuses entries when size and mtime
//! are unchanged. Search reads only the top files for snippets.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const VERSION: u32 = 1;
const MAX_TERMS: usize = 2_000;
const MAX_FILE: u64 = 512_000;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub terms: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct IndexFile {
    version: u32,
    files: Vec<FileEntry>,
}

#[derive(Debug, Serialize)]
pub struct IndexStats {
    pub files: usize,
    pub updated: usize,
    pub reused: usize,
    pub removed: usize,
    pub terms: usize,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub score: usize,
    pub path: String,
    pub snippet: String,
}

pub struct WorkspaceIndex {
    root: PathBuf,
    data: IndexFile,
}

fn index_path(root: &Path) -> PathBuf {
    root.join(".dcode").join("index.json")
}

fn lock_path(root: &Path) -> PathBuf {
    root.join(".dcode").join("index.lock")
}

fn lock_index(root: &Path) -> Result<File> {
    let path = index_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path(root))
        .context("open index lock")?;
    lock.lock().context("lock workspace index")?;
    Ok(lock)
}

fn load_data(root: &Path) -> Result<Option<IndexFile>> {
    let path = index_path(root);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    let data: IndexFile = serde_json::from_str(&text).context("parse index")?;
    if data.version != VERSION {
        return Ok(None);
    }
    Ok(Some(data))
}

fn mtime(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn safe_indexed_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative_path = Path::new(relative);
    if relative_path.as_os_str().is_empty()
        || relative_path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    let canonical_root = root.canonicalize().ok()?;
    let mut candidate = canonical_root.clone();
    for component in relative_path.components() {
        let Component::Normal(name) = component else {
            return None;
        };
        candidate.push(name);
        let metadata = std::fs::symlink_metadata(&candidate).ok()?;
        if metadata.file_type().is_symlink() {
            return None;
        }
    }
    let canonical_file = candidate.canonicalize().ok()?;
    if !canonical_file.starts_with(&canonical_root) || !canonical_file.is_file() {
        return None;
    }
    Some(canonical_file)
}

fn terms(text: &str) -> BTreeMap<String, u32> {
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for token in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if token.len() > 1 {
            *counts.entry(token.to_ascii_lowercase()).or_default() += 1;
        }
    }
    if counts.len() > MAX_TERMS {
        let mut ranked: Vec<(String, u32)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(MAX_TERMS);
        return ranked.into_iter().collect();
    }
    counts
}

fn build_entry(root: &Path, path: &Path) -> Option<FileEntry> {
    let meta = path.metadata().ok()?;
    if meta.len() > MAX_FILE {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let rel = path
        .strip_prefix(root)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    Some(FileEntry {
        path: rel,
        size: meta.len(),
        mtime: mtime(&meta),
        terms: terms(&text),
    })
}

fn scan(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.file_type() else {
                continue;
            };
            if meta.is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.')
                    || name == "target"
                    || name == "node_modules"
                    || name == "dist"
                {
                    continue;
                }
                stack.push(path);
            } else if meta.is_file() {
                files.push(path);
            }
        }
    }
    files
}

fn refresh_data(root: &Path, data: &mut IndexFile) -> (usize, usize, usize, usize) {
    let old: HashMap<String, FileEntry> = std::mem::take(&mut data.files)
        .into_iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    let mut remaining = old;
    let mut files = Vec::new();
    let mut updated = 0usize;
    let mut reused = 0usize;
    for path in scan(root) {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let meta = match path.metadata() {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if let Some(entry) = remaining.remove(&rel) {
            if entry.size == meta.len() && entry.mtime == mtime(&meta) {
                files.push(entry);
                reused += 1;
                continue;
            }
        }
        if let Some(entry) = build_entry(root, &path) {
            files.push(entry);
            updated += 1;
        }
    }
    let removed = remaining.len();
    let term_count = files.iter().map(|entry| entry.terms.len()).sum();
    data.version = VERSION;
    data.files = files;
    (updated, reused, removed, term_count)
}

fn atomic_save(root: &Path, data: &IndexFile) -> Result<PathBuf> {
    let path = index_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("tmp-{}-{seq}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .context("create temporary index")?;
        serde_json::to_writer(&mut file, data).context("serialize index")?;
        file.sync_all().context("sync temporary index")?;
        std::fs::rename(&temp, &path).context("replace index")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    Ok(path)
}

impl WorkspaceIndex {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            data: IndexFile {
                version: VERSION,
                files: Vec::new(),
            },
        }
    }

    pub fn load(root: &Path) -> Result<Option<Self>> {
        Ok(load_data(root)?.map(|data| Self {
            root: root.to_path_buf(),
            data,
        }))
    }

    pub fn load_or_build(root: &Path) -> Result<Self> {
        let mut index = Self::new(root);
        index.refresh()?;
        Ok(index)
    }

    pub fn refresh(&mut self) -> Result<IndexStats> {
        let _lock = lock_index(&self.root)?;
        // Always start from the latest committed snapshot while holding the writer lock.
        self.data = load_data(&self.root)?.unwrap_or_else(|| IndexFile {
            version: VERSION,
            files: Vec::new(),
        });
        let (updated, reused, removed, terms) = refresh_data(&self.root, &mut self.data);
        let path = atomic_save(&self.root, &self.data)?;
        Ok(IndexStats {
            files: self.data.files.len(),
            updated,
            reused,
            removed,
            terms,
            path: path.display().to_string(),
        })
    }

    pub fn save(&self) -> Result<PathBuf> {
        let _lock = lock_index(&self.root)?;
        // A stale instance must never replace a newer on-disk snapshot.
        let latest = load_data(&self.root)?.unwrap_or_else(|| self.data.clone());
        atomic_save(&self.root, &latest)
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let terms: Vec<String> = query
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|term| term.len() > 1)
            .map(|term| term.to_ascii_lowercase())
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(Hit, PathBuf)> = self
            .data
            .files
            .iter()
            .filter_map(|entry| {
                let file = safe_indexed_file(&self.root, &entry.path)?;
                let mut score = 0usize;
                for term in &terms {
                    score += entry.terms.get(term).copied().unwrap_or(0) as usize;
                }
                if score == 0 {
                    return None;
                }
                let path = entry.path.to_ascii_lowercase();
                for term in &terms {
                    if path.contains(term) {
                        score += 2;
                    }
                }
                Some((
                    Hit {
                        score,
                        path: entry.path.clone(),
                        snippet: String::new(),
                    },
                    file,
                ))
            })
            .collect();
        hits.sort_by(|a, b| {
            b.0.score
                .cmp(&a.0.score)
                .then_with(|| a.0.path.cmp(&b.0.path))
        });
        hits.truncate(limit);
        for (hit, path) in &mut hits {
            if let Ok(text) = std::fs::read_to_string(path) {
                hit.snippet = text
                    .lines()
                    .find(|line| {
                        terms
                            .iter()
                            .any(|term| line.to_ascii_lowercase().contains(term))
                    })
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(240)
                    .collect();
            }
        }
        hits.into_iter().map(|(hit, _)| hit).collect()
    }
}

pub fn search_text(root: &Path, query: &str, limit: usize) -> Result<String> {
    let index = WorkspaceIndex::load_or_build(root)?;
    let hits = index.search(query, limit);
    if hits.is_empty() {
        return Ok("no matches".into());
    }
    let mut out = String::new();
    for hit in hits {
        out.push_str(&format!(
            "{:>4}  {}\n      {}\n",
            hit.score, hit.path, hit.snippet
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn workspace(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dcode_index_{}_{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/lib.rs"), "fn needle() {}\n").unwrap();
        root
    }

    #[test]
    fn builds_and_reuses_unchanged_files() {
        let root = workspace("reuse");
        let mut index = WorkspaceIndex::load_or_build(&root).unwrap();
        let first = index.refresh().unwrap();
        assert_eq!(first.files, 1);
        assert_eq!(first.reused, 1);
        assert!(search_text(&root, "needle", 5)
            .unwrap()
            .contains("src/lib.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_ignores_tampered_index_paths_outside_workspace() {
        let root = workspace("tampered_path");
        let outside = root
            .parent()
            .unwrap()
            .join(format!("dcode_index_secret_{}.txt", std::process::id()));
        let secret = "uniqueexternalneedle";
        std::fs::write(&outside, secret).unwrap();
        let relative = format!("../{}", outside.file_name().unwrap().to_string_lossy());
        let index = WorkspaceIndex {
            root: root.clone(),
            data: IndexFile {
                version: VERSION,
                files: vec![FileEntry {
                    path: relative,
                    size: secret.len() as u64,
                    mtime: 0,
                    terms: terms(secret),
                }],
            },
        };

        assert!(index.search(secret, 5).is_empty());
        std::fs::remove_file(outside).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn updates_changed_files() {
        let root = workspace("update");
        let mut index = WorkspaceIndex::new(&root);
        let first = index.refresh().unwrap();
        assert_eq!(first.files, 1);
        std::fs::write(root.join("src/lib.rs"), "fn other() {}\n").unwrap();
        let second = index.refresh().unwrap();
        assert!(second.updated >= 1, "stats: {second:?}");
        assert!(index
            .search("other", 5)
            .iter()
            .any(|hit| hit.path == "src/lib.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn updates_same_size_file_changed_within_one_second() {
        let root = workspace("same_size");
        let mut index = WorkspaceIndex::new(&root);
        index.refresh().unwrap();
        let path = root.join("src/lib.rs");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "fn notndl() {}\n").unwrap();
        let stats = index.refresh().unwrap();
        assert_eq!(stats.updated, 1, "stats: {stats:?}");
        assert!(index
            .search("notndl", 5)
            .iter()
            .any(|hit| hit.path == "src/lib.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_refreshes_serialize_and_preserve_latest_workspace() {
        let root = workspace("concurrent");
        WorkspaceIndex::new(&root).refresh().unwrap();
        std::fs::write(root.join("src/first.rs"), "firsttoken").unwrap();
        std::fs::write(root.join("src/second.rs"), "secondtoken").unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut stale = WorkspaceIndex::load(&root).unwrap().unwrap();
                    barrier.wait();
                    stale.refresh().unwrap();
                    stale
                })
            })
            .collect();
        barrier.wait();
        for handle in handles {
            handle.join().unwrap();
        }
        let latest = WorkspaceIndex::load(&root).unwrap().unwrap();
        assert!(latest
            .search("firsttoken", 10)
            .iter()
            .any(|hit| hit.path == "src/first.rs"));
        assert!(latest
            .search("secondtoken", 10)
            .iter()
            .any(|hit| hit.path == "src/second.rs"));
        let temps: Vec<_> = std::fs::read_dir(root.join(".dcode"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("index.tmp-"))
            .collect();
        assert!(temps.is_empty(), "leftover temporary files: {temps:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_to_external_files_and_directories() {
        use std::os::unix::fs::symlink;

        let root = workspace("symlink_root");
        let outside = std::env::temp_dir().join(format!(
            "dcode_index_symlink_outside_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("external.rs"), "ultraexternaltoken").unwrap();
        symlink(
            outside.join("external.rs"),
            root.join("src/external-link.rs"),
        )
        .unwrap();
        symlink(&outside, root.join("external-dir")).unwrap();
        symlink(root.join("src/lib.rs"), root.join("src/internal-link.rs")).unwrap();
        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        assert!(index.search("ultraexternaltoken", 10).is_empty());
        assert!(index
            .search("needle", 10)
            .iter()
            .all(|hit| hit.path != "src/internal-link.rs"));
        assert!(!index
            .data
            .files
            .iter()
            .any(|entry| entry.path.contains("external") || entry.path.contains("internal-link")));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
