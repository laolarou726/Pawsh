//! Safe, atomic, previewable migration utility for detecting and cleanly removing
//! legacy Pawsh rc-file shell-integration patches (`# >>> Pawsh OSC 133 Command Blocks >>>`
//! ... `# <<< Pawsh OSC 133 Command Blocks <<<`) when upgrading to zero-rc-edit `auto` mode.
//!
//! All inspection and text removal helpers are pure and tested against isolated temporary
//! directories via [`RcMigrationEnv`]. Disk writes follow symlinks (preserving dotfile managers),
//! preserve Unix file permissions, UTF-8 BOMs, and line endings, and use
//! [`pawsh_core::fs::atomic_write_with_mode`].

use std::io;
use std::path::{Path, PathBuf};

/// Start delimiter written by Pawsh's legacy manual/auto rc-file patcher.
pub const LEGACY_BLOCK_BEGIN: &str = "# >>> Pawsh OSC 133 Command Blocks >>>";
/// End delimiter written by Pawsh's legacy manual/auto rc-file patcher.
pub const LEGACY_BLOCK_END: &str = "# <<< Pawsh OSC 133 Command Blocks <<<";

/// Shell rc file family checked during legacy patch migration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RcFileShell {
    Bash,
    Zsh,
    Fish,
    PowerShell,
}

impl RcFileShell {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bash => "Bash",
            Self::Zsh => "Zsh",
            Self::Fish => "Fish",
            Self::PowerShell => "PowerShell",
        }
    }
}

/// Host filesystem and environment snapshot used for pure, testable rc-file discovery.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RcMigrationEnv {
    pub home_dir: Option<PathBuf>,
    pub documents_dir: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub zdotdir: Option<PathBuf>,
    pub is_windows: bool,
}

impl RcMigrationEnv {
    /// Captures the live host environment. Call off the UI thread when scanning disk.
    pub fn detect_host() -> Self {
        let non_empty_path = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self {
            home_dir: dirs::home_dir(),
            documents_dir: dirs::document_dir(),
            xdg_config_home: non_empty_path("XDG_CONFIG_HOME"),
            zdotdir: non_empty_path("ZDOTDIR"),
            is_windows: cfg!(target_os = "windows"),
        }
    }
}

/// Candidate user rc file discovered from [`RcMigrationEnv`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RcCandidate {
    pub shell: RcFileShell,
    pub label: String,
    pub path: PathBuf,
}

/// Preview entry for a single user rc file containing a legacy Pawsh patch block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyRcMatch {
    pub shell: RcFileShell,
    pub label: String,
    pub path: PathBuf,
    /// Number of lines that will be removed (excluding preserved user lines).
    pub removed_lines: usize,
    /// Number of managed blocks detected inside this file.
    pub block_count: usize,
    /// `true` when an unclosed start marker was found (will be skipped safely, never corrupted).
    pub malformed: bool,
    /// Short preview of the matched block boundaries for user inspection.
    pub preview_snippet: String,
}

/// Read-only preview report produced by [`scan_legacy_rc_patches`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyRcScanReport {
    pub scanned_files: usize,
    pub matches: Vec<LegacyRcMatch>,
    pub read_errors: Vec<(PathBuf, String)>,
}

impl LegacyRcScanReport {
    /// Count of files with clean, safely removable Pawsh rc blocks.
    pub fn removable_count(&self) -> usize {
        self.matches.iter().filter(|m| !m.malformed).count()
    }

    /// Count of files with malformed/unclosed markers that require manual review.
    pub fn malformed_count(&self) -> usize {
        self.matches.iter().filter(|m| m.malformed).count()
    }

    /// Returns `true` when at least one file has a cleanly removable legacy patch.
    pub fn has_removable(&self) -> bool {
        self.removable_count() > 0
    }
}

/// Pure text transformation outcome for removing legacy Pawsh managed blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LegacyBlockRemoval {
    /// Cleanly removed `blocks_removed` managed blocks (`lines_removed` total lines).
    Removed {
        cleaned: String,
        blocks_removed: usize,
        lines_removed: usize,
    },
    /// No Pawsh managed block markers were present.
    NotFound,
    /// An unclosed `# >>> Pawsh OSC 133 Command Blocks >>>` marker was detected; refuse to edit.
    MalformedMarkers,
}

/// Per-file outcome emitted by [`remove_legacy_rc_patches`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LegacyRcRemovalStatus {
    Removed {
        blocks_removed: usize,
        lines_removed: usize,
    },
    AlreadyClean,
    SkippedMalformed,
    Failed(String),
}

/// Per-file result entry in [`LegacyRcRemovalReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyRcFileResult {
    pub shell: RcFileShell,
    pub label: String,
    pub path: PathBuf,
    pub status: LegacyRcRemovalStatus,
}

/// Aggregated report returned by [`remove_legacy_rc_patches`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyRcRemovalReport {
    pub items: Vec<LegacyRcFileResult>,
}

