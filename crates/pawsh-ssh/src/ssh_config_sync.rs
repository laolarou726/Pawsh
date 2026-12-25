//! Lossless two-way OpenSSH client config (`~/.ssh/config` and `Include`d files) writer
//! and external-change reconciler.
//!
//! Preserves comments, blank lines, indentation style, CRLF/LF line endings, inline `#` comments,
//! unknown/custom directives (`ControlMaster`, `SetEnv`, `LocalForward`, `ProxyCommand`, etc.),
//! multi-alias `Host` blocks, and catch-all `Host *` / `Match all` placement.

use crate::agent::SshAgentPreference;
use crate::ssh_config::{
    is_concrete_host_alias, parse_config_line, split_shell_tokens, unquote_single_value,
};
use crate::types::{SshAuthMethod, SshProfile, SshProfileSource};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Managed OpenSSH directives synchronized by Pawsh. All other directives inside a `Host`
/// block are preserved verbatim across updates and renames.
const MANAGED_DIRECTIVES: &[&str] = &[
    "hostname",
    "user",
    "port",
    "identityfile",
    "identitiesonly",
    "identityagent",
    "proxyjump",
    "forwardagent",
    "serveraliveinterval",
    "serveralivecountmax",
];

/// Errors returned while editing or atomically writing an OpenSSH hosts file.
#[derive(Debug, Error)]
pub enum SshConfigSyncError {
    #[error("invalid SSH config Host alias: {0:?}")]
    InvalidAlias(String),
    #[error("I/O error writing SSH config at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Returns `true` if `alias` is a valid concrete OpenSSH `Host` alias token.
pub fn is_valid_ssh_alias(alias: &str) -> bool {
    !alias.is_empty()
        && !alias.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '*' | '?' | '!' | '#' | '"' | '\'' | '=')
        })
}

/// Derives a safe OpenSSH `Host` alias from a profile's display name (falling back to `host`).
pub fn derive_ssh_config_alias(name: &str, host: &str) -> String {
    let from_name = sanitize_alias_candidate(name);
    if !from_name.is_empty() {
        return from_name;
    }
    let from_host = sanitize_alias_candidate(host);
    if !from_host.is_empty() {
        return from_host;
    }
    "host".to_string()
}

fn sanitize_alias_candidate(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_dash = true;
            }
            continue;
        }
        if ch.is_control() || matches!(ch, '*' | '?' | '!' | '#' | '"' | '\'' | '=') {
            continue;
        }
        if pending_dash {
            out.push('-');
            pending_dash = false;
        }
        out.push(ch);
    }
    out.trim_matches('-').to_string()
}

/// Range of lines representing a single `Host` or `Match` block in [`SshConfigDocument`].
#[derive(Clone, Debug)]
struct DocBlock {
    header_line: usize,
    raw_end: usize,
    is_host: bool,
    is_catch_all: bool,
    patterns: Vec<String>,
}

/// Lossless line-oriented representation of an OpenSSH client config file.
#[derive(Clone, Debug)]
pub struct SshConfigDocument {
    lines: Vec<String>,
    line_ending: &'static str,
    trailing_newline: bool,
}

impl SshConfigDocument {
    /// Parses raw OpenSSH config text while preserving exact line endings and trailing newline.
    pub fn parse(contents: &str) -> Self {
        let line_ending = if contents.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let trailing_newline = !contents.is_empty() && contents.ends_with('\n');
        let mut lines = if contents.is_empty() {
            Vec::new()
        } else {
            contents
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
                .collect::<Vec<_>>()
        };
        // Drop the final empty slice produced by a trailing `\n`.
        if trailing_newline && lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        Self {
            lines,
            line_ending,
            trailing_newline,
        }
    }

