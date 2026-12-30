use crate::commands::CommandId;
use pawsh_config::SidePanelDock;
use pawsh_core::{
    CommandBlockId, ConnectionState, DesktopLiveSettings, Locale, LogLevel, Osc133Marker, PaneId,
    PluginId, RgbColor, SessionId, SessionNotice, SessionTarget, SpatialDirection, SplitDirection,
    SystemHighContrast, TabId, TerminalSize, ThemeTone, TransportControl, TransportPluginEvent,
};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::fmt;
use std::path::PathBuf;

/// Stable identifier for a plugin-contributed modal or popover overlay.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OverlayId(pub String);

impl OverlayId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for OverlayId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for OverlayId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for OverlayId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Anchored insertion slots inside Core's minimal 38px titlebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitlebarSlot {
    Left,
    Right,
}

/// Descriptor for a user-toggleable titlebar toolbar button contributed by Core or a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitlebarButtonDescriptor {
    pub id: String,
    pub owner: PluginId,
    pub slot: TitlebarSlot,
    pub label: String,
    pub icon_path: Option<String>,
}

/// Alignment clusters inside the bottom status bar plugin (`pawsh.status_bar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusAlign {
    Left,
    Right,
}

/// Dock position for workspace accessory bars above or below the terminal viewport
/// (e.g. `pawsh.telemetry`, `pawsh.broadcast`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalBarDock {
    Top,
    Bottom,
}

/// Descriptor for a plugin-contributed tab inside Core's Preferences drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsTabDescriptor {
    pub id: String,
    pub owner: PluginId,
    pub label: String,
    pub icon_path: Option<String>,
    pub priority: i32,
}

/// Semantic tone for an optional trailing status badge on a plugin
/// [`SettingsSubSectionDescriptor`] row inside Preferences sub-menu overviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsBadgeTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

/// Descriptor for a macOS-style secondary sub-menu topic contributed by a plugin settings tab.
///
/// Text fields accept either qualified i18n translation keys or already-localized literal strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsSubSectionDescriptor {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon_path: Option<String>,
    pub badge_text: Option<String>,
    pub badge_tone: SettingsBadgeTone,
    pub keywords: Vec<String>,
}

impl SettingsSubSectionDescriptor {
    /// Creates a new sub-section descriptor with stable slug `id`, display `title`, and
    /// subtitle `description`.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            icon_path: None,
            badge_text: None,
            badge_tone: SettingsBadgeTone::default(),
            keywords: Vec::new(),
        }
    }

    /// Assigns an optional embedded SVG icon asset path (e.g. `IconName::Key.asset_path()`).
    #[must_use]
    pub fn with_icon_path(mut self, icon_path: impl Into<String>) -> Self {
        self.icon_path = Some(icon_path.into());
        self
    }

    /// Attaches a trailing status badge pill with the given semantic [`SettingsBadgeTone`].
    #[must_use]
    pub fn with_badge(mut self, text: impl Into<String>, tone: SettingsBadgeTone) -> Self {
        self.badge_text = Some(text.into());
        self.badge_tone = tone;
        self
    }

    /// Appends a single searchable keyword or i18n key associated with this sub-section.
    #[must_use]
    pub fn with_keyword(mut self, keyword: impl Into<String>) -> Self {
        let kw = keyword.into();
        if !kw.is_empty() {
            self.keywords.push(kw);
        }
        self
    }

    /// Appends multiple searchable keywords or i18n keys associated with this sub-section.
    #[must_use]
    pub fn with_keywords<I, S>(mut self, keywords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for kw in keywords {
            let s = kw.into();
            if !s.is_empty() {
                self.keywords.push(s);
            }
        }
        self
    }
}

/// Structured searchable setting descriptor contributed by a plugin (or Core) for the
/// Preferences global search bar.
///
/// Text fields accept either qualified i18n translation keys (auto-resolved across all
/// locales for bilingual search and displayed in the active locale) or literal text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSearchItem {
    pub tab_id: String,
    pub anchor_id: Option<String>,
    pub title: String,
    pub section: Option<String>,
    pub description: Option<String>,
    pub keywords: Vec<String>,
}

impl SettingsSearchItem {
    /// Creates a new searchable setting entry targeting `tab_id` with the given `title`
    /// (i18n key or literal text).
    #[must_use]
    pub fn new(tab_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            tab_id: tab_id.into(),
            anchor_id: None,
            title: title.into(),
            section: None,
            description: None,
            keywords: Vec::new(),
        }
    }

    /// Assigns an optional section/control anchor ID for jump-to-section highlighting and scrolling.
    #[must_use]
    pub fn with_anchor(mut self, anchor_id: impl Into<String>) -> Self {
        self.anchor_id = Some(anchor_id.into());
        self
    }

    /// Assigns an optional section heading (i18n key or literal text).
    #[must_use]
    pub fn with_section(mut self, section: impl Into<String>) -> Self {
        self.section = Some(section.into());
        self
    }

    /// Assigns an optional description/subtitle (i18n key or literal text).
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Appends a single searchable keyword, option label, or i18n key.
    #[must_use]
    pub fn with_keyword(mut self, keyword: impl Into<String>) -> Self {
        let kw = keyword.into();
        if !kw.is_empty() {
            self.keywords.push(kw);
        }
        self
    }

    /// Appends multiple searchable keywords, option labels, or i18n keys.
    #[must_use]
    pub fn with_keywords<I, S>(mut self, keywords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for kw in keywords {
            let s = kw.into();
            if !s.is_empty() {
                self.keywords.push(s);
            }
        }
        self
    }
}

/// Startup CLI flag declared by a plugin during `init()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliFlagSpec {
    pub flag: &'static str,
    pub takes_value: bool,
    pub help: &'static str,
    pub owner: PluginId,
}

/// Classification of user input sent to the focused terminal pane, used by
/// IntelliSense to distinguish genuine typing intent from navigation, submission,
/// shortcuts, or paste operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerminalInputKind {
    Text,
    Delete,
    Submit,
    Navigation,
    ControlOrPaste,
}

/// Progress indicator state emitted by terminal programs via `OSC 9;4;<state>;<progress>`
/// (ConEmu / Windows Terminal / Ghostty standard).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalProgressState {
    /// Progress indicator hidden / cleared (`state = 0`).
    #[default]
    Hidden,
    /// Normal determinate progress (`state = 1`).
    Normal,
    /// Error state progress (`state = 2`).
    Error,
    /// Indeterminate / busy progress (`state = 3`).
    Indeterminate,
    /// Paused progress (`state = 4`).
    Paused,
}

