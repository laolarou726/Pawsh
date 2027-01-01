//! Attachable terminal context chips for `pawsh.ai` Multi-Turn Chat (`AiOverlayMode::Chat`).
//!
//! Supported chips:
//! 1. **Selection** — current active terminal selection (`TerminalSessionInspector::selected_text`)
//! 2. **Last command block** — most recent finished OSC 133 command + exit code + bounded output tail
//! 3. **CWD** — active terminal working directory
//! 4. **Git status** — branch + staged/modified/untracked summary fetched **asynchronously off the
//!    UI thread** with a strict 2-second timeout (`kill_on_drop(true)`, local sessions only)
//! 5. **Recent errors** — recent failed OSC 133 command blocks + error-matching output tail
//!
//! **Mandatory P1.5 Secret Redaction**: Every attached chip is scrubbed through
//! [`pawsh_core::SecretRedactor`] before previewing, sending over HTTP, or persisting to disk.

use crate::PLUGIN_ID;
use crate::config::AiConfig;
use crate::i18n::AiKey;
use crate::state::{AiMessage, FailedCommandRecord};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_core::{RedactionCategory, RedactionResult, SessionId};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{ButtonVariant, Chip, ComponentTheme, ControlSize, IconButton, Tone};
use pawsh_ui::{HostActionSink, ICON_SM, IconName, MotionPolicy, WorkspaceRenderView, ui_rem};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;
use zeroize::Zeroizing;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Hard timeout enforced on background `git status` queries so slow network mounts or huge repos
/// can never stall GPUI or tie up Tokio tasks.
pub const GIT_STATUS_TIMEOUT: Duration = Duration::from_secs(2);

/// Maximum character budget per individual attached context chip.
pub const MAX_CHIP_CONTENT_CHARS: usize = 4_000;

/// Maximum changed paths included inside a Git status chip summary.
const MAX_GIT_STATUS_FILES: usize = 20;

/// Interactive context chips attachable to an outbound AI chat message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContextChipKind {
    Selection,
    LastCommandBlock,
    Cwd,
    GitStatus,
    RecentErrors,
}

impl ContextChipKind {
    pub const ALL: [Self; 5] = [
        Self::Selection,
        Self::LastCommandBlock,
        Self::Cwd,
        Self::GitStatus,
        Self::RecentErrors,
    ];

    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::LastCommandBlock => "last_command",
            Self::Cwd => "cwd",
            Self::GitStatus => "git_status",
            Self::RecentErrors => "recent_errors",
        }
    }

    #[inline]
    pub const fn label_key(self) -> AiKey {
        match self {
            Self::Selection => AiKey::ChipSelection,
            Self::LastCommandBlock => AiKey::ChipLastCommand,
            Self::Cwd => AiKey::ChipCwd,
            Self::GitStatus => AiKey::ChipGitStatus,
            Self::RecentErrors => AiKey::ChipRecentErrors,
        }
    }

    #[inline]
    pub const fn unavailable_key(self) -> AiKey {
        match self {
            Self::Selection => AiKey::ChipUnavailableSelection,
            Self::LastCommandBlock => AiKey::ChipUnavailableLastCmd,
            Self::Cwd => AiKey::ChipUnavailableCwd,
            Self::GitStatus => AiKey::ChipUnavailableGit,
            Self::RecentErrors => AiKey::ChipUnavailableErrors,
        }
    }

    #[inline]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Selection => IconName::MousePointerClick,
            Self::LastCommandBlock => IconName::SquareTerminal,
            Self::Cwd => IconName::Folder,
            Self::GitStatus => IconName::GitBranch,
            Self::RecentErrors => IconName::AlertTriangle,
        }
    }
}

/// Captured OSC 133 finished command block metadata for the **Last command block** context chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlockRecord {
    pub session_id: SessionId,
    pub block_id: u64,
    pub command: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub cwd: Option<String>,
    pub output_tail: String,
}

/// Parsed non-blocking `git status --porcelain=v1 --branch` snapshot for a local CWD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitStatusInfo {
    pub cwd: String,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub staged: usize,
    pub modified: usize,
    pub untracked: usize,
    pub changed_files: Vec<String>,
}

impl GitStatusInfo {
    #[inline]
    pub const fn is_clean(&self) -> bool {
        self.staged == 0 && self.modified == 0 && self.untracked == 0
    }

