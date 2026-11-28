//! Incremental workspace index for term search.
//!
//! The index stores per-file term counts and reuses entries when size and mtime
//! are unchanged. Search reads only the top files for snippets.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const VERSION: u32 = 1;
const MAX_TERMS: usize = 2_000;
const MAX_FILE: u64 = 512_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub terms: BTreeMap<String, u32>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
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

fn mtime(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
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
            let Ok(meta) = entry.metadata() else { continue };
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
        let path = index_path(root);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Ok(None);
        };
        let data: IndexFile = serde_json::from_str(&text).context("parse index")?;
        if data.version != VERSION {
            return Ok(None);
        }
        Ok(Some(Self {
            root: root.to_path_buf(),
            data,
        }))
    }

    pub fn load_or_build(root: &Path) -> Result<Self> {
        let mut index = match Self::load(root)? {
            Some(index) => index,
            None => Self {
                root: root.to_path_buf(),
                data: IndexFile {
                    version: VERSION,
                    files: Vec::new(),
                },
            },
        };
        index.refresh()?;
        Ok(index)
    }

    pub fn refresh(&mut self) -> Result<IndexStats> {
        let root = self.root.clone();
        let old: HashMap<String, FileEntry> = std::mem::take(&mut self.data.files)
            .into_iter()
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        let mut remaining = old;
        let mut files = Vec::new();
        let mut updated = 0usize;
        let mut reused = 0usize;
        for path in scan(&root) {
            let rel = path
                .strip_prefix(&root)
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
            if let Some(entry) = build_entry(&root, &path) {
                files.push(entry);
                updated += 1;
            }
        }
        let removed = remaining.len();
        let terms = files.iter().map(|entry| entry.terms.len()).sum();
        self.data.files = files;
        let path = self.save()?;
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
        let path = index_path(&self.root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&temp, serde_json::to_vec(&self.data)?)?;
        std::fs::rename(&temp, &path)?;
        Ok(path)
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
        let mut hits: Vec<Hit> = self
            .data
            .files
            .iter()
            .filter_map(|entry| {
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
                Some(Hit {
                    score,
                    path: entry.path.clone(),
                    snippet: String::new(),
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        hits.truncate(limit);
        for hit in &mut hits {
            let path = self.root.join(&hit.path);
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
        hits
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
}
