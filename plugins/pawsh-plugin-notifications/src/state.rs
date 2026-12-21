//! Configuration, trigger evaluation, OSC 9/99/777 rate-limiting & history tracking,
//! formatting helpers, and runtime state for `pawsh.notifications`.

use pawsh_core::{PaneId, SessionId, TabId, global_i18n};
use pawsh_plugin_api::{
    NotificationUrgency, TerminalNotificationPayload, TerminalNotificationSource,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Tag used for test notifications dispatched from Settings or Command Palette.
pub const TEST_NOTIFICATION_TAG: &str = "pawsh.test";

/// Minimum per-session cooldown between consecutive BEL (`\x07`) fallback notifications.
pub const BELL_COOLDOWN: Duration = Duration::from_millis(1_500);

/// Default per-session cooldown (ms) between consecutive OSC 9/99/777 notifications.
pub const DEFAULT_OSC_COOLDOWN_MS: u64 = 1_500;

/// Maximum configurable OSC notification cooldown (60 seconds).
pub const MAX_OSC_COOLDOWN_MS: u64 = 60_000;

/// Minimal anti-storm floor (ms) even for `Critical` urgency notifications.
pub const CRITICAL_OSC_COOLDOWN_FLOOR_MS: u64 = 250;

/// Sliding-window burst cap per session per 60 seconds to prevent runaway script floods.
pub const MAX_OSC_PER_MINUTE: u32 = 20;

/// Quick-select OSC cooldown presets (milliseconds) displayed in Settings.
pub const OSC_COOLDOWN_PRESETS_MS: [u64; 5] = [0, 1_500, 3_000, 5_000, 10_000];

/// Maximum number of recent notifications retained in the in-app history list.
pub const MAX_HISTORY_ENTRIES: usize = 50;

/// Quick-select minimum duration thresholds (seconds) displayed in Settings.
pub const DURATION_PRESETS_SECS: [u32; 6] = [0, 3, 5, 10, 30, 60];

/// Default interactive TUI/pager/remote programs ignored when exiting after long sessions.
pub const DEFAULT_IGNORED_COMMANDS: &[&str] = &[
    "vim", "nvim", "vi", "nano", "less", "more", "man", "top", "htop", "btop", "ssh", "tmux",
    "screen",
];

pub const MAX_COMMAND_PREVIEW_CHARS: usize = 96;
pub const MAX_OSC_TITLE_CHARS: usize = 96;
pub const MAX_OSC_BODY_CHARS: usize = 240;

const fn default_true() -> bool {
    true
}

const fn default_min_duration_secs() -> u32 {
    3
}

const fn default_osc_cooldown_ms() -> u64 {
    DEFAULT_OSC_COOLDOWN_MS
}

const fn default_min_osc_urgency() -> NotificationUrgency {
    NotificationUrgency::Low
}

pub fn default_ignored_commands() -> Vec<String> {
    DEFAULT_IGNORED_COMMANDS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Numeric urgency ordering (`Low = 0 < Normal = 1 < Critical = 2`).
#[inline]
pub const fn urgency_rank(urgency: NotificationUrgency) -> u8 {
    match urgency {
        NotificationUrgency::Low => 0,
        NotificationUrgency::Normal => 1,
        NotificationUrgency::Critical => 2,
    }
}

/// Maps a [`NotificationUrgency`] to its 0-based segmented control index.
#[inline]
pub const fn urgency_index(urgency: NotificationUrgency) -> usize {
    urgency_rank(urgency) as usize
}

/// Maps a 0-based segmented control index back into [`NotificationUrgency`].
#[inline]
pub const fn urgency_from_index(idx: usize) -> Option<NotificationUrgency> {
    match idx {
        0 => Some(NotificationUrgency::Low),
        1 => Some(NotificationUrgency::Normal),
        2 => Some(NotificationUrgency::Critical),
        _ => None,
    }
}

/// Focus condition controlling when a finished command, BEL, or OSC notification emits a native OS alert.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyFocusScope {
    /// Notify when the Pawsh window is unfocused OR the event came from a background tab/pane.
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
    /// Enable forwarding terminal protocol notifications (`OSC 9`, `OSC 99`, `OSC 777`).
    #[serde(default = "default_true")]
    pub notify_on_terminal_osc: bool,
    /// Minimum urgency required for incoming OSC notifications (`Low` / `Normal` / `Critical`).
    #[serde(default = "default_min_osc_urgency")]
    pub min_osc_urgency: NotificationUrgency,
    /// When `true`, `Critical` urgency OSC notifications bypass focus filtering.
    #[serde(default = "default_true")]
    pub critical_always_notify: bool,
    /// Per-session cooldown in milliseconds between consecutive OSC desktop notifications.
    #[serde(default = "default_osc_cooldown_ms")]
    pub osc_cooldown_ms: u64,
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
            notify_on_terminal_osc: true,
            min_osc_urgency: default_min_osc_urgency(),
            critical_always_notify: true,
            osc_cooldown_ms: default_osc_cooldown_ms(),
        }
    }
}