    /// Loads an existing OpenSSH config file, or returns an empty document on `NotFound`.
    pub fn load_or_empty(path: &Path) -> Result<Self, SshConfigSyncError> {
        match std::fs::read_to_string(path) {
            Ok(contents) => Ok(Self::parse(&contents)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                lines: Vec::new(),
                line_ending: "\n",
                trailing_newline: true,
            }),
            Err(source) => Err(SshConfigSyncError::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Serializes the document back to text preserving original line endings.
    pub fn to_string_lossless(&self) -> String {
        if self.lines.is_empty() {
            return String::new();
        }
        let mut out = self.lines.join(self.line_ending);
        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    fn scan_blocks(&self) -> Vec<DocBlock> {
        let mut headers: Vec<(usize, bool, bool, Vec<String>)> = Vec::new();
        for (idx, line) in self.lines.iter().enumerate() {
            let Some((kw, value)) = parse_config_line(line) else {
                continue;
            };
            let kw_lower = kw.to_ascii_lowercase();
            if kw_lower == "host" {
                let patterns = split_shell_tokens(&value);
                let has_concrete = patterns.iter().any(|p| is_concrete_host_alias(p));
                let is_catch_all = !has_concrete
                    && patterns
                        .iter()
                        .any(|p| !p.starts_with('!') && (p == "*" || p.contains('*')));
                headers.push((idx, true, is_catch_all, patterns));
            } else if kw_lower == "match" {
                let tokens = split_shell_tokens(&value);
                let is_catch_all = tokens.len() == 1 && tokens[0].eq_ignore_ascii_case("all");
                headers.push((idx, false, is_catch_all, tokens));
            }
        }

        let total = self.lines.len();
        headers
            .iter()
            .enumerate()
            .map(|(i, (header_line, is_host, is_catch_all, patterns))| {
                let raw_end = headers.get(i + 1).map_or(total, |next| next.0);
                DocBlock {
                    header_line: *header_line,
                    raw_end,
                    is_host: *is_host,
                    is_catch_all: *is_catch_all,
                    patterns: patterns.clone(),
                }
            })
            .collect()
    }

    fn find_block_by_alias(&self, alias: &str) -> Option<(DocBlock, usize)> {
        self.scan_blocks().into_iter().find_map(|block| {
            if !block.is_host {
                return None;
            }
            let pos = block
                .patterns
                .iter()
                .position(|p| is_concrete_host_alias(p) && p == alias)?;
            Some((block, pos))
        })
    }

    /// Inserts, updates, or renames a concrete `Host` block for `alias` without disturbing
    /// comments, custom directives, sibling aliases, or line endings.
    pub fn upsert_host(
        &mut self,
        alias: &str,
        previous_alias: Option<&str>,
        profile: &SshProfile,
        home_dir: Option<&Path>,
    ) -> Result<(), SshConfigSyncError> {
        if !is_valid_ssh_alias(alias) {
            return Err(SshConfigSyncError::InvalidAlias(alias.to_string()));
        }

        let desired = build_managed_directives(profile, home_dir);

        // Locate existing block by `previous_alias` first (for rename), then by `alias`.
        let matched = previous_alias
            .filter(|prev| is_valid_ssh_alias(prev))
            .and_then(|prev| {
                self.find_block_by_alias(prev)
                    .map(|(b, idx)| (prev, b, idx))
            })
            .or_else(|| {
                self.find_block_by_alias(alias)
                    .map(|(b, idx)| (alias, b, idx))
            });

        if let Some((old_alias, block, alias_pos)) = matched {
            let is_multi_alias = block.patterns.len() > 1;
            if is_multi_alias {
                // Split only the edited alias out of the shared multi-alias `Host` block so
                // sibling aliases keep their original block untouched.
                let indent = detect_block_indent(&self.lines, block.header_line, block.raw_end);
                let content_end =
                    effective_content_end(&self.lines, block.header_line, block.raw_end);
                let custom_lines: Vec<String> = self.lines[block.header_line + 1..content_end]
                    .iter()
                    .filter(|line| {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || trimmed.starts_with('#') {
                            return false;
                        }
                        parse_config_line(line).is_none_or(|(kw, _)| !is_managed_directive(&kw))
                    })
                    .cloned()
                    .collect();

                let mut remaining_patterns = block.patterns.clone();
                remaining_patterns.remove(alias_pos);
                let inline_comment = extract_inline_comment(&self.lines[block.header_line]);
                let updated_header = format_host_header(&remaining_patterns, inline_comment);
                self.lines[block.header_line] = updated_header;

                let mut target_header_line = block.header_line;

                // Ensure the new single-alias block doesn't collide with another existing alias.
                if old_alias != alias
                    && let Some((dup_block, dup_pos)) = self.find_block_by_alias(alias)
                {
                    if dup_block.patterns.len() > 1 {
                        let mut pats = dup_block.patterns;
                        pats.remove(dup_pos);
                        let comment = extract_inline_comment(&self.lines[dup_block.header_line]);
                        self.lines[dup_block.header_line] = format_host_header(&pats, comment);
                    } else {
                        let (removed_start, removed_end) = self.remove_single_block(&dup_block);
                        if removed_end <= target_header_line {
                            target_header_line -= removed_end - removed_start;
                        } else if removed_start < target_header_line {
                            target_header_line = removed_start;
                        }
                    }
                }

                // Re-resolve insertion position after potential dedup removal.
                // Prefer the exact tracked `target_header_line` (which remains valid even when all
                // remaining patterns are wildcards/negations like `Host *` or `Host !excluded`),
                // clamped strictly to `self.lines.len()`.
                let insert_at = remaining_patterns
                    .iter()
                    .find_map(|pat| {
                        is_concrete_host_alias(pat)
                            .then(|| self.find_block_by_alias(pat))
                            .flatten()
                            .filter(|(b, _)| b.header_line == target_header_line)
                    })
                    .map_or(target_header_line, |(b, _)| b.header_line)
                    .min(self.lines.len());
                let mut new_block = Vec::with_capacity(1 + desired.len() + custom_lines.len() + 1);
                new_block.push(format!("Host {alias}"));
                for (key, val) in desired {
                    new_block.push(format!("{indent}{key} {val}"));
                }
                new_block.extend(custom_lines);
                new_block.push(String::new());
                self.lines.splice(insert_at..insert_at, new_block);
                self.trailing_newline = true;
                return Ok(());
            }

            // Single-alias block: update header (preserving inline comment) and patch managed
            // directives in place while keeping comments and custom directives verbatim.
            let header_comment = extract_inline_comment(&self.lines[block.header_line]);
            if old_alias != alias {
                self.lines[block.header_line] =
                    format_host_header(&[alias.to_string()], header_comment);
            }
            self.patch_single_block_directives(block.header_line, block.raw_end, &desired);
            return Ok(());
        }

        // Brand-new Host block: insert before the first catch-all (`Host *` / `Match all`) and
        // its attached leading comment lines, or append at EOF if none exists.
        let mut new_block = Vec::with_capacity(1 + desired.len());
        new_block.push(format!("Host {alias}"));
        for (key, val) in desired {
            new_block.push(format!("    {key} {val}"));
        }

        let catch_all_pos = self
            .scan_blocks()
            .into_iter()
            .find(|b| b.is_catch_all)
            .map(|b| walk_back_attached_comments(&self.lines, b.header_line));

        if let Some(mut insert_at) = catch_all_pos {
            // Avoid double blank lines before the inserted block.
            while insert_at > 0 && self.lines[insert_at - 1].trim().is_empty() {
                insert_at -= 1;
            }
            let mut splice_lines = Vec::with_capacity(new_block.len() + 2);
            if insert_at > 0 {
                splice_lines.push(String::new());
            }
            splice_lines.extend(new_block);
            splice_lines.push(String::new());
            self.lines.splice(insert_at..insert_at, splice_lines);
        } else {
            if !self.lines.is_empty() && !self.lines.last().is_some_and(|l| l.trim().is_empty()) {
                self.lines.push(String::new());
            }
            self.lines.extend(new_block);
        }
        self.trailing_newline = true;
        Ok(())
    }

    /// Removes `alias` from the document. For multi-alias `Host` lines, removes only that alias;
    /// for single-alias blocks, removes the block while keeping leading comments attached to the
    /// following `Host`/`Match` block intact. Returns `true` if the document changed.
    pub fn delete_host(&mut self, alias: &str) -> bool {
        let Some((block, alias_pos)) = self.find_block_by_alias(alias) else {
            return false;
        };
        if block.patterns.len() > 1 {
            let mut remaining = block.patterns;
            remaining.remove(alias_pos);
            let inline_comment = extract_inline_comment(&self.lines[block.header_line]);
            self.lines[block.header_line] = format_host_header(&remaining, inline_comment);
            return true;
        }
        self.remove_single_block(&block);
        true
    }

    fn remove_single_block(&mut self, block: &DocBlock) -> (usize, usize) {
        let start = block.header_line;
        let content_end = effective_content_end(&self.lines, start, block.raw_end);
        let mut remove_start = start;
        let mut remove_end = content_end;

        // Clean up at most one blank separator line so deleting doesn't accumulate double blanks.
        if remove_end < self.lines.len() && self.lines[remove_end].trim().is_empty() {
            remove_end += 1;
        } else if remove_start > 0 && self.lines[remove_start - 1].trim().is_empty() {
            remove_start -= 1;
        }

        self.lines.drain(remove_start..remove_end);
        (remove_start, remove_end)
    }

    fn patch_single_block_directives(
        &mut self,
        header_line: usize,
        raw_end: usize,
        desired: &[(&'static str, String)],
    ) {
        let indent = detect_block_indent(&self.lines, header_line, raw_end);
        let mut handled: Vec<bool> = vec![false; desired.len()];
        let mut remove_indices: Vec<usize> = Vec::new();
        let mut existing_alive_interval_line: Option<usize> = None;

        for (abs_idx, line) in self
            .lines
            .iter_mut()
            .enumerate()
            .take(raw_end)
            .skip(header_line + 1)
        {
            let Some((kw, _)) = parse_config_line(line) else {
                continue;
            };
            let kw_lower = kw.to_ascii_lowercase();
            if !is_managed_directive(&kw_lower) {
                continue;
            }
            if kw_lower == "serveraliveinterval" {
                existing_alive_interval_line = Some(abs_idx);
            }
            let updated_opt = if let Some(pos) = desired
                .iter()
                .position(|(dk, _)| dk.eq_ignore_ascii_case(&kw_lower))
            {
                if handled[pos] {
                    // Deduplicate repeated managed directive inside the same block.
                    remove_indices.push(abs_idx);
                    None
                } else {
                    let inline_comment = extract_inline_comment(line);
                    let leading_ws = leading_whitespace(line);
                    let eff_indent = if leading_ws.is_empty() {
                        indent.as_str()
                    } else {
                        leading_ws
                    };
                    let (dk, ref dv) = desired[pos];
                    let mut updated = format!("{eff_indent}{dk} {dv}");
                    if let Some(comment) = inline_comment {
                        updated.push(' ');
                        updated.push_str(comment);
                    }
                    handled[pos] = true;
                    Some(updated)
                }
            } else if kw_lower == "serveraliveinterval"
                && existing_alive_interval_line == Some(abs_idx)
            {
                // Preserve an explicit existing ServerAliveInterval when the profile keeps the
                // default 30s value.
                None
            } else {
                remove_indices.push(abs_idx);
                None
            };
            if let Some(updated) = updated_opt {
                *line = updated;
            }
        }

        for idx in remove_indices.into_iter().rev() {
            self.lines.remove(idx);
        }

        let new_raw_end = self
            .scan_blocks()
            .into_iter()
            .find(|b| b.header_line == header_line)
            .map_or(self.lines.len(), |b| b.raw_end);
        let insert_at = effective_content_end(&self.lines, header_line, new_raw_end);

        let to_insert: Vec<String> = desired
            .iter()
            .zip(handled)
            .filter(|(_, was_handled)| !was_handled)
            .map(|((dk, dv), _)| format!("{indent}{dk} {dv}"))
            .collect();

        if !to_insert.is_empty() {
            self.lines.splice(insert_at..insert_at, to_insert);
        }
    }

    /// Atomically writes the document to `path`, creating parent directories as needed.
    ///
    /// On Unix, creates missing parent directories with mode `0o700` and writes the file with
    /// mode `0o600`. On Windows, uses a backup-and-rename swap to stay crash-safe when replacing
    /// an existing file.
    pub fn save_to_path(&self, path: &Path) -> Result<(), SshConfigSyncError> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent.exists() {
            std::fs::create_dir_all(parent).map_err(|source| SshConfigSyncError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config");
        let tmp_path = parent.join(format!(
            ".{file_name}.pawsh-tmp-{}-{nanos}",
            std::process::id()
        ));

        let contents = self.to_string_lossless();
        let write_result = (|| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
            }
            file.write_all(contents.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(source) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(SshConfigSyncError::Io {
                path: tmp_path,
                source,
            });
        }

        #[cfg(unix)]
        {
            if let Err(source) = std::fs::rename(&tmp_path, path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(SshConfigSyncError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        }

        #[cfg(not(unix))]
        {
            if path.exists() {
                let backup_path = parent.join(format!(
                    ".{file_name}.pawsh-bak-{}-{nanos}",
                    std::process::id()
                ));
                if let Err(source) = std::fs::rename(path, &backup_path) {
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(SshConfigSyncError::Io {
                        path: path.to_path_buf(),
                        source,
                    });
                }
                if let Err(source) = std::fs::rename(&tmp_path, path) {
                    let _ = std::fs::rename(&backup_path, path);
                    let _ = std::fs::remove_file(&tmp_path);
                    return Err(SshConfigSyncError::Io {
                        path: path.to_path_buf(),
                        source,
                    });
                }
                let _ = std::fs::remove_file(&backup_path);
            } else if let Err(source) = std::fs::rename(&tmp_path, path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(SshConfigSyncError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        }

        Ok(())
    }
}

/// High-level two-way sync operations bridging [`SshProfile`] and OpenSSH config files.
pub struct SshConfigSync;

impl SshConfigSync {
    /// Upserts `profile` into `path` (updating or renaming `previous_alias` if provided) and
    /// returns the finalized OpenSSH `Host` alias written to disk.
    pub fn upsert_profile_to_file(
        path: &Path,
        profile: &SshProfile,
        previous_alias: Option<&str>,
        home_dir: Option<&Path>,
    ) -> Result<String, SshConfigSyncError> {
        let alias = profile
            .ssh_config_alias
            .as_deref()
            .filter(|a| is_valid_ssh_alias(a))
            .map_or_else(
                || derive_ssh_config_alias(&profile.name, &profile.host),
                ToString::to_string,
            );
        let mut doc = SshConfigDocument::load_or_empty(path)?;
        doc.upsert_host(&alias, previous_alias, profile, home_dir)?;
        doc.save_to_path(path)?;
        Ok(alias)
    }

    /// Deletes `alias` from `path` if present. Returns `true` when the file was modified.
    pub fn delete_alias_from_file(path: &Path, alias: &str) -> Result<bool, SshConfigSyncError> {
        if !path.exists() {
            return Ok(false);
        }
        let mut doc = SshConfigDocument::load_or_empty(path)?;
        if !doc.delete_host(alias) {
            return Ok(false);
        }
        doc.save_to_path(path)?;
        Ok(true)
    }

    /// Merges externally loaded OpenSSH fields from `external` into a synced `saved` profile,
    /// strictly preserving Pawsh-only metadata (`id`, `name`, `favorite`, `group`, `color_tag`,
    /// `tags`, `environment`, `proxy`, `reconnect`, `startup_command`, `notes`).
    ///
    /// Returns `true` if any field on `saved` changed.
    pub fn merge_external_into_saved(saved: &mut SshProfile, external: &SshProfile) -> bool {
        let mut changed = false;

        macro_rules! assign_if_changed {
            ($field:ident, $val:expr) => {{
                let next = $val;
                if saved.$field != next {
                    saved.$field = next;
                    changed = true;
                }
            }};
        }

        assign_if_changed!(host, external.host.clone());
        assign_if_changed!(port, external.port);
        assign_if_changed!(username, external.username.clone());
        assign_if_changed!(identity_file, external.identity_file.clone());
        assign_if_changed!(identity_files, external.identity_files.clone());
        assign_if_changed!(certificate_files, external.certificate_files.clone());
        assign_if_changed!(agent, external.agent.clone());
        assign_if_changed!(jump_host, external.jump_host.clone());
        assign_if_changed!(proxy_command, external.proxy_command.clone());
        assign_if_changed!(forward_agent, external.forward_agent);
        assign_if_changed!(forward_x11, external.forward_x11);
        assign_if_changed!(forward_x11_trusted, external.forward_x11_trusted);
        assign_if_changed!(set_env, external.set_env.clone());
        assign_if_changed!(send_env, external.send_env.clone());
        assign_if_changed!(gssapi_authentication, external.gssapi_authentication);
        assign_if_changed!(
            gssapi_delegate_credentials,
            external.gssapi_delegate_credentials
        );
        assign_if_changed!(keepalive_interval_secs, external.keepalive_interval_secs);
        assign_if_changed!(keepalive_max, external.keepalive_max);
        assign_if_changed!(tunnels, external.tunnels.clone());
        assign_if_changed!(ssh_config_alias, external.ssh_config_alias.clone());
        assign_if_changed!(ssh_config_file, external.ssh_config_file.clone());

        // Never clobber Password / HardwareKey when OpenSSH config only reports generic `Auto`.
        match (&saved.auth, &external.auth) {
            (_, SshAuthMethod::PrivateKey { path, .. }) => {
                let next = match &saved.auth {
                    SshAuthMethod::PrivateKey {
                        path: existing,
                        passphrase_protected,
                    } if existing == path => SshAuthMethod::PrivateKey {
                        path: path.clone(),
                        passphrase_protected: *passphrase_protected,
                    },
                    _ => external.auth.clone(),
                };
                if saved.auth != next {
                    saved.auth = next;
                    changed = true;
                }
            }
            (SshAuthMethod::Auto | SshAuthMethod::Agent | SshAuthMethod::PrivateKey { .. }, _) => {
                if matches!(saved.auth, SshAuthMethod::PrivateKey { .. })
                    && external.identity_file.is_none()
                    && saved.auth != SshAuthMethod::Agent
                {
                    saved.auth = SshAuthMethod::Agent;
                    changed = true;
                }
            }
            (
                SshAuthMethod::Password
                | SshAuthMethod::KeyboardInteractive
                | SshAuthMethod::HardwareKey { .. },
                _,
            ) => {}
        }

        if saved.source != SshProfileSource::UserSaved {
            saved.source = SshProfileSource::UserSaved;
            changed = true;
        }
        if !saved.sync_with_ssh_config {
            saved.sync_with_ssh_config = true;
            changed = true;
        }

        changed
    }
}

fn is_managed_directive(kw: &str) -> bool {
    MANAGED_DIRECTIVES
        .iter()
        .any(|m| m.eq_ignore_ascii_case(kw))
}

fn build_managed_directives(
    profile: &SshProfile,
    home_dir: Option<&Path>,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let host = profile.host.trim();
    if !host.is_empty() {
        out.push(("HostName", host.to_string()));
    }
    let user = profile.username.trim();
    if !user.is_empty() {
        out.push(("User", user.to_string()));
    }
    if profile.port != 22 {
        out.push(("Port", profile.port.to_string()));
    }

    let id_path = match &profile.auth {
        SshAuthMethod::PrivateKey { path, .. }
        | SshAuthMethod::HardwareKey {
            key_path: Some(path),
            ..
        } => Some(path.as_path()),
        _ => profile.identity_file.as_deref(),
    };
    if let Some(p) = id_path {
        let formatted = format_ssh_path(p, home_dir);
        if !formatted.is_empty() {
            out.push(("IdentityFile", formatted));
        }
    }

    if matches!(profile.auth, SshAuthMethod::PrivateKey { .. }) {
        out.push(("IdentitiesOnly", "yes".to_string()));
    }

    match &profile.agent {
        SshAgentPreference::Disabled => {
            out.push(("IdentityAgent", "none".to_string()));
        }
        SshAgentPreference::System => {
            out.push(("IdentityAgent", "SSH_AUTH_SOCK".to_string()));
        }
        SshAgentPreference::CustomPath { path } => {
            let formatted = format_ssh_path(path, home_dir);
            if !formatted.is_empty() {
                out.push(("IdentityAgent", formatted));
            }
        }
        SshAgentPreference::Auto | SshAgentPreference::OnePassword => {}
    }

    if let Some(jump) = profile
        .jump_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push(("ProxyJump", jump.to_string()));
    }

    if profile.forward_agent {
        out.push(("ForwardAgent", "yes".to_string()));
    }

    match profile.keepalive_interval_secs {
        None => out.push(("ServerAliveInterval", "0".to_string())),
        Some(secs) if secs != 30 => out.push(("ServerAliveInterval", secs.to_string())),
        Some(_) => {}
    }

    if let Some(max) = profile.keepalive_max {
        out.push(("ServerAliveCountMax", max.to_string()));
    }

    out
}

/// Formats a filesystem path for OpenSSH config: collapses leading `home_dir` to `~/`,
/// normalizes backslashes to `/` under `~/`, and quotes paths containing whitespace.
fn format_ssh_path(path: &Path, home_dir: Option<&Path>) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let collapsed = if trimmed.starts_with("~/") || trimmed.starts_with("~\\") || trimmed == "~" {
        trimmed.replace('\\', "/")
    } else if let Some(home) = home_dir {
        if let Ok(rel) = path.strip_prefix(home) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str.is_empty() {
                "~".to_string()
            } else {
                format!("~/{rel_str}")
            }
        } else {
            // Also compare normalized string prefix (handles mixed slash styles on Windows).
            let norm_path = trimmed.replace('\\', "/");
            let norm_home = home
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_string();
            if !norm_home.is_empty()
                && let Some(rest) = strip_prefix_platform(&norm_path, &norm_home)
                && (rest.is_empty() || rest.starts_with('/'))
            {
                if rest.is_empty() {
                    "~".to_string()
                } else {
                    format!("~{rest}")
                }
            } else {
                trimmed.to_string()
            }
        }
    } else {
        trimmed.to_string()
    };

    let unquoted = unquote_single_value(&collapsed);
    if unquoted.chars().any(char::is_whitespace) {
        format!("\"{unquoted}\"")
    } else {
        unquoted
    }
}

#[cfg_attr(
    not(any(target_os = "windows", test)),
    allow(
        dead_code,
        reason = "used on Windows and exercised by cross-platform tests"
    )
)]
fn strip_prefix_ascii_case_insensitive<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let head = value.get(..prefix.len())?;
    let tail = value.get(prefix.len()..)?;
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

#[cfg(target_os = "windows")]
fn strip_prefix_platform<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    strip_prefix_ascii_case_insensitive(value, prefix)
}

#[cfg(not(target_os = "windows"))]
fn strip_prefix_platform<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    value.strip_prefix(prefix)
}

/// Walks backwards from `raw_end` past blank lines and `#` comment-only lines so comments
/// introducing the next `Host`/`Match` block are never swallowed by edits or deletions.
fn effective_content_end(lines: &[String], header_line: usize, raw_end: usize) -> usize {
    let mut end = raw_end.min(lines.len());
    let floor = header_line.saturating_add(1);
    while end > floor {
        let trimmed = lines[end - 1].trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

fn walk_back_attached_comments(lines: &[String], header_line: usize) -> usize {
    let mut idx = header_line;
    while idx > 0 && lines[idx - 1].trim().starts_with('#') {
        idx -= 1;
    }
    idx
}

fn detect_block_indent(lines: &[String], header_line: usize, raw_end: usize) -> String {
    for line in &lines[header_line.saturating_add(1)..raw_end.min(lines.len())] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let ws = leading_whitespace(line);
        if !ws.is_empty() {
            return ws.to_string();
        }
        break;
    }
    "    ".to_string()
}

fn leading_whitespace(line: &str) -> &str {
    let end = line
        .char_indices()
        .find(|(_, c)| !c.is_whitespace())
        .map_or(line.len(), |(idx, _)| idx);
    &line[..end]
}

fn extract_inline_comment(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return None;
    }
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                prev_ws = false;
            }
            '"' if !in_single => {
                in_double = !in_double;
                prev_ws = false;
            }
            '#' if !in_single && !in_double && prev_ws => {
                return Some(&line[idx..]);
            }
            c if c.is_ascii_whitespace() => {
                prev_ws = true;
            }
            _ => {
                prev_ws = false;
            }
        }
    }
    None
}