/// Structured terminal progress update emitted for `OSC 9;4` sequences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalProgressUpdate {
    pub state: TerminalProgressState,
    /// Progress percentage (`0..=100`) when determinate, or `None` for `Hidden`/`Indeterminate`.
    pub progress: Option<u8>,
}

impl TerminalProgressUpdate {
    pub const fn hidden() -> Self {
        Self {
            state: TerminalProgressState::Hidden,
            progress: None,
        }
    }

    pub const fn clamped(self) -> Self {
        let progress = match (self.state, self.progress) {
            (TerminalProgressState::Hidden | TerminalProgressState::Indeterminate, _)
            | (_, None) => None,
            (_, Some(p)) => Some(if p > 100 { 100 } else { p }),
        };
        Self {
            state: self.state,
            progress,
        }
    }
}

/// Protocol origin of a terminal-initiated notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalNotificationSource {
    /// ConEmu / iTerm2 `OSC 9;<message>`.
    #[default]
    Osc9,
    /// Kitty desktop notification protocol `OSC 99;<params>;<payload>`.
    Osc99,
    /// rxvt-unicode / VTE `OSC 777;notify;<title>;<body>`.
    Osc777,
}

/// Urgency level attached to a terminal-initiated notification (e.g. Kitty `OSC 99` `u=`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationUrgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// Structured desktop notification payload parsed from `OSC 9`, `OSC 99`, or `OSC 777`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNotificationPayload {
    pub source: TerminalNotificationSource,
    pub title: Option<String>,
    pub body: String,
    /// Optional protocol notification ID (e.g. Kitty `OSC 99` `i=` identifier).
    pub id: Option<String>,
    pub urgency: NotificationUrgency,
}

/// Maximum UTF-8 byte length carried in [`TerminalLineEvent::text`] to protect plugin dispatch
/// from unbounded single-line PTY output bursts.
pub const MAX_TERMINAL_LINE_EVENT_BYTES: usize = 4096;

/// Bounded completed-line terminal output event consumed by `pawsh.triggers` and `pawsh.recorder`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalLineEvent {
    pub session_id: SessionId,
    pub pane_id: Option<PaneId>,
    /// Monotonic per-session line sequence number.
    pub line_seq: u64,
    /// Optional monotonic scrollback absolute line coordinate corresponding to this line
    /// (suitable for [`HostAction::ScrollSessionToAbsLine`]).
    pub abs_line: Option<u64>,
    /// Plain-text completed line (bounded to [`MAX_TERMINAL_LINE_EVENT_BYTES`]).
    pub text: String,
    /// `true` when `text` was truncated to fit within [`MAX_TERMINAL_LINE_EVENT_BYTES`].
    pub truncated: bool,
    /// Optional bounded raw ANSI bytes for the line when needed by recorders/triggers.
    pub raw_ansi: Option<Vec<u8>>,
    /// `true` when the session was on the alternate screen buffer (e.g. `vim`, `less`, `man`)
    /// when this line was emitted/dispatched.
    pub in_alt_screen: bool,
    /// Unix epoch milliseconds when the line was observed.
    pub timestamp_ms: u64,
}

impl TerminalLineEvent {
    /// Constructs a [`TerminalLineEvent`], safely truncating `text` on a UTF-8 character boundary
    /// if it exceeds [`MAX_TERMINAL_LINE_EVENT_BYTES`].
    pub fn new_bounded(
        session_id: SessionId,
        pane_id: Option<PaneId>,
        line_seq: u64,
        text: &str,
        raw_ansi: Option<Vec<u8>>,
        timestamp_ms: u64,
    ) -> Self {
        let (bounded_text, truncated) = truncate_utf8_bytes(text, MAX_TERMINAL_LINE_EVENT_BYTES);
        let bounded_raw = raw_ansi.map(|mut bytes| {
            if bytes.len() > MAX_TERMINAL_LINE_EVENT_BYTES * 2 {
                bytes.truncate(MAX_TERMINAL_LINE_EVENT_BYTES * 2);
            }
            bytes
        });
        Self {
            session_id,
            pane_id,
            line_seq,
            abs_line: None,
            text: bounded_text,
            truncated,
            raw_ansi: bounded_raw,
            in_alt_screen: false,
            timestamp_ms,
        }
    }

    /// Attaches the monotonic terminal scrollback absolute line coordinate to this event.
    #[must_use]
    pub const fn with_abs_line(mut self, abs_line: u64) -> Self {
        self.abs_line = Some(abs_line);
        self
    }
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

/// Bounded raw terminal I/O chunk event for asciinema v2 (`.cast`) recording (`pawsh.recorder`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRawChunkEvent {
    pub session_id: SessionId,
    /// `true` for terminal output (`"o"`), `false` for user input (`"i"`).
    pub is_output: bool,
    pub bytes: Vec<u8>,
    pub timestamp_ms: u64,
}

/// Structured working directory update parsed from `OSC 7` (`file://<host>/<path>`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionCwdUpdate {
    pub session_id: SessionId,
    pub pane_id: Option<PaneId>,
    /// Decoded working directory path (e.g. `"/srv/app"` or `"C:/Users/dev"`).
    pub cwd: String,
    /// Remote/reported hostname from `OSC 7` (`None` when omitted or `"localhost"`).
    pub hostname: Option<String>,
    /// Original raw `OSC 7` URI string, if available.
    pub raw_uri: Option<String>,
}

impl SessionCwdUpdate {
    /// Parses a standard `OSC 7` payload (`file://host/encoded%20path`, `file:///C:/path`, or
    /// plain path fallback) into a structured [`SessionCwdUpdate`].
    pub fn parse_osc7(
        session_id: SessionId,
        pane_id: Option<PaneId>,
        raw_payload: &str,
    ) -> Option<Self> {
        let trimmed = raw_payload.trim();
        if trimmed.is_empty() {
            return None;
        }

        if let Some(rest) = trimmed
            .strip_prefix("file://")
            .or_else(|| trimmed.strip_prefix("FILE://"))
        {
            let idx = rest.find('/')?;
            let (host_part, path_part) = (&rest[..idx], &rest[idx..]);
            let decoded_path = percent_decode_utf8(path_part);
            // Strip leading `/` before Windows drive letters (`file:///C:/Users` -> `C:/Users`).
            let normalized_path = strip_windows_uri_leading_slash(&decoded_path);
            if normalized_path.is_empty() {
                return None;
            }
            let host_trimmed = host_part.trim();
            let hostname = (!host_trimmed.is_empty()
                && !host_trimmed.eq_ignore_ascii_case("localhost"))
            .then(|| percent_decode_utf8(host_trimmed));

            Some(Self {
                session_id,
                pane_id,
                cwd: normalized_path,
                hostname,
                raw_uri: Some(trimmed.to_string()),
            })
        } else {
            Some(Self {
                session_id,
                pane_id,
                cwd: trimmed.to_string(),
                hostname: None,
                raw_uri: None,
            })
        }
    }
}

