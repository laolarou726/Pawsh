//! Git live-state completion providers (branches, tags, remotes, refs, stashes, modified files).

use super::DynamicCandidate;
use super::GIT_STATUS_TIMEOUT;
use super::MAX_ANCESTOR_DEPTH;
use super::MAX_GIT_REFS_SCAN;
use super::MAX_GIT_STATUS_BYTES;
use super::MAX_READ_FILE_BYTES;
use super::read_bounded_utf8;
use super::truncate_preview;
use crate::types::CompletionKind;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;

// ---------------------------------------------------------------------------
// 1. Git Live-State Providers (Zero-Subprocess + Bounded Async Status)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(super) struct GitRepoPaths {
    pub(super) work_tree: PathBuf,
    pub(super) git_dir: PathBuf,
    pub(super) common_dir: PathBuf,
}

/// Walks `start` and ancestors locating `.git` directory OR worktree/submodule `.git` file.
pub(super) fn find_git_repo_paths(start: &Path) -> Option<GitRepoPaths> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        let dot_git = dir.join(".git");
        if let Ok(meta) = fs::metadata(&dot_git) {
            if meta.is_dir() {
                return Some(GitRepoPaths {
                    work_tree: dir.to_path_buf(),
                    git_dir: dot_git.clone(),
                    common_dir: dot_git,
                });
            }
            if meta.is_file()
                && let Some(content) = read_bounded_utf8(&dot_git, 8 * 1024)
                && let Some(raw_gitdir) = parse_gitdir_pointer(&content)
            {
                let git_dir = if Path::new(&raw_gitdir).is_absolute() {
                    PathBuf::from(raw_gitdir)
                } else {
                    dir.join(raw_gitdir)
                };
                let common_dir = resolve_git_commondir(&git_dir);
                return Some(GitRepoPaths {
                    work_tree: dir.to_path_buf(),
                    git_dir,
                    common_dir,
                });
            }
        }
        cur = dir.parent();
    }
    None
}

fn parse_gitdir_pointer(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("gitdir:") {
            let path = rest.trim();
            if !path.is_empty() {
                return Some(path.to_string());
            }
        }
    }
    None
}

fn resolve_git_commondir(git_dir: &Path) -> PathBuf {
    let commondir_file = git_dir.join("commondir");
    if let Some(content) = read_bounded_utf8(&commondir_file, 4 * 1024) {
        let rel = content.trim();
        if !rel.is_empty() {
            let p = Path::new(rel);
            return if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            };
        }
    }
    git_dir.to_path_buf()
}

fn read_head_branch(git_dir: &Path) -> Option<String> {
    let content = read_bounded_utf8(&git_dir.join("HEAD"), 4 * 1024)?;
    let trimmed = content.trim();
    trimmed
        .strip_prefix("ref: refs/heads/")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn walk_git_ref_dir(base: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 8 || out.len() >= MAX_GIT_REFS_SCAN {
        return;
    }
    let Ok(read_dir) = fs::read_dir(base) else {
        return;
    };
    for entry in read_dir.flatten() {
        if out.len() >= MAX_GIT_REFS_SCAN {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let full_name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            walk_git_ref_dir(&path, &full_name, depth + 1, out);
        } else {
            out.push(full_name);
        }
    }
}

fn read_packed_refs_with_prefix(common_dir: &Path, ref_prefix: &str, out: &mut Vec<String>) {
    let Some(content) = read_bounded_utf8(&common_dir.join("packed-refs"), MAX_READ_FILE_BYTES)
    else {
        return;
    };
    for line in content.lines() {
        if out.len() >= MAX_GIT_REFS_SCAN {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('^') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let _oid = parts.next();
        if let Some(ref_name) = parts.next()
            && let Some(short) = ref_name.strip_prefix(ref_prefix)
            && !short.is_empty()
        {
            out.push(short.to_string());
        }
    }
}

pub fn collect_git_branches(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let head_branch = read_head_branch(&repo.git_dir);
    let mut raw = Vec::new();
    walk_git_ref_dir(&repo.common_dir.join("refs").join("heads"), "", 0, &mut raw);
    read_packed_refs_with_prefix(&repo.common_dir, "refs/heads/", &mut raw);
    if let Some(ref head) = head_branch {
        raw.push(head.clone());
    }

    let mut seen = HashSet::new();
    let mut branches = Vec::new();
    for name in raw {
        if seen.insert(name.clone()) {
            branches.push(name);
        }
    }
    branches.sort_by(|a, b| {
        let a_head = head_branch.as_deref() == Some(a.as_str());
        let b_head = head_branch.as_deref() == Some(b.as_str());
        b_head.cmp(&a_head).then_with(|| a.cmp(b))
    });

    branches
        .into_iter()
        .map(|branch| {
            let is_head = head_branch.as_deref() == Some(branch.as_str());
            DynamicCandidate {
                label: branch.clone(),
                insert_text: branch,
                kind: CompletionKind::GitRef,
                detail: Some(if is_head { "HEAD" } else { "branch" }.to_string()),
                description: if is_head {
                    "Current git branch".to_string()
                } else {
                    "Git branch".to_string()
                },
                source_tag: "git",
                append_space: true,
                is_primary: is_head,
            }
        })
        .collect()
}

pub fn collect_git_tags(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let mut raw = Vec::new();
    walk_git_ref_dir(&repo.common_dir.join("refs").join("tags"), "", 0, &mut raw);
    read_packed_refs_with_prefix(&repo.common_dir, "refs/tags/", &mut raw);

    let mut seen = HashSet::new();
    let mut tags: Vec<String> = raw
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect();
    // Reverse alphabetical often puts newest semver tags (`v2.0` before `v1.0`) near top.
    tags.sort_by(|a, b| b.cmp(a));

    tags.into_iter()
        .map(|tag| DynamicCandidate {
            label: tag.clone(),
            insert_text: tag,
            kind: CompletionKind::GitRef,
            detail: Some("tag".to_string()),
            description: "Git tag".to_string(),
            source_tag: "git",
            append_space: true,
            is_primary: false,
        })
        .collect()
}

pub fn collect_git_remotes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&repo.common_dir.join("config"), MAX_READ_FILE_BYTES)
    else {
        return Vec::new();
    };
    parse_git_config_remotes(&content)
}

