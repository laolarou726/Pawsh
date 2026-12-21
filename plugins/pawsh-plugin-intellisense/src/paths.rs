//! Bounded, TTL-cached local filesystem path completion provider.
//!
//! Completes relative and absolute directory & file entries using `ActiveCursorContext.cwd`,
//! caching directory listings briefly so typing character-by-character avoids repeated `read_dir`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Maximum entries read from any single directory to prevent stalls on huge folders.
const MAX_DIR_ENTRIES: usize = 256;
/// Maximum distinct directories held in the short-lived cache.
const MAX_CACHED_DIRS: usize = 32;
/// Cache entry lifetime before re-reading filesystem.
const DIR_CACHE_TTL: Duration = Duration::from_secs(2);

/// A single filesystem completion entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathCandidate {
    /// Display name (e.g. `src/` or `Cargo.toml`).
    pub display_name: String,
    /// Full replacement token preserving the user's prefix style (e.g. `./src/` or `~/Downloads/`).
    pub insert_text: String,
    /// Filename / stem portion matched against the user's query segment.
    pub match_text: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
struct CachedEntry {
    name: String,
    is_dir: bool,
}

#[derive(Clone, Debug)]
struct CachedDir {
    fetched_at: Instant,
    entries: Vec<CachedEntry>,
}

/// Short-TTL cached filesystem reader for responsive path IntelliSense.
#[derive(Debug, Default)]
pub struct PathProvider {
    cache: HashMap<PathBuf, CachedDir>,
}

impl PathProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// Returns `true` when `token` explicitly looks like a filesystem path (or `expect_path_arg`
    /// is set for path-taking commands like `cd`, `ls`, `cat`, `scp`, `tar`).
    pub fn should_suggest_paths(token: &str, expect_path_arg: bool) -> bool {
        if token.starts_with('-')
            || token.contains("://")
            || (token.contains('@') && token.contains(':'))
            || token.starts_with('[')
            || token.starts_with('(')
        {
            return false;
        }
        if token.starts_with("./")
            || token.starts_with("../")
            || token.starts_with(".\\")
            || token.starts_with("..\\")
            || token.starts_with('/')
            || token.starts_with("~/")
            || token.starts_with("~\\")
            || token == "~"
            || token == "."
            || token == ".."
            || has_windows_drive_prefix(token)
        {
            return true;
        }
        if (token.contains('/') || token.contains('\\'))
            && !token.contains(['?', '*', '[', ']', '<', '>', '|'])
        {
            return true;
        }
        expect_path_arg
    }

    /// Resolves candidate path entries for `token` relative to `cwd`.
    ///
    /// Returns `(query_segment, candidates)` where `query_segment` is the trailing filename prefix
    /// that should be fuzzy-matched against each candidate's `match_text`.
    pub fn candidates(&mut self, token: &str, cwd: Option<&str>) -> (String, Vec<PathCandidate>) {
        self.candidates_filtered(token, cwd, false)
    }

    /// Resolves candidate path entries for `token` relative to `cwd`, optionally keeping only
    /// directories (used for `cd`, `pushd`, `rmdir`).
    pub fn candidates_filtered(
        &mut self,
        token: &str,
        cwd: Option<&str>,
        dirs_only: bool,
    ) -> (String, Vec<PathCandidate>) {
        let Some((dir_path, display_prefix, query_segment, sep)) = split_path_token(token, cwd)
        else {
            return (String::new(), Vec::new());
        };

        let show_hidden = query_segment.starts_with('.');
        let entries = self.read_dir_cached(&dir_path);
        let mut out = Vec::with_capacity(entries.len());

        for entry in entries {
            if dirs_only && !entry.is_dir {
                continue;
            }
            if !show_hidden && entry.name.starts_with('.') {
                continue;
            }
            let display_name = if entry.is_dir {
                format!("{}{}", entry.name, sep)
            } else {
                entry.name.clone()
            };
            let raw_joined = format!("{display_prefix}{display_name}");
            let insert_text = escape_path_if_needed(&raw_joined);
            out.push(PathCandidate {
                display_name,
                insert_text,
                match_text: entry.name.clone(),
                is_dir: entry.is_dir,
            });
        }

        (query_segment, out)
    }

    fn read_dir_cached(&mut self, dir: &Path) -> Vec<CachedEntry> {
        let now = Instant::now();
        if let Some(cached) = self.cache.get(dir)
            && now.duration_since(cached.fetched_at) <= DIR_CACHE_TTL
        {
            return cached.entries.clone();
        }

        let mut entries = Vec::new();
        if let Ok(read_dir) = fs::read_dir(dir) {
            for item in read_dir.take(MAX_DIR_ENTRIES).flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
                entries.push(CachedEntry { name, is_dir });
            }
        }
        // Sort directories before files, then alphabetically (case-insensitive).
        entries.sort_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
        });

        if self.cache.len() >= MAX_CACHED_DIRS {
            self.cache
                .retain(|_, v| now.duration_since(v.fetched_at) <= DIR_CACHE_TTL);
            if self.cache.len() >= MAX_CACHED_DIRS {
                self.cache.clear();
            }
        }
        self.cache.insert(
            dir.to_path_buf(),
            CachedDir {
                fetched_at: now,
                entries: entries.clone(),
            },
        );
        entries
    }
}