    #[inline]
    pub const fn dirty_total(&self) -> usize {
        self.staged + self.modified + self.untracked
    }

    /// Compact human summary for the chip label (e.g. `main · +2 ~1 ?3`).
    pub fn short_badge(&self, clean_word: &str) -> String {
        let short_branch: String = self.branch.chars().take(18).collect();
        if self.is_clean() {
            format!("{short_branch} ({clean_word})")
        } else {
            let mut parts = Vec::with_capacity(3);
            if self.staged > 0 {
                parts.push(format!("+{}", self.staged));
            }
            if self.modified > 0 {
                parts.push(format!("~{}", self.modified));
            }
            if self.untracked > 0 {
                parts.push(format!("?{}", self.untracked));
            }
            format!("{short_branch} ({})", parts.join(" "))
        }
    }

    /// Detailed multi-line summary formatted for inclusion in an AI chat prompt.
    pub fn format_prompt_block(&self) -> String {
        let mut out = format!("Branch: {}", self.branch);
        if self.ahead > 0 || self.behind > 0 {
            let _ = write!(out, " (ahead {}, behind {})", self.ahead, self.behind);
        }
        let _ = write!(
            out,
            "\nChanges: staged={}, modified={}, untracked={}",
            self.staged, self.modified, self.untracked
        );
        if !self.changed_files.is_empty() {
            out.push_str("\nFiles:\n");
            for line in &self.changed_files {
                out.push_str("  ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.trim_end().to_string()
    }
}

/// Async fetch lifecycle for [`ContextChipKind::GitStatus`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GitStatusState {
    #[default]
    Idle,
    Loading {
        cwd: String,
    },
    Ready(GitStatusInfo),
    Unavailable {
        cwd: String,
        reason: String,
    },
}

/// Set of currently enabled context chips for the user's next chat message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextChipSelection {
    pub enabled: BTreeSet<ContextChipKind>,
}

impl ContextChipSelection {
    pub fn toggle(&mut self, kind: ContextChipKind) -> bool {
        if self.enabled.contains(&kind) {
            self.enabled.remove(&kind);
            false
        } else {
            self.enabled.insert(kind);
            true
        }
    }

    #[inline]
    pub fn is_enabled(&self, kind: ContextChipKind) -> bool {
        self.enabled.contains(&kind)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.enabled.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.enabled.is_empty()
    }
}

/// Live terminal context inputs captured from the active session to populate context chips.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextSnapshot {
    pub selection: Option<String>,
    pub last_command_block: Option<CommandBlockRecord>,
    pub cwd: Option<String>,
    pub git_status: GitStatusState,
    pub recent_errors: Vec<FailedCommandRecord>,
    pub output_error_tail: Option<String>,
    pub is_local_session: bool,
}

impl ContextSnapshot {
    /// Returns `true` when `kind` currently has non-empty context available to attach.
    pub fn is_available(&self, kind: ContextChipKind) -> bool {
        match kind {
            ContextChipKind::Selection => self
                .selection
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            ContextChipKind::LastCommandBlock => self.last_command_block.is_some(),
            ContextChipKind::Cwd => self.cwd.as_deref().is_some_and(|s| !s.trim().is_empty()),
            ContextChipKind::GitStatus => matches!(self.git_status, GitStatusState::Ready(_)),
            ContextChipKind::RecentErrors => {
                !self.recent_errors.is_empty()
                    || self
                        .output_error_tail
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
            }
        }
    }