impl LegacyRcRemovalReport {
    pub fn removed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, LegacyRcRemovalStatus::Removed { .. }))
            .count()
    }

    pub fn malformed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, LegacyRcRemovalStatus::SkippedMalformed))
            .count()
    }

    pub fn error_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.status, LegacyRcRemovalStatus::Failed(_)))
            .count()
    }

    pub fn removed_labels(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|i| matches!(i.status, LegacyRcRemovalStatus::Removed { .. }))
            .map(|i| i.label.as_str())
            .collect()
    }

    pub fn first_error(&self) -> Option<(&Path, &str)> {
        self.items.iter().find_map(|item| match &item.status {
            LegacyRcRemovalStatus::Failed(msg) => Some((item.path.as_path(), msg.as_str())),
            _ => None,
        })
    }
}

/// Discovers deduplicated candidate shell rc files for `env`.
pub fn discover_rc_candidates(env: &RcMigrationEnv) -> Vec<RcCandidate> {
    let mut out = Vec::new();
    let mut push_unique = |shell: RcFileShell, label: String, path: PathBuf| {
        if !out.iter().any(|c: &RcCandidate| c.path == path) {
            out.push(RcCandidate { shell, label, path });
        }
    };

    if let Some(ref home) = env.home_dir {
        push_unique(
            RcFileShell::Bash,
            "~/.bashrc".to_string(),
            home.join(".bashrc"),
        );
        push_unique(
            RcFileShell::Bash,
            "~/.bash_profile".to_string(),
            home.join(".bash_profile"),
        );
    }

    if let Some(ref zdotdir) = env.zdotdir {
        push_unique(
            RcFileShell::Zsh,
            "$ZDOTDIR/.zshrc".to_string(),
            zdotdir.join(".zshrc"),
        );
    }
    if let Some(ref home) = env.home_dir {
        push_unique(
            RcFileShell::Zsh,
            "~/.zshrc".to_string(),
            home.join(".zshrc"),
        );
    }

    if let Some(ref xdg) = env.xdg_config_home {
        push_unique(
            RcFileShell::Fish,
            "$XDG_CONFIG_HOME/fish/config.fish".to_string(),
            xdg.join("fish").join("config.fish"),
        );
    } else if let Some(ref home) = env.home_dir {
        push_unique(
            RcFileShell::Fish,
            "~/.config/fish/config.fish".to_string(),
            home.join(".config").join("fish").join("config.fish"),
        );
    }

    if env.is_windows {
        if let Some(docs) = env
            .documents_dir
            .clone()
            .or_else(|| env.home_dir.as_ref().map(|h| h.join("Documents")))
        {
            push_unique(
                RcFileShell::PowerShell,
                "PowerShell 7 ($PROFILE)".to_string(),
                docs.join("PowerShell")
                    .join("Microsoft.PowerShell_profile.ps1"),
            );
            push_unique(
                RcFileShell::PowerShell,
                "Windows PowerShell 5.1 ($PROFILE)".to_string(),
                docs.join("WindowsPowerShell")
                    .join("Microsoft.PowerShell_profile.ps1"),
            );
        }
    } else {
        let base = env
            .xdg_config_home
            .clone()
            .or_else(|| env.home_dir.as_ref().map(|h| h.join(".config")));
        if let Some(cfg_dir) = base {
            push_unique(
                RcFileShell::PowerShell,
                "PowerShell ($PROFILE)".to_string(),
                cfg_dir
                    .join("powershell")
                    .join("Microsoft.PowerShell_profile.ps1"),
            );
        }
    }

    out
}

/// Pure function that removes every Pawsh managed OSC 133 block from `existing`, preserving
/// all surrounding user lines, UTF-8 BOM, line endings (`\r\n` vs `\n`), and trailing newline.
pub fn remove_pawsh_managed_blocks(shell: RcFileShell, existing: &str) -> LegacyBlockRemoval {
    let (has_bom, body) = strip_bom(existing);
    let had_trailing_newline = body.ends_with('\n');
    let eol = detect_line_ending(shell, body);
    let mut lines = split_lines_lossless(body);

    let mut blocks_removed = 0usize;
    let mut lines_removed = 0usize;

    while let Some(begin_idx) = lines.iter().position(|l| l.trim() == LEGACY_BLOCK_BEGIN) {
        let Some(rel_end) = lines[begin_idx + 1..]
            .iter()
            .position(|l| l.trim() == LEGACY_BLOCK_END)
        else {
            return LegacyBlockRemoval::MalformedMarkers;
        };
        let end_idx = begin_idx + 1 + rel_end;
        let block_span_len = end_idx - begin_idx + 1;

        let mut remove_start = begin_idx;
        let mut remove_end = end_idx + 1;

        // Cleanly drop at most one blank separator line adjacent to the removed block so
        // install -> remove round-trips cleanly without leaving stray double blank lines.
        if remove_start > 0 && lines[remove_start - 1].is_empty() {
            remove_start -= 1;
        } else if remove_end < lines.len() && lines[remove_end].is_empty() {
            remove_end += 1;
        }

        lines.drain(remove_start..remove_end);
        blocks_removed += 1;
        lines_removed += block_span_len;
    }

    if blocks_removed == 0 {
        return LegacyBlockRemoval::NotFound;
    }

    if lines.is_empty() {
        let cleaned = if has_bom {
            "\u{feff}".to_string()
        } else {
            String::new()
        };
        return LegacyBlockRemoval::Removed {
            cleaned,
            blocks_removed,
            lines_removed,
        };
    }

    let mut cleaned = String::with_capacity(existing.len());
    if has_bom {
        cleaned.push('\u{feff}');
    }
    cleaned.push_str(&lines.join(eol));
    if had_trailing_newline {
        cleaned.push_str(eol);
    }

    LegacyBlockRemoval::Removed {
        cleaned,
        blocks_removed,
        lines_removed,
    }
}