fn strip_windows_uri_leading_slash(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        path[1..].to_string()
    } else {
        path.to_string()
    }
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Context passed to pre-execution command interception hooks (e.g. `pawsh.env_isolation`
/// dangerous command guard in production sessions).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandExecutionContext {
    pub session_id: SessionId,
    pub pane_id: Option<PaneId>,
    /// Command line text about to be submitted to the PTY.
    pub command: String,
    /// Current working directory, if known.
    pub cwd: Option<String>,
    /// Transport scheme (`"local"`, `"ssh"`, etc.).
    pub transport_id: String,
    /// Session display label (hostname or shell name).
    pub session_label: String,
    /// Environment isolation tag (`"prod"`, `"staging"`, `"dev"`, etc.), if any.
    pub env_tag: Option<String>,
    /// `true` when the command originated from clipboard paste or snippet insertion.
    pub from_paste: bool,
}

/// Severity level for a pre-execution command guard decision.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum GuardSeverity {
    #[default]
    Warning,
    High,
    Critical,
}

/// Decision returned by [`crate::PawshPlugin::before_command_execute`] or a
/// [`crate::CommandExecutionInterceptor`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CommandInterceptDecision {
    /// Permit the command to execute immediately.
    #[default]
    Allow,
    /// Require explicit user confirmation before submitting the command to the PTY.
    Confirm {
        rule_id: String,
        reason: String,
        matched_pattern: Option<String>,
        severity: GuardSeverity,
        /// Optional confirmation phrase the user must type (e.g. `"prod"` or host name).
        require_typed_confirmation: Option<String>,
    },
    /// Unconditionally block the command from executing.
    Block {
        rule_id: String,
        reason: String,
        severity: GuardSeverity,
    },
}

impl CommandInterceptDecision {
    #[inline]
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    #[inline]
    pub const fn requires_confirmation(&self) -> bool {
        matches!(self, Self::Confirm { .. })
    }

    #[inline]
    pub const fn is_blocked(&self) -> bool {
        matches!(self, Self::Block { .. })
    }

    /// Combines two interception decisions, preserving the stricter one
    /// (`Block` > higher-severity `Confirm` > `Allow`).
    pub fn merge_strictest(self, other: Self) -> Self {
        match (self, other) {
            (
                Self::Block {
                    rule_id: r1,
                    reason: msg1,
                    severity: s1,
                },
                Self::Block {
                    rule_id: r2,
                    reason: msg2,
                    severity: s2,
                },
            ) => {
                if s2 > s1 {
                    Self::Block {
                        rule_id: r2,
                        reason: msg2,
                        severity: s2,
                    }
                } else {
                    Self::Block {
                        rule_id: r1,
                        reason: msg1,
                        severity: s1,
                    }
                }
            }
            (block @ Self::Block { .. }, _) | (_, block @ Self::Block { .. }) => block,
            (c1 @ Self::Confirm { severity: s1, .. }, c2 @ Self::Confirm { severity: s2, .. }) => {
                if s2 > s1 {
                    c2
                } else {
                    c1
                }
            }
            (confirm @ Self::Confirm { .. }, Self::Allow)
            | (Self::Allow, confirm @ Self::Confirm { .. }) => confirm,
            (Self::Allow, Self::Allow) => Self::Allow,
        }
    }
}

/// Non-hot-path lifecycle & workspace events broadcast by Core to active subscribed plugins.
///
/// Raw PTY output streams are NEVER broadcast on `HostEvent`.
#[derive(Clone, Debug)]
pub enum HostEvent {
    SessionOpened {
        session_id: SessionId,
        target: SessionTarget,
    },
    SessionClosed {
        session_id: SessionId,
    },
    SessionStateChanged {
        session_id: SessionId,
        state: ConnectionState,
    },
    SessionTitleChanged {
        session_id: SessionId,
        title: String,
    },
    SessionResized {
        session_id: SessionId,
        size: TerminalSize,
    },
    SessionBell {
        session_id: SessionId,
    },
    SessionTransportEvent(TransportPluginEvent),
    ActiveTabChanged(TabId),
    ActivePaneChanged(PaneId),
    TabOpened {
        tab_id: TabId,
        session_id: SessionId,
    },
    TabClosed {
        tab_id: TabId,
    },
    SessionBackgroundActivity {
        session_id: SessionId,
    },
    CommandFinished {
        window_id: u64,
        tab_id: TabId,
        pane_id: PaneId,
        session_id: SessionId,
        block_id: u64,
        command: String,
        exit_code: Option<i32>,
        duration_ms: u64,
        cwd: Option<String>,
        session_title: String,
        window_focused: bool,
        pane_focused: bool,
    },
    PluginEnabled(PluginId),
    PluginDisabled(PluginId),
    AppearanceChanged,
    TerminalConfigChanged,
    LocaleChanged(Locale),
    SystemAppearanceChanged {
        tone: ThemeTone,
    },
    SystemAccentChanged {
        accent: Option<RgbColor>,
    },
    SystemHighContrastChanged {
        state: SystemHighContrast,
    },
    CwdChanged {
        session_id: SessionId,
        cwd: String,
    },
    CommandBlockUpdated {
        session_id: SessionId,
        block_id: CommandBlockId,
        marker: Osc133Marker,
    },
    ExternalFilesHover {
        pane_id: PaneId,
        session_id: SessionId,
        hovering: bool,
        count: usize,
    },
    ExternalFilesDropped {
        pane_id: PaneId,
        session_id: SessionId,
        paths: Vec<PathBuf>,
    },
    SystemWake,
    NetworkChanged {
        online: bool,
    },
    TerminalInputActivity {
        session_id: SessionId,
        pane_id: PaneId,
        kind: TerminalInputKind,
    },
    CliFlag {
        flag: String,
        value: Option<String>,
    },
    /// Emitted when Core persists user-driven `config.toml` changes (gated by
    /// `HookFlags::ON_CONFIG_SAVED`; omitted on cloud-sync's own writes to prevent sync loops).
    ConfigSaved {
        revision: u64,
    },
    /// Terminal progress indicator update from `OSC 9;4` (gated by `HookFlags::ON_TERMINAL_PROGRESS`).
    TerminalProgressChanged {
        session_id: SessionId,
        pane_id: Option<PaneId>,
        tab_id: Option<TabId>,
        progress: TerminalProgressUpdate,
    },
    /// Terminal-initiated desktop notification from `OSC 9`, `OSC 99`, or `OSC 777`
    /// (gated by `HookFlags::ON_TERMINAL_NOTIFICATION`).
    TerminalNotification {
        session_id: SessionId,
        pane_id: Option<PaneId>,
        tab_id: Option<TabId>,
        window_id: Option<u64>,
        window_focused: bool,
        pane_focused: bool,
        notification: TerminalNotificationPayload,
    },
    /// Bounded completed-line terminal output event (gated by `HookFlags::ON_LINE_OUTPUT`).
    TerminalLineOutput(TerminalLineEvent),
    /// Emitted when a session's active foreground / OSC 133 running command changes
    /// (gated by `HookFlags::ON_COMMAND_BLOCK`; carries untruncated command text).
    SessionRunningCommandChanged {
        session_id: SessionId,
        command: Option<String>,
    },
    /// Structured host + path working directory update parsed from `OSC 7`
    /// (gated by `HookFlags::ON_CWD_CHANGED`).
    SessionCwdUpdated(SessionCwdUpdate),
    /// Emitted when `config.toml` was edited externally and hot-reloaded cleanly
    /// (gated by `HookFlags::ON_CONFIG_RELOADED`).
    ConfigReloadedExternally {
        revision: u64,
    },
    /// Emitted when one or more custom `themes/*.toml` files changed externally on disk
    /// (gated by `HookFlags::ON_CONFIG_RELOADED`).
    ThemesChangedExternally {
        paths: Vec<PathBuf>,
    },
}