    /// Extracts the raw (pre-redaction) prompt content for a single chip kind.
    fn raw_chip_body(&self, kind: ContextChipKind) -> Option<String> {
        match kind {
            ContextChipKind::Selection => self
                .selection
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            ContextChipKind::LastCommandBlock => self.last_command_block.as_ref().map(|blk| {
                let code_str = blk
                    .exit_code
                    .map_or_else(|| "unknown".to_string(), |c| c.to_string());
                let mut text = format!("Command: {}\nExit Code: {code_str}", blk.command);
                if let Some(cwd) = blk.cwd.as_deref().filter(|s| !s.trim().is_empty()) {
                    let _ = write!(text, "\nCWD: {cwd}");
                }
                if !blk.output_tail.trim().is_empty() {
                    text.push_str("\nOutput:\n");
                    text.push_str(blk.output_tail.trim());
                }
                text
            }),
            ContextChipKind::Cwd => self
                .cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            ContextChipKind::GitStatus => match &self.git_status {
                GitStatusState::Ready(info) => Some(info.format_prompt_block()),
                _ => None,
            },
            ContextChipKind::RecentErrors => {
                let mut sections = Vec::new();
                for rec in &self.recent_errors {
                    let mut entry = format!("$ {} (exit {})", rec.command, rec.exit_code);
                    if !rec.output_tail.trim().is_empty() {
                        entry.push('\n');
                        entry.push_str(rec.output_tail.trim());
                    }
                    sections.push(entry);
                }
                if sections.is_empty()
                    && let Some(err_tail) = self
                        .output_error_tail
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    sections.push(err_tail.to_string());
                }
                if sections.is_empty() {
                    None
                } else {
                    Some(sections.join("\n---\n"))
                }
            }
        }
    }
}

/// Redacted single-chip attachment produced by [`assemble_redacted_context`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedactedContextChip {
    pub kind: ContextChipKind,
    pub content: String,
    pub original_bytes: usize,
    pub redacted_count: usize,
}

/// Combined P1.5-redacted context assembled from all toggled & available chips.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssembledContext {
    pub chips: Vec<RedactedContextChip>,
    pub combined_prompt: String,
    pub redacted_count: usize,
    pub categories: BTreeMap<RedactionCategory, usize>,
}

impl AssembledContext {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }
}

/// Assembles and P1.5-redacts every toggled & available context chip in `selection`.
///
/// Redaction ALWAYS runs BEFORE truncation so secrets straddling a truncation boundary can never
/// leak raw tokens. Raw intermediate buffers are wrapped in [`Zeroizing`].
pub fn assemble_redacted_context(
    cfg: &AiConfig,
    selection: &ContextChipSelection,
    snapshot: &ContextSnapshot,
) -> AssembledContext {
    let redactor = cfg.build_redactor();
    let mut stats = RedactionResult::default();
    let mut chips = Vec::new();
    let mut prompt_blocks = Vec::new();
    let max_chars = cfg.max_output_context_chars.min(MAX_CHIP_CONTENT_CHARS);

    for kind in ContextChipKind::ALL {
        if !selection.is_enabled(kind) {
            continue;
        }
        let Some(raw) = snapshot.raw_chip_body(kind) else {
            continue;
        };
        let raw_buf = Zeroizing::new(raw);
        let original_bytes = raw_buf.len();
        let redacted = redactor.redact_detailed(&raw_buf);
        stats.merge_stats_from(&redacted);
        let clipped = clip_chars_tail(&redacted.text, max_chars);

        let header = match kind {
            ContextChipKind::Selection => "[Attached Terminal Selection]",
            ContextChipKind::LastCommandBlock => "[Attached Last Command Block]",
            ContextChipKind::Cwd => "[Attached Working Directory]",
            ContextChipKind::GitStatus => "[Attached Git Status]",
            ContextChipKind::RecentErrors => "[Attached Recent Errors]",
        };
        prompt_blocks.push(format!("{header}\n{clipped}"));
        chips.push(RedactedContextChip {
            kind,
            content: clipped,
            original_bytes,
            redacted_count: redacted.redacted_count,
        });
    }

    AssembledContext {
        chips,
        combined_prompt: prompt_blocks.join("\n\n"),
        redacted_count: stats.redacted_count,
        categories: stats.categories,
    }
}

/// Extracts recent error-like lines from a raw terminal output tail as fallback when no OSC 133
/// failed command block has been recorded yet.
pub fn extract_error_lines_from_tail(output_tail: &str, max_lines: usize) -> Option<String> {
    let matched: Vec<&str> = output_tail
        .lines()
        .map(str::trim_end)
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("error")
                || lower.contains("fatal")
                || lower.contains("panic")
                || lower.contains("failed")
                || lower.contains("exception")
                || lower.contains("traceback")
                || lower.contains("permission denied")
                || lower.contains("command not found")
        })
        .collect();
    if matched.is_empty() {
        return None;
    }
    let start = matched.len().saturating_sub(max_lines.max(1));
    Some(matched[start..].join("\n"))
}