pub fn parse_git_config_remotes(content: &str) -> Vec<DynamicCandidate> {
    let mut remotes: Vec<(String, Option<String>)> = Vec::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current_idx = None;
            let inner = line[1..line.len() - 1].trim();
            if let Some(rest) = inner.strip_prefix("remote")
                && let Some(after_ws) = rest.strip_prefix(char::is_whitespace)
            {
                let name = after_ws.trim().trim_matches('"');
                if !name.is_empty() {
                    if let Some(existing) = remotes.iter().position(|(n, _)| n == name) {
                        current_idx = Some(existing);
                    } else {
                        remotes.push((name.to_string(), None));
                        current_idx = Some(remotes.len() - 1);
                    }
                }
            }
            continue;
        }
        if let Some(idx) = current_idx
            && let Some((key, val)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
            && remotes[idx].1.is_none()
        {
            let url = val.trim();
            if !url.is_empty() {
                remotes[idx].1 = Some(url.to_string());
            }
        }
    }

    remotes
        .into_iter()
        .map(|(name, url)| {
            let is_origin = name == "origin";
            DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::GitRef,
                detail: Some("remote".to_string()),
                description: url.unwrap_or_else(|| "Git remote".to_string()),
                source_tag: "git",
                append_space: true,
                is_primary: is_origin,
            }
        })
        .collect()
}