/// Unified deferred action bus emitted by Core chrome and any active plugin via `HostActionSink`.
///
/// Using deferred `HostAction`s avoids mutable re-entrancy / `RefCell` borrow panics in GPUI 0.3
/// while keeping Core cleanly decoupled from plugin-private state.
pub enum HostAction {
    // --- Tabs & Sessions ---
    OpenTab(SessionTarget),
    OpenLocalTab,
    CloseTab(TabId),
    CloseTabs(Vec<TabId>),
    SelectTab(TabId),
    ReorderTabs(Vec<TabId>),
    DuplicateTab(TabId),
    SetTabTitle {
        tab_id: TabId,
        title: Option<String>,
    },
    SetTabColor {
        tab_id: TabId,
        color: Option<String>,
    },
    ReconnectSession(SessionId),
    ReconnectActiveSession,
    SendTransportControl {
        session_id: SessionId,
        control: TransportControl,
    },
    /// Updates live runtime settings for an active graphical remote desktop session (VNC/RDP).
    UpdateDesktopLiveSettings {
        session_id: SessionId,
        settings: DesktopLiveSettings,
    },

    // --- Split Pane & Workspace Layout Mutations (consumed by `pawsh.split_panes`) ---
    SplitPane {
        pane_id: PaneId,
        direction: SplitDirection,
        target: SessionTarget,
    },
    SplitActive {
        direction: SplitDirection,
        target: Option<SessionTarget>,
    },
    ClosePane(PaneId),
    FocusPane(PaneId),
    FocusSession {
        tab_id: TabId,
        pane_id: PaneId,
    },
    TogglePaneZoom(PaneId),
    SetSplitRatio {
        tab_id: TabId,
        path: Vec<bool>,
        ratio: f32,
    },
    /// Safely promotes any secondary panes in multi-pane tabs to top-level tabs
    /// (invoked automatically when `pawsh.split_panes` is disabled so zero shells are killed).
    PromoteSplitsToTabs,
    /// Docks an existing terminal/desktop tab (`source_tab_id`) into a 50/50 split adjacent to
    /// `target_pane_id` along `side` without restarting any live sessions.
    DockTabIntoSplit {
        source_tab_id: TabId,
        target_pane_id: PaneId,
        side: SpatialDirection,
    },
    /// Moves an existing split pane (`source_pane_id`) into a 50/50 split adjacent to
    /// `target_pane_id` along `side` without restarting its live session.
    MovePaneIntoSplit {
        source_pane_id: PaneId,
        target_pane_id: PaneId,
        side: SpatialDirection,
    },
    /// Breaks `pane_id` out of a multi-pane tab into a standalone tab, optionally positioned
    /// before or after `target_tab_id`.
    BreakPaneToTab {
        pane_id: PaneId,
        target_tab_id: Option<TabId>,
        place_after: bool,
    },

    // --- Overlays, Popovers & Core Preferences ---
    OpenOverlay(OverlayId),
    CloseOverlay,
    ToggleOverlay(OverlayId),
    OpenPopover(OverlayId),
    ClosePopover,
    TogglePopover(OverlayId),
    ToggleSettings,
    OpenSettingsTab(String),
    CloseSettings,

    // --- Plugin Lifecycle, Config & Appearance ---
    SetPluginEnabled {
        plugin_id: PluginId,
        enabled: bool,
    },
    SavePluginConfig {
        plugin_id: PluginId,
        config: toml::Value,
    },
    /// Applies a merged settings table pulled from a sync provider (atomically persists
    /// `config.toml` preserving local `pawsh.cloud_sync` settings, and live-reloads Core &
    /// active plugins without restarting Pawsh).
    ApplySyncedConfig {
        config: toml::Table,
        reload_custom_themes: bool,
    },
    SetLocale(Locale),
    SetLogLevel(LogLevel),
    /// Toggles Pawsh's opt-in Core MCP server bridge (`pawsh mcp`), persisting to
    /// `[plugins.settings."pawsh.mcp_server"]` and refreshing Preferences UI immediately.
    SetMcpServerEnabled(bool),
    OpenLogsDirectory,
    NotifyAppearanceChanged,
    RefreshWindowSurface,
    RefreshHighlighter,
    RefreshEnvironment,
    RefreshSessionVisuals,
    RefreshSearchOverlay {
        session_id: SessionId,
    },
    RefreshScrollbarStyle,
    ScrollSessionToAbsLine {
        session_id: SessionId,
        abs_line: u64,
    },
    SetSessionScrollOffset {
        session_id: SessionId,
        display_offset: usize,
    },
    NotifyPluginUi,

