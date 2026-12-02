//! Incremental workspace index for term search.
//!
//! The index stores per-file term counts, honors project `.gitignore` rules,
//! and reuses entries when metadata and a platform change token are unchanged.
//! Search reads only the top files for snippets.

use anyhow::{Context, Result};
use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const VERSION: u32 = 3;
const MAX_FILE: u64 = 512_000;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative path; Unix names escape invalid UTF-8 bytes as `%XX` and literal `%` as `%25`.
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    #[serde(default)]
    pub change_token: String,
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
    pub scanned: usize,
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

fn ensure_index_directory(root: &Path) -> Result<()> {
    std::fs::create_dir_all(root).context("create workspace directory")?;
    let canonical_root = root.canonicalize().context("canonicalize workspace")?;
    let directory = root.join(".dcode");
    if let Err(error) = std::fs::symlink_metadata(&directory) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
        std::fs::create_dir_all(&directory).context("create workspace index directory")?;
    }
    let metadata = std::fs::symlink_metadata(&directory)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        anyhow::bail!(
            "workspace index directory must be a real directory: {}",
            directory.display()
        );
    }
    let canonical_directory = directory.canonicalize()?;
    if !canonical_directory.starts_with(&canonical_root) {
        anyhow::bail!(
            "workspace index directory is outside the workspace: {}",
            directory.display()
        );
    }
    Ok(())
}

fn lock_index(root: &Path) -> Result<dcode_core::FileLock> {
    ensure_index_directory(root)?;
    dcode_core::acquire_file_lock(&lock_path(root)).context("lock workspace index")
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

#[cfg(unix)]
fn change_token(_path: &Path, meta: &std::fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!(
        "{}:{}:{}:{}",
        meta.dev(),
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec()
    ))
}

#[cfg(not(unix))]
fn change_token(path: &Path, meta: &std::fs::Metadata) -> Option<String> {
    use std::hash::{Hash, Hasher};

    if meta.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    Some(format!("{:016x}", hasher.finish()))
}

#[cfg(unix)]
fn append_valid_path_text(output: &mut String, valid: &str) {
    for character in valid.chars() {
        if character == '%' {
            output.push_str("%25");
        } else {
            output.push(character);
        }
    }
}

#[cfg(unix)]
fn encode_path_component(component: &std::ffi::OsStr) -> String {
    use std::fmt::Write as _;
    use std::os::unix::ffi::OsStrExt;

    let mut remaining = component.as_bytes();
    let mut encoded = String::new();
    while !remaining.is_empty() {
        match std::str::from_utf8(remaining) {
            Ok(valid) => {
                append_valid_path_text(&mut encoded, valid);
                break;
            }
            Err(error) => {
                let valid_len = error.valid_up_to();
                let valid = std::str::from_utf8(&remaining[..valid_len])
                    .expect("the prefix before a UTF-8 error is valid");
                append_valid_path_text(&mut encoded, valid);
                let invalid_len = error
                    .error_len()
                    .unwrap_or(remaining.len().saturating_sub(valid_len));
                for byte in &remaining[valid_len..valid_len + invalid_len] {
                    let _ = write!(encoded, "%{byte:02X}");
                }
                remaining = &remaining[valid_len + invalid_len..];
            }
        }
    }
    encoded
}

#[cfg(unix)]
fn decode_path_component(component: &str) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStringExt;

    fn hex_digit(value: u8) -> Option<u8> {
        match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            b'A'..=b'F' => Some(value - b'A' + 10),
            _ => None,
        }
    }

    let bytes = component.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_digit(*bytes.get(index + 1)?)?;
            let low = hex_digit(*bytes.get(index + 2)?)?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            let character = component.get(index..)?.chars().next()?;
            let end = index + character.len_utf8();
            decoded.extend_from_slice(bytes.get(index..end)?);
            index = end;
        }
    }
    if decoded.is_empty()
        || decoded.contains(&0)
        || decoded.contains(&b'/')
        || decoded == b"."
        || decoded == b".."
    {
        return None;
    }
    Some(std::ffi::OsString::from_vec(decoded))
}