pub fn collect_git_refs(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let head_branch = read_head_branch(&repo.git_dir);
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for cand in collect_git_branches(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    if seen.insert("HEAD".to_string()) {
        let desc =
            head_branch.map_or_else(|| "Detached HEAD".to_string(), |b| format!("HEAD -> {b}"));
        out.push(DynamicCandidate {
            label: "HEAD".to_string(),
            insert_text: "HEAD".to_string(),
            kind: CompletionKind::GitRef,
            detail: Some("ref".to_string()),
            description: desc,
            source_tag: "git",
            append_space: true,
            is_primary: true,
        });
    }
    for cand in collect_git_tags(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    for cand in collect_git_remotes(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    out
}

pub fn collect_git_stashes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let stash_log = repo.common_dir.join("logs").join("refs").join("stash");
    let content = read_bounded_utf8(&stash_log, MAX_READ_FILE_BYTES).or_else(|| {
        if repo.git_dir == repo.common_dir {
            None
        } else {
            read_bounded_utf8(
                &repo.git_dir.join("logs").join("refs").join("stash"),
                MAX_READ_FILE_BYTES,
            )
        }
    });
    let Some(content) = content else {
        return Vec::new();
    };
    parse_git_stash_reflog(&content)
}

pub fn parse_git_stash_reflog(content: &str) -> Vec<DynamicCandidate> {
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    lines
        .iter()
        .rev()
        .enumerate()
        .take(64)
        .map(|(idx, line)| {
            let msg = line
                .split_once('\t')
                .map_or("Git stash entry", |(_, m)| m.trim());
            let label = format!("stash@{{{idx}}}");
            DynamicCandidate {
                label: label.clone(),
                insert_text: label,
                kind: CompletionKind::GitRef,
                detail: Some("stash".to_string()),
                description: truncate_preview(msg, 80),
                source_tag: "git",
                append_space: true,
                is_primary: idx == 0,
            }
        })
        .collect()
}

/// Executes bounded `git --no-optional-locks status --porcelain=v1` with a 300ms hard timeout.
///
/// Only invoked from background threads (or explicit sync tests), NEVER on the GPUI UI thread.
pub fn collect_git_modified_files(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };

    let mut cmd = Command::new("git");
    cmd.args(["--no-optional-locks", "status", "--porcelain=v1"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let _ = std::thread::Builder::new()
        .name("pawsh-git-status-reader".to_string())
        .spawn(move || {
            let mut buf = Vec::with_capacity(4096);
            let _ = (&mut stdout)
                .take(MAX_GIT_STATUS_BYTES as u64)
                .read_to_end(&mut buf);
            let _ = tx.send(buf);
        });

    let raw_bytes = if let Ok(bytes) = rx.recv_timeout(GIT_STATUS_TIMEOUT) {
        let _ = child.wait();
        bytes
    } else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };

    let text = String::from_utf8_lossy(&raw_bytes);
    parse_git_status_porcelain_for_cwd(&text, Some((&repo.work_tree, cwd)))
}

/// Relativizes a repo-root-relative POSIX path from `git status --porcelain=v1` against `cwd`.
pub fn relativize_git_repo_path(repo_rel_path: &str, repo_root: &Path, cwd: &Path) -> String {
    let cwd_rel_owned = cwd
        .strip_prefix(repo_root)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            let canon_root = fs::canonicalize(repo_root).ok()?;
            let canon_cwd = fs::canonicalize(cwd).ok()?;
            canon_cwd
                .strip_prefix(&canon_root)
                .ok()
                .map(Path::to_path_buf)
        });
    let Some(cwd_rel) = cwd_rel_owned else {
        return repo_rel_path.to_string();
    };
    let cwd_parts: Vec<String> = cwd_rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if cwd_parts.is_empty() {
        return repo_rel_path.to_string();
    }

    let trailing_slash = repo_rel_path.ends_with('/');
    let target_parts: Vec<&str> = repo_rel_path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if target_parts.is_empty() {
        return repo_rel_path.to_string();
    }

    let mut common = 0usize;
    while common < cwd_parts.len() && common < target_parts.len() {
        let eq = if cfg!(windows) {
            cwd_parts[common].eq_ignore_ascii_case(target_parts[common])
        } else {
            cwd_parts[common] == target_parts[common]
        };
        if !eq {
            break;
        }
        common += 1;
    }

    let up_count = cwd_parts.len() - common;
    let mut out_parts: Vec<&str> = Vec::with_capacity(up_count + (target_parts.len() - common));
    out_parts.extend(std::iter::repeat_n("..", up_count));
    out_parts.extend_from_slice(&target_parts[common..]);
    let mut joined = out_parts.join("/");
    if trailing_slash && !joined.is_empty() && !joined.ends_with('/') {
        joined.push('/');
    }
    if joined.is_empty() {
        repo_rel_path.to_string()
    } else {
        joined
    }
}

/// Parses `git status --porcelain=v1` stdout into [`DynamicCandidate`]s with status badges.
pub fn parse_git_status_porcelain(output: &str) -> Vec<DynamicCandidate> {
    parse_git_status_porcelain_for_cwd(output, None)
}

/// Parses `git status --porcelain=v1` stdout into [`DynamicCandidate`]s, optionally relativizing
/// repo-root-relative paths against `(repo_root, cwd)`.
pub fn parse_git_status_porcelain_for_cwd(
    output: &str,
    repo_and_cwd: Option<(&Path, &Path)>,
) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    for line in output.lines() {
        if line.len() < 4
            || !line.is_char_boundary(2)
            || !line.is_char_boundary(3)
            || line.as_bytes()[2] != b' '
        {
            continue;
        }
        let status_raw = &line[..2];
        let rest = line[3..].trim();
        if rest.is_empty() {
            continue;
        }
        let path_part = if let Some((_, new_path)) = rest.split_once(" -> ") {
            new_path.trim()
        } else {
            rest
        };
        let cleaned = path_part.trim_matches('"');
        if cleaned.is_empty() {
            continue;
        }
        let display_path = match repo_and_cwd {
            Some((root, cwd)) => relativize_git_repo_path(cleaned, root, cwd),
            None => cleaned.to_string(),
        };
        let badge = status_raw.trim().to_string();
        let description = match status_raw {
            "??" => "Untracked file",
            "M " => "Staged modification",
            " M" => "Modified file",
            "MM" => "Staged & modified",
            "A " | "AM" => "Staged new file",
            "D " | " D" => "Deleted file",
            "R " | "RM" => "Renamed file",
            "UU" | "AA" | "DD" => "Merge conflict",
            _ => "Changed git file",
        };
        out.push(DynamicCandidate {
            label: display_path.clone(),
            insert_text: display_path,
            kind: CompletionKind::File,
            detail: (!badge.is_empty()).then_some(badge),
            description: description.to_string(),
            source_tag: "git",
            append_space: true,
            is_primary: status_raw != "??",
        });
    }
    out
}