fn format_host_header(patterns: &[String], inline_comment: Option<&str>) -> String {
    let mut header = format!("Host {}", patterns.join(" "));
    if let Some(comment) = inline_comment {
        header.push(' ');
        header.push_str(comment);
    }
    header
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_config::{SshConfigLoader, SshConfigWatchSnapshot};
    use std::fs;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ssh-sync-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_new_host_in_missing_file_and_roundtrip_loader() {
        let dir = unique_temp_dir("create");
        let cfg = dir.join(".ssh").join("config");
        let mut profile = SshProfile::new("prod api", "10.0.1.50", "deploy");
        profile.port = 2222;
        profile.jump_host = Some("bastion.internal".to_string());
        profile.forward_agent = true;
        profile.auth = SshAuthMethod::PrivateKey {
            path: dir.join(".ssh").join("id_ed25519"),
            passphrase_protected: false,
        };
        profile.identity_file = Some(dir.join(".ssh").join("id_ed25519"));

        let alias =
            SshConfigSync::upsert_profile_to_file(&cfg, &profile, None, Some(&dir)).unwrap();
        assert_eq!(alias, "prod-api");
        let text = fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("Host prod-api"));
        assert!(text.contains("IdentityFile ~/.ssh/id_ed25519"));
        assert!(text.contains("IdentitiesOnly yes"));

        let loaded = SshConfigLoader::load_from_path(&cfg).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].ssh_config_alias.as_deref(), Some("prod-api"));
        assert_eq!(loaded[0].host, "10.0.1.50");
        assert_eq!(loaded[0].port, 2222);
        assert_eq!(loaded[0].username, "deploy");
        assert_eq!(loaded[0].jump_host.as_deref(), Some("bastion.internal"));
        assert!(loaded[0].forward_agent);
        assert!(loaded[0].sync_with_ssh_config);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_new_host_before_catch_all_and_its_comments() {
        let input = "\
Host existing
    HostName 10.0.0.1
    User alice

# Global defaults for everything
Host *
    ServerAliveInterval 60
";
        let mut doc = SshConfigDocument::parse(input);
        let profile = SshProfile::new("web1", "10.0.0.2", "ubuntu");
        doc.upsert_host("web1", None, &profile, None).unwrap();
        let out = doc.to_string_lossless();

        let web_pos = out.find("Host web1").unwrap();
        let comment_pos = out.find("# Global defaults").unwrap();
        let star_pos = out.find("Host *").unwrap();
        assert!(web_pos < comment_pos);
        assert!(comment_pos < star_pos);
    }

    #[test]
    fn update_in_place_preserves_crlf_indent_comments_and_custom_directives() {
        let input = "Host app # primary app\r\n  # keep this comment\r\n  HostName 10.0.0.5\r\n  User olduser\r\n  ControlMaster auto\r\n  SetEnv FOO=bar\r\n  LocalForward 8080 127.0.0.1:80\r\n";
        let mut doc = SshConfigDocument::parse(input);
        let mut profile = SshProfile::new("app", "10.0.0.99", "newuser");
        profile.port = 2200;
        doc.upsert_host("app", Some("app"), &profile, None).unwrap();
        let out = doc.to_string_lossless();

        assert!(out.contains("\r\n"));
        assert!(out.contains("Host app # primary app\r\n"));
        assert!(out.contains("  # keep this comment\r\n"));
        assert!(out.contains("  HostName 10.0.0.99\r\n"));
        assert!(out.contains("  User newuser\r\n"));
        assert!(out.contains("  Port 2200\r\n"));
        assert!(out.contains("  ControlMaster auto\r\n"));
        assert!(out.contains("  SetEnv FOO=bar\r\n"));
        assert!(out.contains("  LocalForward 8080 127.0.0.1:80\r\n"));
    }

    #[test]
    fn rename_alias_preserves_inline_comment_and_custom_directives() {
        let input =
            "Host old-web # staging\n    HostName 10.1.0.1\n    User ops\n    Compression yes\n";
        let mut doc = SshConfigDocument::parse(input);
        let profile = SshProfile::new("new-web", "10.1.0.2", "ops");
        doc.upsert_host("new-web", Some("old-web"), &profile, None)
            .unwrap();
        let out = doc.to_string_lossless();
        assert!(out.contains("Host new-web # staging\n"));
        assert!(!out.contains("Host old-web"));
        assert!(out.contains("    HostName 10.1.0.2\n"));
        assert!(out.contains("    Compression yes\n"));
    }

    #[test]
    fn multi_alias_edit_splits_cleanly_and_delete_preserves_sibling() {
        let input = "Host web1 web2 # cluster\n    HostName 10.2.0.1\n    User root\n    ControlPersist 10m\n";
        let mut doc = SshConfigDocument::parse(input);
        let profile = SshProfile::new("web1", "10.2.0.10", "deploy");
        doc.upsert_host("web1", Some("web1"), &profile, None)
            .unwrap();
        let after_edit = doc.to_string_lossless();
        assert!(after_edit.contains("Host web1\n"));
        assert!(after_edit.contains("    HostName 10.2.0.10\n"));
        assert!(after_edit.contains("    ControlPersist 10m\n"));
        assert!(after_edit.contains("Host web2 # cluster\n"));
        assert!(after_edit.contains("    HostName 10.2.0.1\n"));

        // Now delete web2 from a multi-alias block.
        let mut doc2 = SshConfigDocument::parse(input);
        assert!(doc2.delete_host("web2"));
        let after_del = doc2.to_string_lossless();
        assert!(after_del.contains("Host web1 # cluster\n"));
        assert!(!after_del.contains("web2"));
    }

    #[test]
    fn delete_host_preserves_comments_above_next_host() {
        let input = "\
Host first
    HostName 1.1.1.1
    User a

# Comment describing second host
Host second
    HostName 2.2.2.2
    User b
";
        let mut doc = SshConfigDocument::parse(input);
        assert!(doc.delete_host("first"));
        let out = doc.to_string_lossless();
        assert!(!out.contains("Host first"));
        assert!(out.contains("# Comment describing second host\nHost second\n"));
    }

    #[test]
    fn identity_file_with_spaces_quotes_and_collapses_home() {
        let dir = unique_temp_dir("spaces");
        let key_path = dir.join(".ssh").join("my keys").join("prod key");
        let mut profile = SshProfile::new("spaced", "example.com", "alice");
        profile.auth = SshAuthMethod::PrivateKey {
            path: key_path.clone(),
            passphrase_protected: false,
        };
        profile.identity_file = Some(key_path);

        let mut doc = SshConfigDocument::parse("");
        doc.upsert_host("spaced", None, &profile, Some(&dir))
            .unwrap();
        let out = doc.to_string_lossless();
        assert!(out.contains("IdentityFile \"~/.ssh/my keys/prod key\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_and_delete_inside_included_file_and_watch_snapshot_detects_new_files() {
        let dir = unique_temp_dir("include");
        let conf_d = dir.join("config.d");
        fs::create_dir_all(&conf_d).unwrap();
        let main_cfg = dir.join("config");
        let work_cfg = conf_d.join("work.conf");

        fs::write(
            &main_cfg,
            "Include config.d/*.conf\n\nHost home\n    HostName 192.168.1.1\n    User me\n",
        )
        .unwrap();
        fs::write(
            &work_cfg,
            "Host work-box\n    HostName 10.20.0.1\n    User corp\n",
        )
        .unwrap();

        let res = SshConfigLoader::load_with_metadata(&main_cfg).unwrap();
        let snap1 =
            SshConfigWatchSnapshot::capture(&res.main_path, &res.watched_files, &res.watched_dirs);

        let work = res
            .profiles
            .iter()
            .find(|p| p.ssh_config_alias.as_deref() == Some("work-box"))
            .unwrap();
        let work_file = work.ssh_config_file.clone().unwrap();
        assert_eq!(
            fs::canonicalize(&work_file).unwrap(),
            fs::canonicalize(&work_cfg).unwrap()
        );

        let mut updated = work.clone();
        updated.host = "10.20.0.99".to_string();
        SshConfigSync::upsert_profile_to_file(&work_file, &updated, Some("work-box"), None)
            .unwrap();
        assert!(
            fs::read_to_string(&work_cfg)
                .unwrap()
                .contains("10.20.0.99")
        );
        assert!(!fs::read_to_string(&main_cfg).unwrap().contains("work-box"));

        let snap2 =
            SshConfigWatchSnapshot::capture(&res.main_path, &res.watched_files, &res.watched_dirs);
        assert_ne!(snap1, snap2);

        // Adding a new file in config.d/ also changes the snapshot.
        let extra = conf_d.join("extra.conf");
        fs::write(&extra, "Host extra\n    HostName 10.30.0.1\n").unwrap();
        let snap3 =
            SshConfigWatchSnapshot::capture(&res.main_path, &res.watched_files, &res.watched_dirs);
        assert_ne!(snap2, snap3);

        // Deleting from work.conf leaves main config intact.
        assert!(SshConfigSync::delete_alias_from_file(&work_file, "work-box").unwrap());
        assert!(!fs::read_to_string(&work_cfg).unwrap().contains("work-box"));
        assert!(fs::read_to_string(&main_cfg).unwrap().contains("Host home"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_ssh_path_handles_multibyte_utf8_paths_without_panicking() {
        // On Windows, `home_dir` length (`C:\Users\Alice` = 14 bytes) lands inside the multi-byte
        // UTF-8 character `'钥'` (bytes 13..16) of `D:\工作\密钥\id_ed25519`.
        let home = Path::new(r"C:\Users\Alice");
        let cjk_key = Path::new(r"D:\工作\密钥\id_ed25519");

        // Exercise the case-insensitive prefix matcher directly across all platforms.
        assert_eq!(
            strip_prefix_ascii_case_insensitive("D:/工作/密钥/id_ed25519", "C:/Users/Alice"),
            None
        );
        assert_eq!(
            strip_prefix_ascii_case_insensitive("c:/users/张三/.ssh/id_ed25519", "C:/Users/张三"),
            Some("/.ssh/id_ed25519")
        );

        let formatted = format_ssh_path(cjk_key, Some(home));
        assert_eq!(formatted, r"D:\工作\密钥\id_ed25519");

        // Multi-byte home directory + multi-byte key path with spaces on another drive.
        let cjk_home = Path::new(r"C:\Users\张三");
        let cjk_spaced = Path::new(r"E:\服务器 密钥\生产环境_ed25519");
        assert_eq!(
            format_ssh_path(cjk_spaced, Some(cjk_home)),
            "\"E:\\服务器 密钥\\生产环境_ed25519\""
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            format_ssh_path(Path::new(r"c:\users\张三\.ssh\id_ed25519"), Some(cjk_home)),
            "~/.ssh/id_ed25519"
        );

        // End-to-end upsert with PrivateKey + CustomPath agent containing non-ASCII paths.
        let mut doc = SshConfigDocument::parse("");
        let mut profile = SshProfile::new("生产服务器", "10.0.1.10", "deploy");
        profile.auth = SshAuthMethod::PrivateKey {
            path: cjk_key.to_path_buf(),
            passphrase_protected: false,
        };
        profile.identity_file = Some(cjk_key.to_path_buf());
        profile.agent = SshAgentPreference::CustomPath {
            path: PathBuf::from(r"D:\工具\代理\ssh-agent.sock"),
        };
        doc.upsert_host("生产服务器", None, &profile, Some(home))
            .unwrap();
        let out = doc.to_string_lossless();
        assert!(out.contains("Host 生产服务器"));
        assert!(out.contains(r"IdentityFile D:\工作\密钥\id_ed25519"));
        assert!(out.contains(r"IdentityAgent D:\工具\代理\ssh-agent.sock"));
    }

    #[test]
    fn multi_alias_split_with_wildcard_remaining_and_earlier_dup_does_not_panic() {
        // Earlier duplicate `Host new-prod` is longer than the remaining `Host *` block, so stale
        // `block.header_line` (5) would exceed `self.lines.len()` (3) after draining `0..5`.
        let input = "\
Host new-prod
    HostName 10.0.0.1
    User old
    Port 2200

Host * old-prod
    User deploy
    ControlMaster auto
";
        let mut doc = SshConfigDocument::parse(input);
        let profile = SshProfile::new("new-prod", "10.0.0.99", "deploy");
        doc.upsert_host("new-prod", Some("old-prod"), &profile, None)
            .unwrap();
        let out = doc.to_string_lossless();
        let new_pos = out.find("Host new-prod\n").expect("Host new-prod written");
        let star_pos = out.find("Host *\n").expect("Host * preserved");
        assert!(
            new_pos < star_pos,
            "split host block must be inserted before remaining Host * block:\n{out}"
        );
        assert!(out.contains("    HostName 10.0.0.99\n"));
        assert!(out.contains("    ControlMaster auto\n"));
        assert!(!out.contains("old-prod"));
    }
}