/// Performs a non-destructive read-only scan of all candidate user rc files to preview which
/// files contain legacy Pawsh shell-integration blocks.
pub fn scan_legacy_rc_patches(env: &RcMigrationEnv) -> LegacyRcScanReport {
    let candidates = discover_rc_candidates(env);
    let mut report = LegacyRcScanReport::default();

    for cand in candidates {
        let content = match std::fs::read_to_string(&cand.path) {
            Ok(text) => {
                report.scanned_files += 1;
                text
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                report.read_errors.push((cand.path, err.to_string()));
                continue;
            }
        };

        match remove_pawsh_managed_blocks(cand.shell, &content) {
            LegacyBlockRemoval::Removed {
                blocks_removed,
                lines_removed,
                ..
            } => {
                report.matches.push(LegacyRcMatch {
                    shell: cand.shell,
                    label: cand.label,
                    path: cand.path,
                    removed_lines: lines_removed,
                    block_count: blocks_removed,
                    malformed: false,
                    preview_snippet: format!(
                        "{LEGACY_BLOCK_BEGIN} … {LEGACY_BLOCK_END} ({lines_removed} lines)"
                    ),
                });
            }
            LegacyBlockRemoval::MalformedMarkers => {
                report.matches.push(LegacyRcMatch {
                    shell: cand.shell,
                    label: cand.label,
                    path: cand.path,
                    removed_lines: 0,
                    block_count: 1,
                    malformed: true,
                    preview_snippet: format!("{LEGACY_BLOCK_BEGIN} (unclosed marker)"),
                });
            }
            LegacyBlockRemoval::NotFound => {}
        }
    }

    report
}

/// Safely and atomically removes all detected legacy Pawsh shell-integration blocks across
/// candidate user rc files, leaving all other rc lines completely untouched.
pub fn remove_legacy_rc_patches(env: &RcMigrationEnv) -> LegacyRcRemovalReport {
    let candidates = discover_rc_candidates(env);
    let mut items = Vec::new();

    for cand in candidates {
        let content = match std::fs::read_to_string(&cand.path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                items.push(LegacyRcFileResult {
                    shell: cand.shell,
                    label: cand.label,
                    path: cand.path,
                    status: LegacyRcRemovalStatus::Failed(err.to_string()),
                });
                continue;
            }
        };

        let status = match remove_pawsh_managed_blocks(cand.shell, &content) {
            LegacyBlockRemoval::Removed {
                cleaned,
                blocks_removed,
                lines_removed,
            } => match write_rc_file_atomic(&cand.path, &cleaned) {
                Ok(()) => LegacyRcRemovalStatus::Removed {
                    blocks_removed,
                    lines_removed,
                },
                Err(err) => LegacyRcRemovalStatus::Failed(err.to_string()),
            },
            LegacyBlockRemoval::NotFound => LegacyRcRemovalStatus::AlreadyClean,
            LegacyBlockRemoval::MalformedMarkers => LegacyRcRemovalStatus::SkippedMalformed,
        };

        if !matches!(status, LegacyRcRemovalStatus::AlreadyClean) {
            items.push(LegacyRcFileResult {
                shell: cand.shell,
                label: cand.label,
                path: cand.path,
                status,
            });
        }
    }

    LegacyRcRemovalReport { items }
}

/// Atomically writes `content` to `path`, following symlinks so dotfile managers remain intact
/// and preserving existing Unix file permissions.
fn write_rc_file_atomic(path: &Path, content: &str) -> io::Result<()> {
    let effective_path = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path)?,
        _ => path.to_path_buf(),
    };

    #[cfg(unix)]
    let existing_mode = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(&effective_path)
            .ok()
            .map(|m| m.permissions().mode())
    };
    #[cfg(not(unix))]
    let existing_mode = None;

    pawsh_core::fs::atomic_write_with_mode(&effective_path, content.as_bytes(), existing_mode)
}

fn strip_bom(input: &str) -> (bool, &str) {
    match input.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, input),
    }
}

fn detect_line_ending(shell: RcFileShell, body: &str) -> &'static str {
    if shell != RcFileShell::PowerShell {
        return "\n";
    }
    if body.contains("\r\n") { "\r\n" } else { "\n" }
}

fn split_lines_lossless(body: &str) -> Vec<&str> {
    if body.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = body
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    if body.ends_with('\n') && lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}
