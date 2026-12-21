//! Configuration, trigger evaluation, formatting helpers, and runtime state for
//! `pawsh.notifications`.

use pawsh_core::{PaneId, SessionId, TabId, global_i18n};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Tag used for test notifications dispatched from Settings or Command Palette.
pub const TEST_NOTIFICATION_TAG: &str = "pawsh.test";

/// Minimum per-session cooldown between consecutive BEL (`\x07`) fallback notifications.
pub const BELL_COOLDOWN: Duration = Duration::from_millis(1_500);

/// Quick-select minimum duration thresholds (seconds) displayed in Settings.
pub const DURATION_PRESETS_SECS: [u32; 6] = [0, 3, 5, 10, 30, 60];

/// Default interactive TUI/pager/remote programs ignored when exiting after long sessions.
pub const DEFAULT_IGNORED_COMMANDS: &[&str] = &[
    "vim", "nvim", "vi", "nano", "less", "more", "man", "top", "htop", "btop", "ssh", "tmux",
    "screen",
];

pub const MAX_COMMAND_PREVIEW_CHARS: usize = 96;

const fn default_true() -> bool {
    true
}

const fn default_min_duration_secs() -> u32 {
    3
}

pub fn default_ignored_commands() -> Vec<String> {
    DEFAULT_IGNORED_COMMANDS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Focus condition controlling when a finished command or BEL emits a native OS notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyFocusScope {
    /// Notify when the Pawsh window is unfocused OR the command finished in a background tab/pane.
    #[default]
    UnfocusedWindowOrTab,
    /// Notify only when the entire Pawsh window is not active.
    UnfocusedWindowOnly,
    /// Always notify even while watching the active pane.
    Always,
}

impl NotifyFocusScope {
    pub const ALL: [Self; 3] = [
        Self::UnfocusedWindowOrTab,
        Self::UnfocusedWindowOnly,
        Self::Always,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::UnfocusedWindowOrTab => 0,
            Self::UnfocusedWindowOnly => 1,
            Self::Always => 2,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::UnfocusedWindowOrTab),
            1 => Some(Self::UnfocusedWindowOnly),
            2 => Some(Self::Always),
            _ => None,
        }
    }

    #[inline]
    pub const fn allows(self, window_focused: bool, pane_focused: bool) -> bool {
        match self {
            Self::UnfocusedWindowOrTab => !window_focused || !pane_focused,
            Self::UnfocusedWindowOnly => !window_focused,
            Self::Always => true,
        }
    }
}

/// Exit status filter controlling which command completion outcomes emit a notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyStatusFilter {
    #[default]
    All,
    FailedOnly,
    SucceededOnly,
}

impl NotifyStatusFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::FailedOnly, Self::SucceededOnly];

    pub const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::FailedOnly => 1,
            Self::SucceededOnly => 2,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::All),
            1 => Some(Self::FailedOnly),
            2 => Some(Self::SucceededOnly),
            _ => None,
        }
    }

    #[inline]
    pub const fn allows(self, exit_code: Option<i32>) -> bool {
        let failed = matches!(exit_code, Some(code) if code != 0);
        match self {
            Self::All => true,
            Self::FailedOnly => failed,
            Self::SucceededOnly => !failed,
        }
    }
}

/// Persisted configuration stored under `[plugins.settings."pawsh.notifications"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub focus_scope: NotifyFocusScope,
    #[serde(default = "default_min_duration_secs")]
    pub min_duration_secs: u32,
    #[serde(default)]
    pub status_filter: NotifyStatusFilter,
    #[serde(default = "default_true")]
    pub include_command_text: bool,
    #[serde(default = "default_true")]
    pub include_exit_code: bool,
    #[serde(default)]
    pub notify_on_bell: bool,
    #[serde(default = "default_ignored_commands")]
    pub ignored_commands: Vec<String>,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            focus_scope: NotifyFocusScope::default(),
            min_duration_secs: default_min_duration_secs(),
            status_filter: NotifyStatusFilter::default(),
            include_command_text: true,
            include_exit_code: true,
            notify_on_bell: false,
            ignored_commands: default_ignored_commands(),
        }
    }
}