impl NotificationsConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.osc_cooldown_ms = cfg.osc_cooldown_ms.min(MAX_OSC_COOLDOWN_MS);
        cfg
    }

    pub fn to_toml(&self) -> toml::Value {
        let mut copy = self.clone();
        copy.osc_cooldown_ms = copy.osc_cooldown_ms.min(MAX_OSC_COOLDOWN_MS);
        toml::Value::try_from(&copy).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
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

/// Lightweight input record mirroring [`pawsh_plugin_api::HostEvent::TerminalNotification`].
#[derive(Clone, Copy, Debug)]
pub struct TerminalNotificationInput<'a> {
    pub session_id: SessionId,
    pub window_id: Option<u64>,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub session_title: &'a str,
    pub window_focused: bool,
    pub pane_focused: bool,
    pub seq: u64,
    pub notification: &'a TerminalNotificationPayload,
}

/// Evaluated OS notification payload ready to dispatch via GPUI `show_system_notification`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPayload {
    pub tag: String,
    pub title: String,
    pub body: String,
}

/// Classification of an entry stored in the in-app notification history list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationHistoryKind {
    CommandFinished {
        exit_code: Option<i32>,
        duration_ms: u64,
    },
    TerminalBell,
    TerminalOsc {
        source: TerminalNotificationSource,
        urgency: NotificationUrgency,
        protocol_id: Option<String>,
    },
    Test,
}

/// Entry persisted in memory for the in-app notification history list in Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationHistoryEntry {
    pub seq: u64,
    pub tag: String,
    pub kind: NotificationHistoryKind,
    pub title: String,
    pub body: String,
    pub session_id: Option<SessionId>,
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
    pub session_label: String,
    pub timestamp_secs: u64,
}