fn safe_indexed_file(root: &Path, relative: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    let components: Vec<std::ffi::OsString> = {
        if relative.is_empty() {
            return None;
        }
        relative
            .split('/')
            .map(decode_path_component)
            .collect::<Option<_>>()?
    };
    #[cfg(not(unix))]
    let components: Vec<std::ffi::OsString> = {
        let relative_path = Path::new(relative);
        if relative_path.as_os_str().is_empty()
            || relative_path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return None;
        }
        relative_path
            .components()
            .map(|component| match component {
                Component::Normal(name) => Some(name.to_os_string()),
                _ => None,
            })
            .collect::<Option<_>>()?
    };
    if components.is_empty() {
        return None;
    }
    let canonical_root = root.canonicalize().ok()?;
    let mut candidate = canonical_root.clone();
    for name in components {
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
            *counts.entry(token.to_lowercase()).or_default() += 1;
        }
    }
    counts
}

fn relative_index_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    #[cfg(unix)]
    {
        let mut encoded = String::new();
        for (index, component) in relative.components().enumerate() {
            let Component::Normal(name) = component else {
                return None;
            };
            if index > 0 {
                encoded.push('/');
            }
            encoded.push_str(&encode_path_component(name));
        }
        Some(encoded)
    }
    #[cfg(not(unix))]
    {
        let relative = relative.to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            Some(relative.replace('\\', "/"))
        }
        #[cfg(not(windows))]
        {
            Some(relative)
        }
    }
}

fn build_entry(
    root: &Path,
    path: &Path,
    meta: &std::fs::Metadata,
    change_token: String,
) -> Option<FileEntry> {
    if meta.len() > MAX_FILE {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let rel = relative_index_path(root, path)?;
    Some(FileEntry {
        path: rel,
        size: meta.len(),
        mtime: mtime(meta),
        change_token,
        terms: terms(&text),
    })
}

fn scan(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut walker = WalkBuilder::new(root);
    walker
        .standard_filters(false)
        .hidden(false)
        .parents(false)
        .git_ignore(true)
        .require_git(false)
        .git_global(false)
        .git_exclude(false)
        .ignore(false)
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Some(file_type) = entry.file_type() else {
                return true;
            };
            if !file_type.is_dir() {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !(name.starts_with('.') || matches!(name.as_ref(), "target" | "node_modules" | "dist"))
        });
    for item in walker.build() {
        let entry = item.context("scan workspace while applying .gitignore rules")?;
        if entry.file_type().is_some_and(|kind| kind.is_file()) {
            files.push(entry.into_path());
        }
    }
    files.sort();
    Ok(files)
}