impl NotificationsConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Lightweight input record mirroring [`pawsh_plugin_api::HostEvent::CommandFinished`].
#[derive(Clone, Copy, Debug)]
pub struct CommandFinishedInput<'a> {
    pub window_id: u64,
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub block_id: u64,
    pub command: &'a str,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub session_title: &'a str,
    pub window_focused: bool,
    pub pane_focused: bool,
}

/// Evaluated OS notification payload ready to dispatch via GPUI `show_system_notification`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPayload {
    pub tag: String,
    pub title: String,
    pub body: String,
}

/// Cached session -> window/tab/pane binding used for BEL notifications and auto-dismissal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionBinding {
    pub window_id: u64,
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub title: String,
}

/// Active notification tracked for automatic dismissal when the user switches back to its tab/pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveNotificationEntry {
    pub tag: String,
    pub session_id: SessionId,
    pub tab_id: TabId,
    pub pane_id: PaneId,
}

/// Plugin-private UI messages routed through [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationsMessage {
    SetEnabled(bool),
    SetFocusScope(NotifyFocusScope),
    SetStatusFilter(NotifyStatusFilter),
    SetMinDurationSecs(u32),
    SetIncludeCommandText(bool),
    SetIncludeExitCode(bool),
    SetNotifyOnBell(bool),
    FocusIgnoredInput(bool),
    SetIgnoredSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearIgnoredInput,
    SendTestNotification,
    OpenCommandBlocksSettings,
    ResetDefaults,
}

/// Shared synchronized state between `NotificationsPlugin` and `NotificationsUiPlugin`.
#[derive(Clone, Debug, Default)]
pub struct NotificationsState {
    pub active: bool,
    pub config: NotificationsConfig,
    pub sessions: HashMap<SessionId, SessionBinding>,
    pub session_titles: HashMap<SessionId, String>,
    pub active_notifications: Vec<ActiveNotificationEntry>,
    pub last_bell_by_session: HashMap<SessionId, Instant>,
    pub active_tab: Option<TabId>,
    pub active_pane: Option<PaneId>,
    pub total_sent: u64,
    pub test_sent_feedback: bool,
}