    // --- Direct Session Input, Broadcast & Command Blocks ---
    SendSessionInput {
        session_id: SessionId,
        bytes: Vec<u8>,
    },
    SendBroadcastInput {
        session_ids: Vec<SessionId>,
        bytes: Vec<u8>,
    },
    ToggleCommandBlock {
        session_id: SessionId,
        block_id: CommandBlockId,
    },
    CopyCommandBlock {
        session_id: SessionId,
        block_id: CommandBlockId,
        copy_output: bool,
    },
    /// Requests re-execution of a specific OSC 133 command block in `session_id`.
    /// Core ALWAYS routes this through the active `ON_COMMAND_INTERCEPT` command guard
    /// (e.g. `pawsh.env_isolation`) before writing a single byte to the PTY/SSH transport.
    RerunCommandBlock {
        session_id: SessionId,
        block_id: CommandBlockId,
    },
    /// Safely inserts `command` into `session_id`'s active prompt WITHOUT executing
    /// (clears stale partial prompt input and respects bracketed paste / multiline safety).
    InsertTerminalCommand {
        session_id: SessionId,
        command: String,
    },
    /// Requests guarded execution of `command` in `session_id` (e.g. from a Runbook step or
    /// the History side panel). Core ALWAYS routes this through the active
    /// `ON_COMMAND_INTERCEPT` command guard (e.g. `pawsh.env_isolation`) and refuses
    /// alternate-screen injection before writing a single byte to the PTY/SSH transport.
    ExecuteGuardedCommand {
        session_id: SessionId,
        command: String,
    },
    /// Displays a non-blocking toast notice inside the workspace viewport.
    ShowNotice {
        session_id: Option<SessionId>,
        notice: SessionNotice,
    },
    /// Sets the horizontal workspace dock edge (`Left` or `Right`) for `plugin_id`'s side panel,
    /// persisting to `config.toml` off the UI thread and refreshing all windows immediately.
    SetPluginPanelDock {
        plugin_id: PluginId,
        dock: SidePanelDock,
    },
    /// Toggles `plugin_id`'s side panel between the `Left` and `Right` workspace edges.
    TogglePluginPanelDock(PluginId),
    ExternalFilesDropped {
        pane_id: PaneId,
        session_id: SessionId,
        paths: Vec<PathBuf>,
    },

    // --- Multi-Window & Plugin Workspace Views (Tunnels / SFTP) ---
    OpenNewWindow,
    /// Open a fresh Pawsh window directly initialized with `SessionTarget` (e.g. from OS quick-launch).
    OpenNewWindowWithTarget(SessionTarget),
    OpenPluginTab {
        plugin_id: PluginId,
        view_id: String,
        title: String,
        icon_path: Option<String>,
        bound_session: Option<SessionId>,
    },
    OpenPluginWindow {
        plugin_id: PluginId,
        view_id: String,
        title: String,
        bound_session: Option<SessionId>,
        width: f32,
        height: f32,
    },
    ClosePluginTab {
        tab_id: TabId,
    },

    // --- Utilities & Window Controls ---
    ResetFontZoom,
    InvokeCommand(CommandId),
    WriteClipboard(String),
    WindowMinimize,
    WindowMaximize,
    WindowClose,

    /// Plugin-private message routed directly to `UiPlugin::handle_message` of `plugin_id`.
    PluginMessage {
        plugin_id: PluginId,
        payload: Box<dyn Any>,
    },
}

impl HostAction {
    /// Helper for constructing a typed [`HostAction::PluginMessage`].
    pub fn plugin_message<T: 'static>(plugin_id: impl Into<PluginId>, payload: T) -> Self {
        Self::PluginMessage {
            plugin_id: plugin_id.into(),
            payload: Box::new(payload),
        }
    }

    /// Helper for constructing [`HostAction::SavePluginConfig`].
    pub fn save_plugin_config(
        plugin_id: impl Into<PluginId>,
        config: impl Into<toml::Value>,
    ) -> Self {
        Self::SavePluginConfig {
            plugin_id: plugin_id.into(),
            config: config.into(),
        }
    }

    /// Serializes `config` into a [`toml::Value`] and wraps it in [`HostAction::SavePluginConfig`].
    pub fn try_save_plugin_config<T: Serialize>(
        plugin_id: impl Into<PluginId>,
        config: &T,
    ) -> Result<Self, toml::ser::Error> {
        toml::Value::try_from(config).map(|value| Self::save_plugin_config(plugin_id, value))
    }

    /// Builds `[HostAction::SavePluginConfig, HostAction::NotifyPluginUi]` for plugin settings
    /// updates that also refresh plugin UI immediately.
    pub fn save_plugin_config_and_notify(
        plugin_id: impl Into<PluginId>,
        config: impl Into<toml::Value>,
    ) -> Vec<Self> {
        vec![
            Self::save_plugin_config(plugin_id, config),
            Self::NotifyPluginUi,
        ]
    }

    /// Helper for constructing [`HostAction::InvokeCommand`].
    pub fn invoke_command(command_id: impl Into<CommandId>) -> Self {
        Self::InvokeCommand(command_id.into())
    }

    /// Helper for constructing [`HostAction::OpenSettingsTab`].
    pub fn open_settings_tab(tab_slug: impl Into<String>) -> Self {
        Self::OpenSettingsTab(tab_slug.into())
    }
}

/// Zero-overhead plugin-scoped factory for constructing [`HostAction`]s without repeating
/// `PluginId::from(PLUGIN_ID)` across every button, toggle, and settings handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PluginActions {
    plugin_id: &'static str,
}

impl PluginActions {
    /// Creates a compile-time action factory scoped to `plugin_id`.
    #[inline]
    pub const fn new(plugin_id: &'static str) -> Self {
        Self { plugin_id }
    }