/// Parses `git status --porcelain=v1 --branch` output into a structured [`GitStatusInfo`].
pub fn parse_git_status_porcelain(cwd: &str, stdout: &str) -> Option<GitStatusInfo> {
    let mut lines = stdout.lines();
    let header = lines.next()?.trim();
    let branch_spec = header.strip_prefix("## ")?;
    let (branch, ahead, behind) = parse_branch_header(branch_spec);

    let mut staged = 0usize;
    let mut modified = 0usize;
    let mut untracked = 0usize;
    let mut changed_files = Vec::new();

    for line in lines {
        if line.len() < 3 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        if x == '?' && y == '?' {
            untracked += 1;
        } else {
            if x != ' ' && x != '?' {
                staged += 1;
            }
            if y != ' ' && y != '?' {
                modified += 1;
            }
        }
        if changed_files.len() < MAX_GIT_STATUS_FILES {
            changed_files.push(line.to_string());
        }
    }

    Some(GitStatusInfo {
        cwd: cwd.to_string(),
        branch,
        ahead,
        behind,
        staged,
        modified,
        untracked,
        changed_files,
    })
}

fn parse_branch_header(spec: &str) -> (String, u32, u32) {
    // Examples:
    // - "main...origin/main [ahead 2, behind 1]"
    // - "HEAD (no branch)"
    // - "No commits yet on main"
    // - "feature/chat"
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let main_part = if let Some(bracket_idx) = spec.find(" [") {
        let meta = spec[bracket_idx + 2..].trim_end_matches(']');
        for chunk in meta.split(',') {
            let trimmed = chunk.trim();
            if let Some(n) = trimmed.strip_prefix("ahead ") {
                ahead = n.trim().parse::<u32>().unwrap_or(0);
            } else if let Some(n) = trimmed.strip_prefix("behind ") {
                behind = n.trim().parse::<u32>().unwrap_or(0);
            }
        }
        &spec[..bracket_idx]
    } else {
        spec
    };

    let branch = if let Some(rest) = main_part.strip_prefix("No commits yet on ") {
        rest.trim().to_string()
    } else if let Some(rest) = main_part.strip_prefix("Initial commit on ") {
        rest.trim().to_string()
    } else if let Some((local, _remote)) = main_part.split_once("...") {
        local.trim().to_string()
    } else {
        main_part.trim().to_string()
    };

    (
        if branch.is_empty() {
            "HEAD".to_string()
        } else {
            branch
        },
        ahead,
        behind,
    )
}