impl NotificationsState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = NotificationsConfig::from_toml(raw_config);
        self.active = true;
        self.test_sent_feedback = false;
    }

    pub fn deactivate(&mut self) -> Vec<String> {
        self.active = false;
        self.sessions.clear();
        self.session_titles.clear();
        self.last_bell_by_session.clear();
        self.active_tab = None;
        self.active_pane = None;
        self.test_sent_feedback = false;
        self.active_notifications
            .drain(..)
            .map(|e| e.tag)
            .collect()
    }

    pub fn record_session_binding(
        &mut self,
        session_id: SessionId,
        window_id: u64,
        tab_id: TabId,
        pane_id: PaneId,
        title: &str,
    ) {
        if !title.is_empty() {
            self.session_titles.insert(session_id, title.to_string());
        }
        let resolved_title = if title.is_empty() {
            self.session_titles
                .get(&session_id)
                .cloned()
                .unwrap_or_default()
        } else {
            title.to_string()
        };
        self.sessions.insert(
            session_id,
            SessionBinding {
                window_id,
                tab_id,
                pane_id,
                title: resolved_title,
            },
        );
    }

    pub fn update_session_title(&mut self, session_id: SessionId, title: &str) {
        if title.is_empty() {
            return;
        }
        self.session_titles.insert(session_id, title.to_string());
        if let Some(binding) = self.sessions.get_mut(&session_id) {
            binding.title = title.to_string();
        }
    }

    pub fn track_sent_notification(
        &mut self,
        tag: String,
        session_id: SessionId,
        tab_id: TabId,
        pane_id: PaneId,
    ) {
        self.active_notifications.retain(|e| e.tag != tag);
        self.active_notifications.push(ActiveNotificationEntry {
            tag,
            session_id,
            tab_id,
            pane_id,
        });
        if self.active_notifications.len() > 64 {
            let excess = self.active_notifications.len() - 64;
            self.active_notifications.drain(..excess);
        }
        self.total_sent = self.total_sent.saturating_add(1);
    }

    /// Removes and returns all tracked notification tags associated with `tab_id`.
    pub fn take_tags_for_tab(&mut self, tab_id: TabId) -> Vec<String> {
        self.active_tab = Some(tab_id);
        let mut removed = Vec::new();
        self.active_notifications.retain(|entry| {
            if entry.tab_id == tab_id {
                removed.push(entry.tag.clone());
                false
            } else {
                true
            }
        });
        removed
    }

    /// Removes and returns all tracked notification tags associated with `pane_id`.
    pub fn take_tags_for_pane(&mut self, pane_id: PaneId) -> Vec<String> {
        self.active_pane = Some(pane_id);
        let mut removed = Vec::new();
        self.active_notifications.retain(|entry| {
            if entry.pane_id == pane_id {
                removed.push(entry.tag.clone());
                false
            } else {
                true
            }
        });
        removed
    }

    /// Cleans up all per-session caches and returns tracked notification tags to dismiss.
    pub fn forget_session(&mut self, session_id: SessionId) -> Vec<String> {
        self.sessions.remove(&session_id);
        self.session_titles.remove(&session_id);
        self.last_bell_by_session.remove(&session_id);
        let mut removed = Vec::new();
        self.active_notifications.retain(|entry| {
            if entry.session_id == session_id {
                removed.push(entry.tag.clone());
                false
            } else {
                true
            }
        });
        removed
    }

    /// Checks and updates the per-session 1.5s BEL notification cooldown.
    pub fn check_and_record_bell_cooldown(&mut self, session_id: SessionId, now: Instant) -> bool {
        if let Some(&prev) = self.last_bell_by_session.get(&session_id)
            && now.saturating_duration_since(prev) < BELL_COOLDOWN
        {
            return false;
        }
        self.last_bell_by_session.insert(session_id, now);
        true
    }
}

/// Builds the canonical notification tag parsed by `pawsh-app/src/main.rs` on click.
#[inline]
pub fn command_notification_tag(
    window_id: u64,
    tab_id: TabId,
    pane_id: PaneId,
    block_id: u64,
) -> String {
    format!(
        "pawsh.cmd:{window_id}:{}:{}:{block_id}",
        tab_id.as_u64(),
        pane_id.as_u64()
    )
}

/// Builds the canonical BEL notification tag parsed by `pawsh-app/src/main.rs` on click.
#[inline]
pub fn bell_notification_tag(window_id: u64, tab_id: TabId, pane_id: PaneId) -> String {
    format!(
        "pawsh.bell:{window_id}:{}:{}",
        tab_id.as_u64(),
        pane_id.as_u64()
    )
}

/// Normalizes a single program name (strips directory path, quotes, `.exe`/`.cmd`/`.bat`, lowercases).
pub fn normalize_program_name(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    let basename = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let mut lower = basename.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(stripped) = lower.strip_suffix(suffix)
            && !stripped.is_empty()
        {
            lower = stripped.to_string();
            break;
        }
    }
    lower
}