fn has_windows_drive_prefix(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Splits a user-typed path token into:
/// `(resolved_directory_to_read, user_prefix_before_basename, basename_query, preferred_separator)`.
fn split_path_token(token: &str, cwd: Option<&str>) -> Option<(PathBuf, String, String, char)> {
    let preferred_sep = if !token.contains('/')
        && (token.contains('\\')
            || (cfg!(target_os = "windows") && has_windows_drive_prefix(token)))
    {
        '\\'
    } else {
        '/'
    };

    let resolve_cwd = || -> Option<PathBuf> {
        let raw = cwd?.trim();
        if raw.is_empty() {
            return None;
        }
        let path = PathBuf::from(raw);
        path.is_dir().then_some(path)
    };

    if token.is_empty() {
        return Some((resolve_cwd()?, String::new(), String::new(), preferred_sep));
    }

    if token == "~" {
        let home = dirs::home_dir()?;
        return Some((
            home,
            format!("~{preferred_sep}"),
            String::new(),
            preferred_sep,
        ));
    }

    if let Some(after_tilde) = token
        .strip_prefix("~/")
        .or_else(|| token.strip_prefix("~\\"))
    {
        let home = dirs::home_dir()?;
        let sep_char = token.chars().nth(1).unwrap_or(preferred_sep);
        let (dir_rel, query) = split_dir_and_query(after_tilde);
        let resolved = if dir_rel.is_empty() {
            home
        } else {
            home.join(dir_rel)
        };
        let display_prefix = format!("~{sep_char}{dir_rel}");
        return Some((resolved, display_prefix, query.to_string(), sep_char));
    }

    let (dir_part, query) = split_dir_and_query(token);
    let resolved = if dir_part.is_empty() {
        resolve_cwd()?
    } else {
        let candidate_path = Path::new(dir_part);
        if candidate_path.is_absolute() || has_windows_drive_prefix(dir_part) {
            candidate_path.to_path_buf()
        } else {
            resolve_cwd()?.join(candidate_path)
        }
    };

    Some((
        resolved,
        dir_part.to_string(),
        query.to_string(),
        preferred_sep,
    ))
}

fn split_dir_and_query(s: &str) -> (&str, &str) {
    if let Some(pos) = s.rfind(['/', '\\']) {
        (&s[..=pos], &s[pos + 1..])
    } else {
        ("", s)
    }
}

fn escape_path_if_needed(path: &str) -> String {
    if path.contains(' ') {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_path_tokens_and_lists_temp_directory() {
        assert!(PathProvider::should_suggest_paths("./src", false));
        assert!(PathProvider::should_suggest_paths("../Cargo", false));
        assert!(PathProvider::should_suggest_paths("~/Docs", false));
        assert!(PathProvider::should_suggest_paths("C:\\Users", false));
        assert!(PathProvider::should_suggest_paths("foo", true));
        assert!(!PathProvider::should_suggest_paths("--flag", true));
        assert!(!PathProvider::should_suggest_paths("status", false));

        let uniq = format!(
            "pawsh_intellisense_path_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        fs::create_dir_all(root.join("alpha_dir")).unwrap();
        fs::write(root.join("beta.txt"), b"hi").unwrap();
        fs::write(root.join(".hidden"), b"secret").unwrap();

        let mut provider = PathProvider::new();
        let (query, entries) = provider.candidates("./al", Some(root.to_str().unwrap()));
        assert_eq!(query, "al");
        assert!(
            entries
                .iter()
                .any(|e| e.display_name == "alpha_dir/" && e.is_dir)
        );
        assert!(
            entries
                .iter()
                .any(|e| e.display_name == "beta.txt" && !e.is_dir)
        );
        // Hidden files omitted when query doesn't start with '.'
        assert!(!entries.iter().any(|e| e.match_text == ".hidden"));

        // Hidden files included when query starts with '.'
        let (q_hidden, hidden_entries) = provider.candidates("./.", Some(root.to_str().unwrap()));
        assert_eq!(q_hidden, ".");
        assert!(hidden_entries.iter().any(|e| e.match_text == ".hidden"));

        // Non-path tokens must be rejected.
        assert!(!PathProvider::should_suggest_paths("[Y/n]", true));
        assert!(!PathProvider::should_suggest_paths(
            "https://example.com/a",
            false
        ));
        assert!(!PathProvider::should_suggest_paths("user@host:/tmp", false));

        // Unknown CWD must never fall back to Pawsh's process current_dir().
        let (_, no_cwd_entries) = provider.candidates("", None);
        assert_eq!(no_cwd_entries, []);

        // dirs_only filters out files cleanly.
        let (_, dir_entries) = provider.candidates_filtered("", Some(root.to_str().unwrap()), true);
        assert!(dir_entries.iter().any(|e| e.display_name == "alpha_dir/"));
        assert!(!dir_entries.iter().any(|e| e.display_name == "beta.txt"));

        let _ = fs::remove_dir_all(&root);
    }
}