/// Fetches Git repository status asynchronously off the UI thread with a strict timeout.
///
/// Uses `kill_on_drop(true)` so cancelling or timing out terminates the child `git` process
/// immediately without leaving zombie processes.
pub async fn fetch_git_status_async(cwd: &str, timeout: Duration) -> Result<GitStatusInfo, String> {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return Err("empty working directory".to_string());
    }
    let expanded = pawsh_core::fs::expand_tilde(Path::new(trimmed));
    if !expanded.is_dir() {
        return Err("directory does not exist locally".to_string());
    }

    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C")
        .arg(&expanded)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain=v1")
        .arg("--branch")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| "git status timed out".to_string())?
        .map_err(|e| format!("failed to run git: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_line = stderr
            .lines()
            .next()
            .unwrap_or("not a git repository")
            .trim();
        return Err(first_line.to_string());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_git_status_porcelain(trimmed, &stdout)
        .ok_or_else(|| "unexpected git status output".to_string())
}

fn clip_chars_tail(input: &str, max_chars: usize) -> String {
    let total = input.chars().count();
    if total <= max_chars {
        return input.to_string();
    }
    let skip = total - max_chars;
    let tail: String = input.chars().skip(skip).collect();
    format!("...[truncated]...\n{tail}")
}

fn format_compact_bytes(bytes: usize) -> String {
    if bytes >= 1024 {
        let kb = (bytes as f32) / 1024.0;
        format!("{kb:.1} KB")
    } else {
        format!("{bytes} B")
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the interactive attachable context chips bar above the chat composer.
pub fn render_context_chips_bar(
    selection: &ContextChipSelection,
    snapshot: &ContextSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let attached_count = ContextChipKind::ALL
        .iter()
        .filter(|&&k| selection.is_enabled(k) && snapshot.is_available(k))
        .count();

    let mut header = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if ct.high_contrast {
                            ct.text
                        } else {
                            ct.text_muted
                        })
                        .child(view.msg(AiKey::ChipsHeading)),
                )
                .child(if attached_count > 0 {
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(if ct.high_contrast {
                            ct.text
                        } else {
                            ct.text_muted
                        })
                        .child(view.fmt(AiKey::chip_attached_badge(attached_count)))
                        .into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .child(
            IconButton::new("ai-chips-refresh", IconName::RefreshCw, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM)
                .tooltip(view.msg(AiKey::ChipTooltipRefresh))
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::RefreshContextChips)),
        );
    let _ = &mut header;

    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(m.input_gap.min(5.0)));

    for kind in ContextChipKind::ALL {
        let available = snapshot.is_available(kind);
        let active = selection.is_enabled(kind) && available;
        let base_label = view.msg(kind.label_key());
        let chip_label: SharedString = match kind {
            ContextChipKind::Selection => {
                if let Some(sel) = snapshot
                    .selection
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    SharedString::from(format!(
                        "{base_label} ({})",
                        format_compact_bytes(sel.len())
                    ))
                } else {
                    base_label
                }
            }
            ContextChipKind::LastCommandBlock => {
                if let Some(blk) = &snapshot.last_command_block {
                    if let Some(code) = blk.exit_code {
                        SharedString::from(format!(
                            "{base_label} ({})",
                            view.fmt(AiKey::chip_exit_code(code))
                        ))
                    } else {
                        base_label
                    }
                } else {
                    base_label
                }
            }
            ContextChipKind::Cwd => {
                if let Some(cwd) = snapshot.cwd.as_deref().filter(|s| !s.trim().is_empty()) {
                    let leaf = cwd
                        .rsplit(['/', '\\'])
                        .find(|seg| !seg.is_empty())
                        .unwrap_or(cwd);
                    let short: String = leaf.chars().take(16).collect();
                    SharedString::from(format!("{base_label}: {short}"))
                } else {
                    base_label
                }
            }
            ContextChipKind::GitStatus => match &snapshot.git_status {
                GitStatusState::Loading { .. } => view.msg(AiKey::ChipGitLoading),
                GitStatusState::Ready(info) => {
                    let clean_word = view.msg(AiKey::ChipGitClean);
                    SharedString::from(format!("{base_label}: {}", info.short_badge(&clean_word)))
                }
                GitStatusState::Idle | GitStatusState::Unavailable { .. } => base_label,
            },
            ContextChipKind::RecentErrors => {
                if !snapshot.recent_errors.is_empty() {
                    SharedString::from(format!(
                        "{base_label} ({})",
                        view.fmt(AiKey::chip_errors_count(snapshot.recent_errors.len()))
                    ))
                } else if let Some(tail) = snapshot
                    .output_error_tail
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    SharedString::from(format!(
                        "{base_label} ({})",
                        format_compact_bytes(tail.len())
                    ))
                } else {
                    base_label
                }
            }
        };

        let tooltip: SharedString = if available {
            chip_label.clone()
        } else {
            view.msg(kind.unavailable_key())
        };

        let tone = if active {
            if kind == ContextChipKind::RecentErrors {
                Tone::Warning
            } else {
                Tone::Accent
            }
        } else {
            Tone::Neutral
        };

        let chip = Chip::new(
            SharedString::from(format!("ai-ctx-chip-{}", kind.slug())),
            chip_label,
            ct,
        )
        .icon(kind.icon())
        .active(active)
        .bordered(true)
        .tone(tone)
        .size(ControlSize::Xs)
        .max_width(185.0)
        .disabled(!available)
        .tooltip(tooltip)
        .motion(motion)
        .on_click(dispatch(sink, AiMessage::ToggleContextChip(kind)));

        row = row.child(chip);
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(header)
        .child(row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_status_porcelain_across_branch_ahead_behind_dirty_and_clean() {
        let porcelain = "\
## main...origin/main [ahead 2, behind 1]
M  src/lib.rs
 M src/chat.rs
MM src/overlay.rs
?? src/new_file.rs
";
        let info = parse_git_status_porcelain("/repo", porcelain).expect("parse porcelain");
        assert_eq!(info.branch, "main");
        assert_eq!(info.ahead, 2);
        assert_eq!(info.behind, 1);
        assert_eq!(info.staged, 2);
        assert_eq!(info.modified, 2);
        assert_eq!(info.untracked, 1);
        assert!(!info.is_clean());
        assert_eq!(info.dirty_total(), 5);
        assert!(info.short_badge("clean").contains("main"));
        assert!(info.format_prompt_block().contains("src/chat.rs"));

        let clean = parse_git_status_porcelain("/repo", "## No commits yet on feature/p3\n")
            .expect("parse clean unborn");
        assert_eq!(clean.branch, "feature/p3");
        assert!(clean.is_clean());
        assert_eq!(clean.short_badge("clean"), "feature/p3 (clean)");
    }

    #[test]
    fn context_chip_assembly_redacts_secrets_across_all_five_chips() {
        let mut cfg = AiConfig::default();
        cfg.redaction_denylist.push(r"CORP_KEY_[0-9]+".to_string());
        cfg.sanitize();

        let sid = SessionId::new();
        let snapshot = ContextSnapshot {
            selection: Some("export AWS_KEY=AKIAIOSFODNN7EXAMPLE".to_string()),
            last_command_block: Some(CommandBlockRecord {
                session_id: sid,
                block_id: 11,
                command: "curl -H 'Authorization: Bearer tok_secret_live_999' https://api.test"
                    .to_string(),
                exit_code: Some(22),
                duration_ms: 85,
                cwd: Some("/srv/app".to_string()),
                output_tail: "401 Unauthorized CORP_KEY_12345".to_string(),
            }),
            cwd: Some("/home/dev/password=CwdSecret88".to_string()),
            git_status: GitStatusState::Ready(GitStatusInfo {
                cwd: "/home/dev".to_string(),
                branch: "fix/ghp_1234567890abcdefghij1234567890".to_string(),
                ahead: 0,
                behind: 0,
                staged: 1,
                modified: 0,
                untracked: 0,
                changed_files: vec!["M  .env".to_string()],
            }),
            recent_errors: vec![FailedCommandRecord {
                session_id: sid,
                block_id: 10,
                command: "psql postgres://admin:DbSecretPass99@db.internal:5432/prod".to_string(),
                exit_code: 2,
                cwd: Some("/srv/app".to_string()),
                output_tail: "FATAL: password authentication failed".to_string(),
            }],
            output_error_tail: None,
            is_local_session: true,
        };

        let mut selection = ContextChipSelection::default();
        for kind in ContextChipKind::ALL {
            selection.toggle(kind);
        }

        let assembled = assemble_redacted_context(&cfg, &selection, &snapshot);
        assert_eq!(assembled.chips.len(), 5);
        assert!(assembled.redacted_count >= 6);
        for forbidden in [
            "AKIAIOSFODNN7EXAMPLE",
            "tok_secret_live_999",
            "CORP_KEY_12345",
            "CwdSecret88",
            "ghp_1234567890abcdefghij1234567890",
            "DbSecretPass99",
        ] {
            assert!(
                !assembled.combined_prompt.contains(forbidden),
                "assembled context leaked secret: {forbidden}"
            );
        }
    }

    #[tokio::test]
    async fn async_git_status_fetcher_reads_real_repo_and_rejects_non_repo_without_blocking() {
        let tmp = std::env::temp_dir().join(format!(
            "pawsh-ai-git-chip-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp).expect("create temp dir");

        // Non-repo directory returns Err cleanly.
        let non_repo_err =
            fetch_git_status_async(tmp.to_string_lossy().as_ref(), GIT_STATUS_TIMEOUT)
                .await
                .expect_err("non-repo directory should fail");
        assert_ne!(non_repo_err, "");

        // Initialize a real git repo and verify async status parsing.
        let init_ok = tokio::process::Command::new("git")
            .arg("init")
            .arg("-b")
            .arg("main")
            .arg(&tmp)
            .output()
            .await
            .is_ok_and(|o| o.status.success());
        if init_ok {
            std::fs::write(tmp.join("hello.txt"), "world\n").expect("write test file");
            let info = fetch_git_status_async(tmp.to_string_lossy().as_ref(), GIT_STATUS_TIMEOUT)
                .await
                .expect("git status succeeds");
            assert_eq!(info.branch, "main");
            assert_eq!(info.untracked, 1);
            assert!(!info.is_clean());
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