/// Extracts the normalized primary command token from a shell command line.
///
/// Skips leading environment variable assignments (`FOO=1`) and common thin wrappers
/// (`sudo`, `env`, `command`, `time`, `nohup`, `exec`) to identify the actual program.
pub fn extract_command_program(command: &str) -> Option<String> {
    const WRAPPERS: &[&str] = &["sudo", "env", "command", "time", "nohup", "exec"];

    let mut tokens = command.split_whitespace().peekable();
    while let Some(raw_tok) = tokens.next() {
        let cleaned = raw_tok.trim_matches(|c| matches!(c, '"' | '\'' | '`'));
        if cleaned.is_empty() {
            continue;
        }
        // Skip leading `VAR=value` shell env assignments.
        if let Some(eq_idx) = cleaned.find('=')
            && eq_idx > 0
            && cleaned[..eq_idx]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let prog = normalize_program_name(cleaned);
        if prog.is_empty() {
            continue;
        }
        if WRAPPERS.contains(&prog.as_str()) {
            // Skip flags belonging to wrapper (e.g. `sudo -E -u root nvim`, `env -u FOO vim`).
            while let Some(&next) = tokens.peek() {
                if next == "--" {
                    let _ = tokens.next();
                    break;
                }
                if next.starts_with('-') {
                    let flag = tokens.next().unwrap_or_default();
                    let takes_arg = match prog.as_str() {
                        "sudo" => matches!(
                            flag,
                            "-u" | "-g"
                                | "-C"
                                | "-D"
                                | "-R"
                                | "-T"
                                | "-h"
                                | "-p"
                                | "-r"
                                | "-t"
                                | "-U"
                                | "--user"
                                | "--group"
                                | "--chdir"
                        ),
                        "env" => matches!(flag, "-u" | "-C" | "-S" | "--unset" | "--chdir"),
                        _ => false,
                    };
                    if takes_arg {
                        let _ = tokens.next();
                    }
                } else {
                    break;
                }
            }
            continue;
        }
        return Some(prog);
    }
    None
}

/// Returns `true` if `command`'s primary program matches any entry in `ignored`.
pub fn is_command_ignored(command: &str, ignored: &[String]) -> bool {
    if ignored.is_empty() {
        return false;
    }
    let Some(prog) = extract_command_program(command) else {
        return false;
    };
    ignored
        .iter()
        .map(|entry| normalize_program_name(entry))
        .any(|entry| !entry.is_empty() && entry == prog)
}

/// Parses a comma/whitespace-separated ignored command input string into deduplicated tokens.
pub fn parse_ignored_commands_csv(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in input.split([',', ';', '\n']) {
        let norm = normalize_program_name(raw);
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    out
}

/// Formats an ignored command list as a readable comma-separated string.
pub fn format_ignored_commands_csv(items: &[String]) -> String {
    items.join(", ")
}

/// Formats a process exit code cleanly (decimal for standard codes, uppercase hex for Win32
/// HRESULT/NTSTATUS values `<= -0x10000`).
pub fn format_exit_code(code: i32) -> String {
    if code <= -0x1_0000 {
        format!("0x{:08X}", code.cast_unsigned())
    } else {
        code.to_string()
    }
}

/// Formats finished command duration (`0ms`, `450ms`, `3.2s`, `15s`, `1m 05s`, `1h 02m`).
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 9_950 {
        let tenths = (ms + 50) / 100;
        let secs = tenths / 10;
        let frac = tenths % 10;
        format!("{secs}.{frac}s")
    } else if ms < 59_500 {
        let secs = (ms + 500) / 1_000;
        format!("{secs}s")
    } else if ms < 3_600_000 {
        let total_secs = if ms < 60_000 { 60 } else { ms / 1_000 };
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}m {secs:02}s")
    } else {
        let total_mins = ms / 60_000;
        let hours = total_mins / 60;
        let mins = total_mins % 60;
        format!("{hours}h {mins:02}m")
    }
}