fn refresh_data(root: &Path, data: &mut IndexFile) -> Result<(usize, usize, usize, usize, usize)> {
    let old: HashMap<String, FileEntry> = std::mem::take(&mut data.files)
        .into_iter()
        .map(|entry| (entry.path.clone(), entry))
        .collect();
    let mut remaining = old;
    let mut files = Vec::new();
    let mut updated = 0usize;
    let mut reused = 0usize;
    let scanned_files = scan(root)?;
    let scanned = scanned_files.len();
    for path in scanned_files {
        let Some(rel) = relative_index_path(root, &path) else {
            continue;
        };
        let meta = match path.metadata() {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let previous = remaining.remove(&rel);
        if meta.len() > MAX_FILE {
            continue;
        }
        let Some(change_token) = change_token(&path, &meta) else {
            continue;
        };
        if let Some(entry) = previous {
            if entry.size == meta.len()
                && entry.mtime == mtime(&meta)
                && entry.change_token == change_token
            {
                files.push(entry);
                reused += 1;
                continue;
            }
        }
        if let Some(entry) = build_entry(root, &path, &meta, change_token) {
            files.push(entry);
            updated += 1;
        }
    }
    let removed = remaining.len();
    let term_count = files.iter().map(|entry| entry.terms.len()).sum();
    data.version = VERSION;
    data.files = files;
    Ok((updated, reused, removed, term_count, scanned))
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
        let (updated, reused, removed, terms, scanned) = refresh_data(&self.root, &mut self.data)?;
        let path = atomic_save(&self.root, &self.data)?;
        Ok(IndexStats {
            files: self.data.files.len(),
            scanned,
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
            .map(str::to_lowercase)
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
                let path = entry.path.to_lowercase();
                for term in &terms {
                    if path.contains(term) {
                        score += 2;
                    }
                }
                if score == 0 {
                    return None;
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
                        let folded = line.to_lowercase();
                        terms.iter().any(|term| folded.contains(term))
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
        assert_eq!(first.scanned, 1);
        assert_eq!(first.reused, 1);
        assert!(search_text(&root, "needle", 5)
            .unwrap()
            .contains("src/lib.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_gitignore_negation_and_nested_rules() {
        let root = workspace("gitignore_rules");
        std::fs::write(root.join(".gitignore"), "*.tmp\n!important.tmp\n").unwrap();
        std::fs::write(root.join("ignored.tmp"), "ignoredunique_token").unwrap();
        std::fs::write(root.join("important.tmp"), "includedunique_token").unwrap();
        std::fs::create_dir_all(root.join("src/private")).unwrap();
        std::fs::write(root.join("src/.gitignore"), "private/\n").unwrap();
        std::fs::write(root.join("src/private/secret.rs"), "nestedignored_token").unwrap();
        std::fs::write(root.join("src/public.rs"), "publicunique_token").unwrap();

        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        assert!(index.search("ignoredunique_token", 10).is_empty());
        assert!(index.search("nestedignored_token", 10).is_empty());
        assert!(index
            .search("includedunique_token", 10)
            .iter()
            .any(|hit| hit.path == "important.tmp"));
        assert!(index
            .search("publicunique_token", 10)
            .iter()
            .any(|hit| hit.path == "src/public.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_matches_file_paths_without_content_matches() {
        let root = workspace("path_search");
        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        let hits = index.search("lib", 10);
        assert!(hits.iter().any(|hit| hit.path == "src/lib.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn indexes_and_searches_unix_filenames_containing_backslashes() {
        let root = workspace("backslash_filename");
        let path = root.join("src").join(r"a\b.txt");
        std::fs::write(&path, "uniquebackslashneedle").unwrap();

        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        let expected = r"src/a\b.txt";
        assert!(index
            .search("uniquebackslashneedle", 10)
            .iter()
            .any(|hit| hit.path == expected));

        let reloaded = WorkspaceIndex::load(&root).unwrap().unwrap();
        assert!(reloaded
            .search("uniquebackslashneedle", 10)
            .iter()
            .any(|hit| hit.path == expected));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn indexes_non_utf8_filename_bytes_without_colliding_with_percent_names() {
        use std::os::unix::ffi::OsStringExt;

        let root = workspace("non_utf8_filename");
        let non_utf8 = root
            .join("src")
            .join(std::ffi::OsString::from_vec(b"bad-\xff.txt".to_vec()));
        let percent_name = root.join("src/bad-%FF.txt");
        std::fs::write(&non_utf8, "unique_non_utf8_token").unwrap();
        std::fs::write(&percent_name, "unique_literal_percent_token").unwrap();

        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        assert!(index.search("unique_non_utf8_token", 10).iter().any(|hit| {
            hit.path == "src/bad-%FF.txt" && hit.snippet == "unique_non_utf8_token"
        }));
        assert!(index
            .search("unique_literal_percent_token", 10)
            .iter()
            .any(|hit| hit.path == "src/bad-%25FF.txt"));

        let reloaded = WorkspaceIndex::load(&root).unwrap().unwrap();
        assert!(reloaded
            .search("unique_non_utf8_token", 10)
            .iter()
            .any(|hit| hit.path == "src/bad-%FF.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn indexes_terms_beyond_the_old_per_file_cap() {
        let root = workspace("high_vocabulary");
        let contents = (0..=2_000)
            .map(|number| format!("word{number:04}"))
            .collect::<Vec<_>>()
            .join(" ");
        std::fs::write(root.join("src/vocabulary.txt"), contents).unwrap();

        let index = WorkspaceIndex::load_or_build(&root).unwrap();
        assert!(index
            .search("word2000", 10)
            .iter()
            .any(|hit| hit.path == "src/vocabulary.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_matches_accented_content_and_file_paths_case_insensitively() {
        let root = workspace("unicode_case");
        let path = root.join("src/Äpfel.rs");
        std::fs::write(&path, "MÄDCHENTOKEN\n").unwrap();
        let index = WorkspaceIndex::load_or_build(&root).unwrap();

        assert!(index
            .search("äPFEL", 10)
            .iter()
            .any(|hit| hit.path == "src/Äpfel.rs"));
        assert!(index
            .search("mädchentoken", 10)
            .iter()
            .any(|hit| hit.path == "src/Äpfel.rs"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn adding_gitignore_rule_removes_previously_indexed_entry() {
        let root = workspace("gitignore_refresh");
        let ignored = root.join("src/generated.rs");
        std::fs::write(&ignored, "stalegeneratedtoken").unwrap();
        let mut index = WorkspaceIndex::new(&root);
        index.refresh().unwrap();
        assert!(!index.search("stalegeneratedtoken", 10).is_empty());

        std::fs::write(root.join(".gitignore"), "src/generated.rs\n").unwrap();
        let stats = index.refresh().unwrap();
        assert_eq!(stats.removed, 1, "stats: {stats:?}");
        assert!(index.search("stalegeneratedtoken", 10).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ignored_heavy_subtrees_are_pruned_before_file_scanning() {
        let root = workspace("gitignore_prune");
        std::fs::write(root.join(".gitignore"), "vendor/\n").unwrap();
        std::fs::create_dir_all(root.join("vendor/generated")).unwrap();
        for number in 0..128 {
            std::fs::write(
                root.join(format!("vendor/generated/file_{number}.rs")),
                "unwantedvendorcontent",
            )
            .unwrap();
        }
        std::fs::write(root.join("src/visible.rs"), "visibleprojecttoken").unwrap();

        let mut index = WorkspaceIndex::new(&root);
        let stats = index.refresh().unwrap();
        assert!(stats.scanned < 5, "ignored files were walked: {stats:?}");
        assert!(index.search("unwantedvendorcontent", 10).is_empty());
        assert!(!index.search("visibleprojecttoken", 10).is_empty());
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
                    change_token: "tampered".into(),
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

    #[cfg(unix)]
    #[test]
    fn detects_same_size_change_even_when_modified_time_is_restored() {
        use std::os::unix::fs::MetadataExt;

        let root = workspace("same_size_restored_mtime");
        let path = root.join("src/lib.rs");
        std::fs::write(&path, "fn tokenold() {}\n").unwrap();
        let mut index = WorkspaceIndex::new(&root);
        index.refresh().unwrap();
        let before = std::fs::metadata(&path).unwrap();
        let original_modified = before.modified().unwrap();
        let original_ctime = (before.ctime(), before.ctime_nsec());

        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "fn tokennew() {}\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(original_modified))
            .unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(after.modified().unwrap(), original_modified);
        assert_ne!((after.ctime(), after.ctime_nsec()), original_ctime);

        let stats = index.refresh().unwrap();
        assert_eq!(stats.updated, 1, "stats: {stats:?}");
        assert!(index.search("tokenold", 10).is_empty());
        assert!(index
            .search("tokennew", 10)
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
    fn refresh_rejects_symlinked_metadata_directory_without_writing_outside() {
        use std::os::unix::fs::symlink;

        let root = workspace("symlinked_metadata");
        let outside = std::env::temp_dir().join(format!(
            "dcode_index_metadata_outside_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join(".dcode")).unwrap();

        let result = WorkspaceIndex::new(&root).refresh();
        let external_index_was_created = outside.join("index.json").exists();
        let external_lock_was_created = outside.join("index.lock").exists();
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);

        assert!(
            !external_index_was_created && !external_lock_was_created,
            "index refresh wrote metadata through the `.dcode` symlink"
        );
        assert!(
            result.is_err(),
            "symlinked metadata directory must be rejected"
        );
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