    /// Returns the raw plugin identifier string.
    #[inline]
    pub const fn plugin_id(self) -> &'static str {
        self.plugin_id
    }

    /// Allocates a [`PluginId`] for this scope.
    #[inline]
    pub fn id(self) -> PluginId {
        PluginId::from(self.plugin_id)
    }

    /// Builds a typed [`HostAction::PluginMessage`] targeting this plugin.
    #[inline]
    pub fn message<T: 'static>(self, payload: T) -> HostAction {
        HostAction::plugin_message(self.plugin_id, payload)
    }

    /// Builds [`HostAction::SavePluginConfig`] targeting this plugin.
    #[inline]
    pub fn save_config(self, config: impl Into<toml::Value>) -> HostAction {
        HostAction::save_plugin_config(self.plugin_id, config)
    }

    /// Serializes `config` into [`toml::Value`] and builds [`HostAction::SavePluginConfig`].
    #[inline]
    pub fn try_save_config<T: Serialize>(self, config: &T) -> Result<HostAction, toml::ser::Error> {
        HostAction::try_save_plugin_config(self.plugin_id, config)
    }

    /// Builds `[HostAction::SavePluginConfig, HostAction::NotifyPluginUi]` targeting this plugin.
    #[inline]
    pub fn save_config_and_notify(self, config: impl Into<toml::Value>) -> Vec<HostAction> {
        HostAction::save_plugin_config_and_notify(self.plugin_id, config)
    }

    /// Builds [`HostAction::OpenOverlay`].
    #[inline]
    pub fn open_overlay(self, overlay_id: impl Into<OverlayId>) -> HostAction {
        let _ = self;
        HostAction::OpenOverlay(overlay_id.into())
    }

    /// Builds [`HostAction::ToggleOverlay`].
    #[inline]
    pub fn toggle_overlay(self, overlay_id: impl Into<OverlayId>) -> HostAction {
        let _ = self;
        HostAction::ToggleOverlay(overlay_id.into())
    }

    /// Builds [`HostAction::OpenPopover`].
    #[inline]
    pub fn open_popover(self, overlay_id: impl Into<OverlayId>) -> HostAction {
        let _ = self;
        HostAction::OpenPopover(overlay_id.into())
    }

    /// Builds [`HostAction::TogglePopover`].
    #[inline]
    pub fn toggle_popover(self, overlay_id: impl Into<OverlayId>) -> HostAction {
        let _ = self;
        HostAction::TogglePopover(overlay_id.into())
    }
}