/// Sanitizes command text to a single-line, control-character-free preview truncated to 96 chars.
pub fn sanitize_command_preview(command: &str) -> String {
    let mut collapsed = String::new();
    let mut prev_ws = false;
    for ch in command.chars() {
        if ch.is_control() {
            if !collapsed.is_empty() && !prev_ws {
                collapsed.push(' ');
                prev_ws = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !collapsed.is_empty() && !prev_ws {
                collapsed.push(' ');
                prev_ws = true;
            }
        } else {
            collapsed.push(ch);
            prev_ws = false;
        }
    }
    let trimmed = collapsed.trim();
    if trimmed.chars().count() <= MAX_COMMAND_PREVIEW_CHARS {
        trimmed.to_string()
    } else {
        let mut preview: String = trimmed
            .chars()
            .take(MAX_COMMAND_PREVIEW_CHARS.saturating_sub(1))
            .collect();
        preview.push('…');
        preview
    }
}

/// Evaluates all trigger rules for an OSC 133 `CommandFinished` event and formats the
/// localized notification payload if all filters pass.
pub fn evaluate_command_finished(
    config: &NotificationsConfig,
    ev: &CommandFinishedInput<'_>,
) -> Option<NotificationPayload> {
    if !config.enabled {
        return None;
    }
    if !config.focus_scope.allows(ev.window_focused, ev.pane_focused) {
        return None;
    }
    let min_ms = u64::from(config.min_duration_secs).saturating_mul(1_000);
    if ev.duration_ms < min_ms {
        return None;
    }
    if !config.status_filter.allows(ev.exit_code) {
        return None;
    }
    if is_command_ignored(ev.command, &config.ignored_commands) {
        return None;
    }

    let i18n = global_i18n();
    let failed_code = ev.exit_code.filter(|&c| c != 0);
    let dur_str = (ev.duration_ms > 0).then(|| format_duration_ms(ev.duration_ms));

    let title = match (failed_code, dur_str.as_deref()) {
        (Some(code), Some(dur)) if config.include_exit_code => {
            let code_s = format_exit_code(code);
            i18n.t_args(
                "notifications.toast.failed_code_dur",
                &[("code", &code_s), ("duration", dur)],
            )
        }
        (Some(code), None) if config.include_exit_code => {
            let code_s = format_exit_code(code);
            i18n.t_args("notifications.toast.failed_code", &[("code", &code_s)])
        }
        (Some(_), Some(dur)) => {
            i18n.t_args("notifications.toast.failed_dur", &[("duration", dur)])
        }
        (Some(_), None) => i18n.t("notifications.toast.failed").into_owned(),
        (None, Some(dur)) => {
            i18n.t_args("notifications.toast.succeeded_dur", &[("duration", dur)])
        }
        (None, None) => i18n.t("notifications.toast.succeeded").into_owned(),
    };

    let session_label = if ev.session_title.trim().is_empty() {
        "Pawsh"
    } else {
        ev.session_title.trim()
    };
    let preview = if config.include_command_text {
        sanitize_command_preview(ev.command)
    } else {
        String::new()
    };
    let body = if preview.is_empty() {
        i18n.t_args(
            "notifications.toast.body_session_only",
            &[("session", session_label)],
        )
    } else {
        i18n.t_args(
            "notifications.toast.body_with_cmd",
            &[("command", &preview), ("session", session_label)],
        )
    };

    let tag = command_notification_tag(ev.window_id, ev.tab_id, ev.pane_id, ev.block_id);
    Some(NotificationPayload { tag, title, body })
}

/// Evaluates whether a terminal BEL (`\x07`) should emit a fallback OS notification.
pub fn evaluate_bell(
    config: &NotificationsConfig,
    binding: &SessionBinding,
    window_focused: bool,
    pane_focused: bool,
) -> Option<NotificationPayload> {
    if !config.enabled || !config.notify_on_bell {
        return None;
    }
    if !config.focus_scope.allows(window_focused, pane_focused) {
        return None;
    }
    let i18n = global_i18n();
    let session_label = if binding.title.trim().is_empty() {
        "Pawsh"
    } else {
        binding.title.trim()
    };
    let title = i18n.t("notifications.toast.bell_title").into_owned();
    let body = i18n.t_args(
        "notifications.toast.bell_body",
        &[("session", session_label)],
    );
    let tag = bell_notification_tag(binding.window_id, binding.tab_id, binding.pane_id);
    Some(NotificationPayload { tag, title, body })
}

/// Builds a localized test notification payload for immediate verification.
pub fn build_test_notification() -> NotificationPayload {
    let i18n = global_i18n();
    NotificationPayload {
        tag: TEST_NOTIFICATION_TAG.to_string(),
        title: i18n.t("notifications.toast.test_title").into_owned(),
        body: i18n.t("notifications.toast.test_body").into_owned(),
    }
}
