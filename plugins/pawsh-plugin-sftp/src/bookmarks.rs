//! Per-host pinned remote directory bookmarks persisted in `SftpConfig`.

use crate::transfers::normalize_remote_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_BOOKMARK_SEQ: AtomicU64 = AtomicU64::new(1);

/// A pinned remote directory bookmark scoped to a specific SSH/SFTP host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostBookmark {
    pub id: String,
    pub label: String,
    pub path: String,
}

impl HostBookmark {
    pub fn new(label: impl Into<String>, path: impl AsRef<str>) -> Self {
        let normalized_path = normalize_remote_path(path.as_ref());
        let trimmed_label = label.into();
        let clean_label = if trimmed_label.trim().is_empty() {
            default_label_for_path(&normalized_path)
        } else {
            trimmed_label.trim().to_string()
        };
        let seq = NEXT_BOOKMARK_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("bm-{seq}-{}", fnv1a_hash(&normalized_path));
        Self {
            id,
            label: clean_label,
            path: normalized_path,
        }
    }
}

/// Normalizes a host key (`user@host[:port]` or display address) for bookmark storage.
pub fn normalize_host_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Derives a concise default bookmark label from a normalized remote POSIX path.
pub fn default_label_for_path(path: &str) -> String {
    let norm = normalize_remote_path(path);
    if norm == "/" {
        return "/".to_string();
    }
    norm.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&norm)
        .to_string()
}

/// Returns all bookmarks registered for `host_key`.
pub fn bookmarks_for_host<'a, S: BuildHasher>(
    map: &'a HashMap<String, Vec<HostBookmark>, S>,
    host_key: &str,
) -> &'a [HostBookmark] {
    let norm_host = normalize_host_key(host_key);
    map.get(&norm_host).map_or(&[], Vec::as_slice)
}

/// Returns the matching bookmark if `remote_path` is already pinned on `host_key`.
pub fn find_bookmark_by_path<'a, S: BuildHasher>(
    map: &'a HashMap<String, Vec<HostBookmark>, S>,
    host_key: &str,
    remote_path: &str,
) -> Option<&'a HostBookmark> {
    let norm_path = normalize_remote_path(remote_path);
    bookmarks_for_host(map, host_key)
        .iter()
        .find(|bm| bm.path == norm_path)
}

/// Pins `remote_path` under `host_key` (updating its label if the path is already pinned).
pub fn add_or_update_bookmark<S: BuildHasher>(
    map: &mut HashMap<String, Vec<HostBookmark>, S>,
    host_key: &str,
    label: &str,
    remote_path: &str,
) -> HostBookmark {
    let norm_host = normalize_host_key(host_key);
    let norm_path = normalize_remote_path(remote_path);
    let clean_label = if label.trim().is_empty() {
        default_label_for_path(&norm_path)
    } else {
        label.trim().to_string()
    };

    let list = map.entry(norm_host).or_default();
    if let Some(existing) = list.iter_mut().find(|bm| bm.path == norm_path) {
        existing.label = clean_label;
        return existing.clone();
    }

    let bm = HostBookmark::new(clean_label, &norm_path);
    list.push(bm.clone());
    bm
}

/// Removes a bookmark by `bookmark_id` from `host_key`. Returns `true` if removed.
pub fn remove_bookmark<S: BuildHasher>(
    map: &mut HashMap<String, Vec<HostBookmark>, S>,
    host_key: &str,
    bookmark_id: &str,
) -> bool {
    let norm_host = normalize_host_key(host_key);
    let Some(list) = map.get_mut(&norm_host) else {
        return false;
    };
    let before = list.len();
    list.retain(|bm| bm.id != bookmark_id);
    let removed = list.len() != before;
    if list.is_empty() {
        map.remove(&norm_host);
    }
    removed
}

/// Renames an existing bookmark on `host_key`. Returns `true` if updated.
pub fn rename_bookmark<S: BuildHasher>(
    map: &mut HashMap<String, Vec<HostBookmark>, S>,
    host_key: &str,
    bookmark_id: &str,
    new_label: &str,
) -> bool {
    let trimmed = new_label.trim();
    if trimmed.is_empty() {
        return false;
    }
    let norm_host = normalize_host_key(host_key);
    let Some(list) = map.get_mut(&norm_host) else {
        return false;
    };
    if let Some(bm) = list.iter_mut().find(|bm| bm.id == bookmark_id) {
        bm.label = trimmed.to_string();
        return true;
    }
    false
}

fn fnv1a_hash(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in s.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