impl fmt::Debug for HostAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenTab(t) => f.debug_tuple("OpenTab").field(&t.label).finish(),
            Self::OpenLocalTab => f.write_str("OpenLocalTab"),
            Self::CloseTab(id) => f.debug_tuple("CloseTab").field(id).finish(),
            Self::CloseTabs(ids) => f.debug_tuple("CloseTabs").field(&ids.len()).finish(),
            Self::SelectTab(id) => f.debug_tuple("SelectTab").field(id).finish(),
            Self::ReorderTabs(ids) => f.debug_tuple("ReorderTabs").field(&ids.len()).finish(),
            Self::DuplicateTab(id) => f.debug_tuple("DuplicateTab").field(id).finish(),
            Self::SetTabTitle { tab_id, title } => f
                .debug_struct("SetTabTitle")
                .field("tab_id", tab_id)
                .field("title", title)
                .finish(),
            Self::SetTabColor { tab_id, color } => f
                .debug_struct("SetTabColor")
                .field("tab_id", tab_id)
                .field("color", color)
                .finish(),
            Self::ReconnectSession(id) => f.debug_tuple("ReconnectSession").field(id).finish(),
            Self::ReconnectActiveSession => f.write_str("ReconnectActiveSession"),
            Self::SendTransportControl {
                session_id,
                control,
            } => f
                .debug_struct("SendTransportControl")
                .field("session_id", session_id)
                .field("kind", &control.kind)
                .finish(),
            Self::UpdateDesktopLiveSettings {
                session_id,
                settings,
            } => f
                .debug_struct("UpdateDesktopLiveSettings")
                .field("session_id", session_id)
                .field("scaling_mode", &settings.scaling_mode)
                .field("target_fps", &settings.target_fps)
                .field("view_only", &settings.view_only)
                .finish(),
            Self::SplitPane {
                pane_id, direction, ..
            } => f
                .debug_struct("SplitPane")
                .field("pane_id", pane_id)
                .field("direction", direction)
                .finish(),
            Self::SplitActive { direction, .. } => f
                .debug_struct("SplitActive")
                .field("direction", direction)
                .finish(),
            Self::ClosePane(id) => f.debug_tuple("ClosePane").field(id).finish(),
            Self::FocusPane(id) => f.debug_tuple("FocusPane").field(id).finish(),
            Self::FocusSession { tab_id, pane_id } => f
                .debug_struct("FocusSession")
                .field("tab_id", tab_id)
                .field("pane_id", pane_id)
                .finish(),
            Self::TogglePaneZoom(id) => f.debug_tuple("TogglePaneZoom").field(id).finish(),
            Self::SetSplitRatio {
                tab_id,
                path,
                ratio,
            } => f
                .debug_struct("SetSplitRatio")
                .field("tab_id", tab_id)
                .field("path", path)
                .field("ratio", ratio)
                .finish(),
            Self::PromoteSplitsToTabs => f.write_str("PromoteSplitsToTabs"),
            Self::DockTabIntoSplit {
                source_tab_id,
                target_pane_id,
                side,
            } => f
                .debug_struct("DockTabIntoSplit")
                .field("source_tab_id", source_tab_id)
                .field("target_pane_id", target_pane_id)
                .field("side", side)
                .finish(),
            Self::MovePaneIntoSplit {
                source_pane_id,
                target_pane_id,
                side,
            } => f
                .debug_struct("MovePaneIntoSplit")
                .field("source_pane_id", source_pane_id)
                .field("target_pane_id", target_pane_id)
                .field("side", side)
                .finish(),
            Self::BreakPaneToTab {
                pane_id,
                target_tab_id,
                place_after,
            } => f
                .debug_struct("BreakPaneToTab")
                .field("pane_id", pane_id)
                .field("target_tab_id", target_tab_id)
                .field("place_after", place_after)
                .finish(),
            Self::OpenOverlay(id) => f.debug_tuple("OpenOverlay").field(id).finish(),
            Self::CloseOverlay => f.write_str("CloseOverlay"),
            Self::ToggleOverlay(id) => f.debug_tuple("ToggleOverlay").field(id).finish(),
            Self::OpenPopover(id) => f.debug_tuple("OpenPopover").field(id).finish(),
            Self::ClosePopover => f.write_str("ClosePopover"),
            Self::TogglePopover(id) => f.debug_tuple("TogglePopover").field(id).finish(),
            Self::ToggleSettings => f.write_str("ToggleSettings"),
            Self::OpenSettingsTab(tab) => f.debug_tuple("OpenSettingsTab").field(tab).finish(),
            Self::CloseSettings => f.write_str("CloseSettings"),
            Self::SetPluginEnabled { plugin_id, enabled } => f
                .debug_struct("SetPluginEnabled")
                .field("plugin_id", plugin_id)
                .field("enabled", enabled)
                .finish(),
            Self::SavePluginConfig { plugin_id, .. } => f
                .debug_struct("SavePluginConfig")
                .field("plugin_id", plugin_id)
                .finish(),
            Self::ApplySyncedConfig {
                config,
                reload_custom_themes,
            } => f
                .debug_struct("ApplySyncedConfig")
                .field("keys", &config.len())
                .field("reload_custom_themes", reload_custom_themes)
                .finish(),
            Self::SetLocale(loc) => f.debug_tuple("SetLocale").field(loc).finish(),
            Self::SetLogLevel(lvl) => f.debug_tuple("SetLogLevel").field(lvl).finish(),
            Self::SetMcpServerEnabled(enabled) => {
                f.debug_tuple("SetMcpServerEnabled").field(enabled).finish()
            }
            Self::OpenLogsDirectory => f.write_str("OpenLogsDirectory"),
            Self::NotifyAppearanceChanged => f.write_str("NotifyAppearanceChanged"),
            Self::RefreshWindowSurface => f.write_str("RefreshWindowSurface"),
            Self::RefreshHighlighter => f.write_str("RefreshHighlighter"),
            Self::RefreshEnvironment => f.write_str("RefreshEnvironment"),
            Self::RefreshSessionVisuals => f.write_str("RefreshSessionVisuals"),
            Self::RefreshSearchOverlay { session_id } => f
                .debug_struct("RefreshSearchOverlay")
                .field("session_id", session_id)
                .finish(),
            Self::RefreshScrollbarStyle => f.write_str("RefreshScrollbarStyle"),
            Self::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            } => f
                .debug_struct("ScrollSessionToAbsLine")
                .field("session_id", session_id)
                .field("abs_line", abs_line)
                .finish(),
            Self::SetSessionScrollOffset {
                session_id,
                display_offset,
            } => f
                .debug_struct("SetSessionScrollOffset")
                .field("session_id", session_id)
                .field("display_offset", display_offset)
                .finish(),
            Self::NotifyPluginUi => f.write_str("NotifyPluginUi"),
            Self::SendSessionInput { session_id, bytes } => f
                .debug_struct("SendSessionInput")
                .field("session_id", session_id)
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::SendBroadcastInput { session_ids, bytes } => f
                .debug_struct("SendBroadcastInput")
                .field("targets", &session_ids.len())
                .field("bytes_len", &bytes.len())
                .finish(),
            Self::ToggleCommandBlock {
                session_id,
                block_id,
            } => f
                .debug_struct("ToggleCommandBlock")
                .field("session_id", session_id)
                .field("block_id", block_id)
                .finish(),
            Self::CopyCommandBlock {
                session_id,
                block_id,
                copy_output,
            } => f
                .debug_struct("CopyCommandBlock")
                .field("session_id", session_id)
                .field("block_id", block_id)
                .field("copy_output", copy_output)
                .finish(),
            Self::RerunCommandBlock {
                session_id,
                block_id,
            } => f
                .debug_struct("RerunCommandBlock")
                .field("session_id", session_id)
                .field("block_id", block_id)
                .finish(),
            Self::InsertTerminalCommand {
                session_id,
                command,
            } => f
                .debug_struct("InsertTerminalCommand")
                .field("session_id", session_id)
                .field("command_len", &command.len())
                .finish(),
            Self::ExecuteGuardedCommand {
                session_id,
                command,
            } => f
                .debug_struct("ExecuteGuardedCommand")
                .field("session_id", session_id)
                .field("command_len", &command.len())
                .finish(),
            Self::ShowNotice { session_id, notice } => f
                .debug_struct("ShowNotice")
                .field("session_id", session_id)
                .field("level", &notice.level)
                .finish(),
            Self::SetPluginPanelDock { plugin_id, dock } => f
                .debug_struct("SetPluginPanelDock")
                .field("plugin_id", plugin_id)
                .field("dock", dock)
                .finish(),
            Self::TogglePluginPanelDock(plugin_id) => f
                .debug_tuple("TogglePluginPanelDock")
                .field(plugin_id)
                .finish(),
            Self::ExternalFilesDropped {
                pane_id,
                session_id,
                paths,
            } => f
                .debug_struct("ExternalFilesDropped")
                .field("pane_id", pane_id)
                .field("session_id", session_id)
                .field("paths_len", &paths.len())
                .finish(),
            Self::OpenNewWindow => f.write_str("OpenNewWindow"),
            Self::OpenNewWindowWithTarget(t) => f
                .debug_tuple("OpenNewWindowWithTarget")
                .field(&t.label)
                .finish(),
            Self::OpenPluginTab {
                plugin_id,
                view_id,
                title,
                bound_session,
                ..
            } => f
                .debug_struct("OpenPluginTab")
                .field("plugin_id", plugin_id)
                .field("view_id", view_id)
                .field("title", title)
                .field("bound_session", bound_session)
                .finish(),
            Self::OpenPluginWindow {
                plugin_id,
                view_id,
                title,
                bound_session,
                width,
                height,
            } => f
                .debug_struct("OpenPluginWindow")
                .field("plugin_id", plugin_id)
                .field("view_id", view_id)
                .field("title", title)
                .field("bound_session", bound_session)
                .field("width", width)
                .field("height", height)
                .finish(),
            Self::ClosePluginTab { tab_id } => f
                .debug_struct("ClosePluginTab")
                .field("tab_id", tab_id)
                .finish(),
            Self::ResetFontZoom => f.write_str("ResetFontZoom"),
            Self::InvokeCommand(id) => f.debug_tuple("InvokeCommand").field(id).finish(),
            Self::WriteClipboard(_) => f.write_str("WriteClipboard(..)"),
            Self::WindowMinimize => f.write_str("WindowMinimize"),
            Self::WindowMaximize => f.write_str("WindowMaximize"),
            Self::WindowClose => f.write_str("WindowClose"),
            Self::PluginMessage { plugin_id, .. } => f
                .debug_struct("PluginMessage")
                .field("plugin_id", plugin_id)
                .finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_line_event_bounds_long_utf8_lines_safely() {
        let sid = SessionId::new();
        let short = TerminalLineEvent::new_bounded(sid, None, 1, "hello world", None, 100);
        assert!(!short.truncated);
        assert_eq!(short.text, "hello world");

        // Multi-byte UTF-8 string exceeding MAX_TERMINAL_LINE_EVENT_BYTES truncates cleanly.
        let long = "中".repeat(MAX_TERMINAL_LINE_EVENT_BYTES);
        let bounded = TerminalLineEvent::new_bounded(
            sid,
            Some(PaneId::new()),
            2,
            &long,
            Some(vec![b'x'; MAX_TERMINAL_LINE_EVENT_BYTES * 3]),
            200,
        );
        assert!(bounded.truncated);
        assert!(bounded.text.len() <= MAX_TERMINAL_LINE_EVENT_BYTES);
        assert!(bounded.text.is_char_boundary(bounded.text.len()));
        assert_eq!(
            bounded.raw_ansi.as_ref().map(Vec::len),
            Some(MAX_TERMINAL_LINE_EVENT_BYTES * 2)
        );
    }

    #[test]
    fn session_cwd_update_parses_osc7_uris_across_platforms() {
        let sid = SessionId::new();

        let remote =
            SessionCwdUpdate::parse_osc7(sid, None, "file://prod-web-1/var/www/my%20app").unwrap();
        assert_eq!(remote.hostname.as_deref(), Some("prod-web-1"));
        assert_eq!(remote.cwd, "/var/www/my app");

        let local_posix = SessionCwdUpdate::parse_osc7(sid, None, "file://localhost/tmp").unwrap();
        assert_eq!(local_posix.hostname, None);
        assert_eq!(local_posix.cwd, "/tmp");

        let windows =
            SessionCwdUpdate::parse_osc7(sid, None, "file:///C:/Users/Dev%20User/Pawsh").unwrap();
        assert_eq!(windows.hostname, None);
        assert_eq!(windows.cwd, "C:/Users/Dev User/Pawsh");

        let plain = SessionCwdUpdate::parse_osc7(sid, None, "/home/ubuntu").unwrap();
        assert_eq!(plain.hostname, None);
        assert_eq!(plain.cwd, "/home/ubuntu");
        assert_eq!(plain.raw_uri, None);

        assert!(SessionCwdUpdate::parse_osc7(sid, None, "   ").is_none());
    }

    #[test]
    fn command_intercept_decision_merges_strictest_severity() {
        let warn = CommandInterceptDecision::Confirm {
            rule_id: "r1".to_string(),
            reason: "warn".to_string(),
            matched_pattern: None,
            severity: GuardSeverity::Warning,
            require_typed_confirmation: None,
        };
        let crit = CommandInterceptDecision::Confirm {
            rule_id: "r2".to_string(),
            reason: "critical".to_string(),
            matched_pattern: Some("rm -rf /".to_string()),
            severity: GuardSeverity::Critical,
            require_typed_confirmation: Some("prod".to_string()),
        };
        let block = CommandInterceptDecision::Block {
            rule_id: "r3".to_string(),
            reason: "blocked".to_string(),
            severity: GuardSeverity::High,
        };

        assert!(CommandInterceptDecision::Allow.is_allowed());
        assert_eq!(
            CommandInterceptDecision::Allow.merge_strictest(warn.clone()),
            warn
        );
        assert_eq!(warn.merge_strictest(crit.clone()), crit);
        assert_eq!(crit.merge_strictest(block.clone()), block);
    }

    #[test]
    fn terminal_progress_clamps_bounds_and_clears_indeterminate() {
        let over = TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: Some(150),
        }
        .clamped();
        assert_eq!(over.progress, Some(100));

        let indet = TerminalProgressUpdate {
            state: TerminalProgressState::Indeterminate,
            progress: Some(50),
        }
        .clamped();
        assert_eq!(indet.progress, None);
    }

    #[test]
    fn host_action_and_plugin_actions_builders_construct_expected_variants() {
        #[derive(Serialize)]
        struct SampleCfg {
            enabled: bool,
            limit: u32,
        }

        const ACTIONS: PluginActions = PluginActions::new("pawsh.sample");
        assert_eq!(ACTIONS.plugin_id(), "pawsh.sample");
        assert_eq!(ACTIONS.id(), PluginId::from("pawsh.sample"));

        let saved = ACTIONS
            .try_save_config(&SampleCfg {
                enabled: true,
                limit: 42,
            })
            .expect("serialize sample config");
        match saved {
            HostAction::SavePluginConfig { plugin_id, config } => {
                assert_eq!(plugin_id.as_str(), "pawsh.sample");
                assert_eq!(
                    config.get("enabled").and_then(toml::Value::as_bool),
                    Some(true)
                );
                assert_eq!(
                    config.get("limit").and_then(toml::Value::as_integer),
                    Some(42)
                );
            }
            other => panic!("unexpected action: {other:?}"),
        }

        let batch = ACTIONS.save_config_and_notify(toml::Value::Table(toml::Table::new()));
        assert_eq!(batch.len(), 2);
        assert!(matches!(batch[0], HostAction::SavePluginConfig { .. }));
        assert!(matches!(batch[1], HostAction::NotifyPluginUi));

        let msg = ACTIONS.message(123_u32);
        match msg {
            HostAction::PluginMessage { plugin_id, payload } => {
                assert_eq!(plugin_id.as_str(), "pawsh.sample");
                assert_eq!(payload.downcast_ref::<u32>(), Some(&123_u32));
            }
            other => panic!("unexpected action: {other:?}"),
        }

        assert!(matches!(
            HostAction::invoke_command("sample.run"),
            HostAction::InvokeCommand(ref id) if id.as_str() == "sample.run"
        ));
        assert!(matches!(
            HostAction::open_settings_tab("sample"),
            HostAction::OpenSettingsTab(ref slug) if slug == "sample"
        ));
        assert_eq!(
            format!("{:?}", HostAction::SetMcpServerEnabled(true)),
            "SetMcpServerEnabled(true)"
        );
    }

    #[test]
    fn settings_sub_section_descriptor_builders_and_default_badge_tone() {
        assert_eq!(SettingsBadgeTone::default(), SettingsBadgeTone::Neutral);

        let bare = SettingsSubSectionDescriptor::new("provider", "Provider", "Configure endpoint");
        assert_eq!(bare.id, "provider");
        assert_eq!(bare.title, "Provider");
        assert_eq!(bare.description, "Configure endpoint");
        assert_eq!(bare.icon_path, None);
        assert_eq!(bare.badge_text, None);
        assert_eq!(bare.badge_tone, SettingsBadgeTone::Neutral);
        assert_eq!(bare.keywords, Vec::<String>::new());

        let rich = bare
            .with_icon_path("icons/key.svg")
            .with_badge("Stored", SettingsBadgeTone::Success)
            .with_keyword("api")
            .with_keyword("")
            .with_keywords(["openai", "", "keychain"]);
        assert_eq!(rich.icon_path.as_deref(), Some("icons/key.svg"));
        assert_eq!(rich.badge_text.as_deref(), Some("Stored"));
        assert_eq!(rich.badge_tone, SettingsBadgeTone::Success);
        assert_eq!(rich.keywords, vec!["api", "openai", "keychain"]);
    }
}