/// Cached session -> window/tab/pane binding used for BEL/OSC notifications and auto-dismissal.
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
    pub tab_id: Option<TabId>,
    pub pane_id: Option<PaneId>,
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
    SetNotifyOnTerminalOsc(bool),
    SetMinOscUrgency(NotificationUrgency),
    SetCriticalAlwaysNotify(bool),
    SetOscCooldownMs(u64),
    ClearHistory,
    FocusHistoryTarget {
        tab_id: TabId,
        pane_id: PaneId,
    },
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
    pub last_osc_by_session: HashMap<SessionId, Instant>,
    pub osc_minute_window: HashMap<SessionId, (Instant, u32)>,
    pub history: Vec<NotificationHistoryEntry>,
    pub next_seq: u64,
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
        self.last_osc_by_session.clear();
        self.osc_minute_window.clear();
        self.history.clear();
        self.active_tab = None;
        self.active_pane = None;
        self.test_sent_feedback = false;
        self.active_notifications.drain(..).map(|e| e.tag).collect()
    }

    pub fn allocate_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.saturating_add(1);
        self.next_seq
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
        self.track_sent_notification_opt(tag, session_id, Some(tab_id), Some(pane_id));
    }

    pub fn track_sent_notification_opt(
        &mut self,
        tag: String,
        session_id: SessionId,
        tab_id: Option<TabId>,
        pane_id: Option<PaneId>,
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

    /// Prepends a delivered notification into the bounded in-app history list (newest first).
    #[allow(clippy::too_many_arguments)]
    pub fn record_history(
        &mut self,
        tag: String,
        kind: NotificationHistoryKind,
        title: String,
        body: String,
        session_id: Option<SessionId>,
        tab_id: Option<TabId>,
        pane_id: Option<PaneId>,
        session_label: String,
    ) {
        let seq = self.allocate_seq();
        let timestamp_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // Replace existing history item with the same protocol ID tag if Kitty OSC 99 updates it.
        if matches!(
            kind,
            NotificationHistoryKind::TerminalOsc {
                protocol_id: Some(_),
                ..
            }
        ) {
            self.history.retain(|e| e.tag != tag);
        }
        self.history.insert(
            0,
            NotificationHistoryEntry {
                seq,
                tag,
                kind,
                title,
                body,
                session_id,
                tab_id,
                pane_id,
                session_label,
                timestamp_secs,
            },
        );
        if self.history.len() > MAX_HISTORY_ENTRIES {
            self.history.truncate(MAX_HISTORY_ENTRIES);
        }
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    /// Removes and returns all tracked notification tags associated with `tab_id`.
    pub fn take_tags_for_tab(&mut self, tab_id: TabId) -> Vec<String> {
        self.active_tab = Some(tab_id);
        let mut removed = Vec::new();
        self.active_notifications.retain(|entry| {
            if entry.tab_id == Some(tab_id) {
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
            if entry.pane_id == Some(pane_id) {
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
        self.last_osc_by_session.remove(&session_id);
        self.osc_minute_window.remove(&session_id);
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

    /// Enforces per-session cooldown and 60-second burst cap for OSC 9 / 99 / 777 alerts.
    ///
    /// - `Low` and `Normal` urgency alerts obey `config.osc_cooldown_ms`.
    /// - `Critical` urgency alerts bypass long cooldowns down to [`CRITICAL_OSC_COOLDOWN_FLOOR_MS`]
    ///   (or `0ms` if `config.osc_cooldown_ms == 0`) while still respecting [`MAX_OSC_PER_MINUTE`].
    pub fn check_and_record_osc_rate_limit(
        &mut self,
        session_id: SessionId,
        urgency: NotificationUrgency,
        now: Instant,
    ) -> bool {
        let configured_ms = self.config.osc_cooldown_ms.min(MAX_OSC_COOLDOWN_MS);
        let effective_cooldown = match urgency {
            NotificationUrgency::Critical => {
                Duration::from_millis(configured_ms.min(CRITICAL_OSC_COOLDOWN_FLOOR_MS))
            }
            NotificationUrgency::Low | NotificationUrgency::Normal => {
                Duration::from_millis(configured_ms)
            }
        };

        if !effective_cooldown.is_zero()
            && let Some(&prev) = self.last_osc_by_session.get(&session_id)
            && now.saturating_duration_since(prev) < effective_cooldown
        {
            return false;
        }

        let window_entry = self.osc_minute_window.entry(session_id).or_insert((now, 0));
        if now.saturating_duration_since(window_entry.0) >= Duration::from_secs(60) {
            *window_entry = (now, 0);
        }
        if window_entry.1 >= MAX_OSC_PER_MINUTE {
            return false;
        }
        window_entry.1 += 1;
        self.last_osc_by_session.insert(session_id, now);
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

/// Builds a stable notification tag for OSC 9 / 99 / 777 alerts.
///
/// Always begins with `pawsh.` so clicking activates Pawsh, and incorporates Kitty `OSC 99`
/// `i=` protocol identifiers when present so updated notifications replace in-place.
pub fn terminal_notification_tag(
    source: TerminalNotificationSource,
    session_id: SessionId,
    window_id: Option<u64>,
    tab_id: Option<TabId>,
    pane_id: Option<PaneId>,
    protocol_id: Option<&str>,
    seq: u64,
) -> String {
    let src = match source {
        TerminalNotificationSource::Osc9 => "osc9",
        TerminalNotificationSource::Osc99 => "osc99",
        TerminalNotificationSource::Osc777 => "osc777",
    };
    let win = window_id.unwrap_or(0);
    let tab = tab_id.map_or(0, TabId::as_u64);
    let pane = pane_id.map_or(0, PaneId::as_u64);
    if let Some(pid) = protocol_id.map(str::trim).filter(|s| !s.is_empty()) {
        let clean_id: String = pid
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .take(48)
            .collect();
        if !clean_id.is_empty() {
            return format!(
                "pawsh.osc:{src}:{}:{win}:{tab}:{pane}:id:{clean_id}",
                session_id.as_u64()
            );
        }
    }
    format!(
        "pawsh.osc:{src}:{}:{win}:{tab}:{pane}:{seq}",
        session_id.as_u64()
    )
}

/// Normalizes a single program name (strips directory path, quotes, `.exe`/`.cmd`/`.bat`, lowercases).
pub fn normalize_program_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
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

/// Sanitizes arbitrary notification text into a single-line, control-character-free string
/// truncated to `max_chars`.
pub fn sanitize_notification_text(raw: &str, max_chars: usize) -> String {
    let mut collapsed = String::new();
    let mut prev_ws = false;
    for ch in raw.chars() {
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
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut preview: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        preview.push('…');
        preview
    }
}

/// Sanitizes command text to a single-line, control-character-free preview truncated to 96 chars.
pub fn sanitize_command_preview(command: &str) -> String {
    sanitize_notification_text(command, MAX_COMMAND_PREVIEW_CHARS)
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
    if !config
        .focus_scope
        .allows(ev.window_focused, ev.pane_focused)
    {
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
        (Some(_), Some(dur)) => i18n.t_args("notifications.toast.failed_dur", &[("duration", dur)]),
        (Some(_), None) => i18n.t("notifications.toast.failed").into_owned(),
        (None, Some(dur)) => i18n.t_args("notifications.toast.succeeded_dur", &[("duration", dur)]),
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

/// Evaluates whether an incoming `OSC 9`, `OSC 99`, or `OSC 777` terminal notification should
/// be dispatched as a native OS desktop alert under `config`.
pub fn evaluate_terminal_notification(
    config: &NotificationsConfig,
    ev: &TerminalNotificationInput<'_>,
) -> Option<NotificationPayload> {
    if !config.enabled || !config.notify_on_terminal_osc {
        return None;
    }

    let notif = ev.notification;
    if urgency_rank(notif.urgency) < urgency_rank(config.min_osc_urgency) {
        return None;
    }

    let bypass_focus =
        notif.urgency == NotificationUrgency::Critical && config.critical_always_notify;
    if !bypass_focus
        && !config
            .focus_scope
            .allows(ev.window_focused, ev.pane_focused)
    {
        return None;
    }

    let clean_title = notif
        .title
        .as_deref()
        .map(|t| sanitize_notification_text(t, MAX_OSC_TITLE_CHARS))
        .filter(|t| !t.is_empty());
    let clean_body = sanitize_notification_text(&notif.body, MAX_OSC_BODY_CHARS);
    if clean_title.is_none() && clean_body.is_empty() {
        return None;
    }

    let i18n = global_i18n();
    let session_label = ev.session_title.trim();
    let base_title = match clean_title {
        Some(title) => title,
        None if !session_label.is_empty() => i18n.t_args(
            "notifications.toast.osc_title_session",
            &[("session", session_label)],
        ),
        None => i18n.t("notifications.toast.osc_title").into_owned(),
    };
    let title = if notif.urgency == NotificationUrgency::Critical {
        i18n.t_args(
            "notifications.toast.osc_critical_prefix",
            &[("title", &base_title)],
        )
    } else {
        base_title
    };

    let body = if clean_body.is_empty() {
        let fallback_session = if session_label.is_empty() {
            "Pawsh"
        } else {
            session_label
        };
        i18n.t_args(
            "notifications.toast.body_session_only",
            &[("session", fallback_session)],
        )
    } else if !session_label.is_empty()
        && notif.title.as_deref().is_some_and(|t| !t.trim().is_empty())
    {
        i18n.t_args(
            "notifications.toast.osc_body_with_session",
            &[("body", &clean_body), ("session", session_label)],
        )
    } else {
        clean_body
    };

    let tag = terminal_notification_tag(
        notif.source,
        ev.session_id,
        ev.window_id,
        ev.tab_id,
        ev.pane_id,
        notif.id.as_deref(),
        ev.seq,
    );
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
