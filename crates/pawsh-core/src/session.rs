use crate::id::SessionId;
use crate::terminal::{
    ClipboardLoadRequest, CommandBlockId, Osc133Marker, TerminalNotification, TerminalProgress,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Transport scheme identifier reserved for Pawsh's built-in local PTY shell.
pub const LOCAL_TRANSPORT_ID: &str = "local";

/// Default POSIX UTF-8 locale injected into spawned PTYs when no valid UTF-8 locale is present.
pub const DEFAULT_UTF8_LOCALE: &str = "en_US.UTF-8";

/// Default `LESSCHARSET` injected into spawned PTYs when unset or non-UTF-8 so `less`
/// (including `git diff` and `git log`) renders UTF-8 characters directly instead of escaping
/// bytes as `<E6><B7><BB>`.
pub const DEFAULT_LESSCHARSET: &str = "utf-8";

/// Returns `true` when `value` selects UTF-8 decoding in `less` (`utf-8` / `utf8`).
pub fn is_utf8_lesscharset(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("utf-8") || trimmed.eq_ignore_ascii_case("utf8")
}

/// Merges Windows `WSLENV` entries (e.g. `["LESSCHARSET/u", "COLORTERM/u"]`) onto an optional
/// existing colon-delimited `WSLENV` value without duplicating variables already present
/// (matched case-insensitively on the variable name before any `/flags` suffix).
pub fn merge_wslenv_entries(existing: Option<&str>, entries: &[&str]) -> String {
    let mut parts: Vec<String> = existing
        .unwrap_or_default()
        .split(':')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();

    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let target_name = trimmed.split_once('/').map_or(trimmed, |(name, _)| name);
        let already_present = parts.iter().any(|existing_entry| {
            let existing_name = existing_entry
                .split_once('/')
                .map_or(existing_entry.as_str(), |(name, _)| name);
            existing_name.eq_ignore_ascii_case(target_name)
        });
        if !already_present {
            parts.push(trimmed.to_string());
        }
    }

    parts.join(":")
}

/// Returns `true` for bare macOS-style `"UTF-8"` / `"utf8"` locale tags that lack a
/// `language_TERRITORY.` prefix and cause GNU/MSYS2/Linux `setlocale()` to fall back to `C`.
pub fn is_bare_utf8_locale(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.eq_ignore_ascii_case("utf-8") || trimmed.eq_ignore_ascii_case("utf8")
}

/// Returns `true` when `value` is a full POSIX UTF-8 locale specifier such as `en_US.UTF-8`,
/// `zh_CN.utf8`, `C.UTF-8`, or `zh_CN.utf8@cjknarrow` (excluding bare `"UTF-8"`).
pub fn is_valid_utf8_locale(value: &str) -> bool {
    let trimmed = value.trim();
    let Some((prefix, rest)) = trimmed.split_once('.') else {
        return false;
    };
    if prefix.trim().is_empty() {
        return false;
    }
    let codeset = rest.split_once('@').map_or(rest, |(cs, _)| cs).trim();
    codeset.eq_ignore_ascii_case("utf-8") || codeset.eq_ignore_ascii_case("utf8")
}

/// Computed locale and pager charset environment adjustments for a UTF-8 PTY session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utf8LocaleEnvPlan {
    pub remove: Vec<&'static str>,
    pub set: Vec<(&'static str, String)>,
}

/// Computes the minimal environment adjustments needed so interactive editors (`vim`, `nano`,
/// `emacs`) and pagers (`less`, `git log`) inside Pawsh's UTF-8 terminal render non-English
/// characters directly rather than escaping them as `<e4><b8><ad>` / `<4e2d>` / `\344\270\255`.
///
/// Callers should apply the returned plan *before* any explicit profile/user `env` overrides so
/// user-configured variables always take precedence.
pub fn plan_utf8_pty_locale_env<'a, F>(get_env: F) -> Utf8LocaleEnvPlan
where
    F: Fn(&str) -> Option<&'a str>,
{
    let mut plan = Utf8LocaleEnvPlan::default();

    let lc_all = get_env("LC_ALL").map(str::trim).filter(|s| !s.is_empty());
    let lc_ctype = get_env("LC_CTYPE").map(str::trim).filter(|s| !s.is_empty());
    let lang = get_env("LANG").map(str::trim).filter(|s| !s.is_empty());
    let lesscharset = get_env("LESSCHARSET")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if lc_all.is_some_and(is_valid_utf8_locale) {
        // `LC_ALL` already enforces a valid UTF-8 locale; still strip bare `LC_CTYPE=UTF-8`
        // (macOS GUI launch default) so it cannot poison remote `SendEnv LC_*`.
        if lc_ctype.is_some_and(is_bare_utf8_locale) {
            plan.remove.push("LC_CTYPE");
        }
    } else {
        // Drop non-UTF-8 or bare `"UTF-8"` `LC_ALL` (`C`, `POSIX`, `UTF-8`) so it cannot override
        // `LANG` and force editors/pagers back into ASCII/Latin-1 escaping.
        if lc_all.is_some() {
            plan.remove.push("LC_ALL");
        }

        // Keep any valid UTF-8 `LC_CTYPE` (e.g. `zh_CN.UTF-8`), but remove bare `"UTF-8"` or
        // non-UTF-8 values (`C`, `POSIX`, `en_US`) that override `LANG`.
        if let Some(ctype) = lc_ctype
            && !is_valid_utf8_locale(ctype)
        {
            plan.remove.push("LC_CTYPE");
        }

        if !lang.is_some_and(is_valid_utf8_locale) {
            plan.set.push(("LANG", DEFAULT_UTF8_LOCALE.to_string()));
        }
    }

    if !lesscharset.is_some_and(is_utf8_lesscharset) {
        plan.set
            .push(("LESSCHARSET", DEFAULT_LESSCHARSET.to_string()));
    }

    plan
}

/// Default bounded output channel capacity (`64` chunks × up to `64 KiB` ≈ `4 MiB` max in flight).
pub const DEFAULT_OUTPUT_CHANNEL_CAPACITY: usize = 64;

/// Standard [`TransportControl::kind`] broadcast to transports when the OS wakes from sleep/hibernation.
pub const CONTROL_SYSTEM_WAKE: &str = "core.system_wake";

/// Standard [`TransportControl::kind`] broadcast to transports when OS network connectivity changes.
pub const CONTROL_NETWORK_CHANGED: &str = "core.network_changed";

/// Standard [`TransportControl::kind`] requesting a transport perform an in-place silent reconnect.
pub const CONTROL_SILENT_RECONNECT: &str = "core.silent_reconnect";

/// Standard [`TransportControl::kind`] requesting a transport cancel an active auto-reconnect loop.
pub const CONTROL_CANCEL_RECONNECT: &str = "core.cancel_reconnect";

/// Standard [`TransportPluginEvent::kind`] for transport-agnostic auto-reconnect status updates.
pub const SESSION_EVENT_RECONNECT: &str = "core.reconnect_update";

/// Source identifier used for [`TransportPluginEvent`]s emitted by the terminal emulation engine.
pub const TERMINAL_EVENT_SOURCE_ID: &str = "terminal";

/// [`TransportPluginEvent::kind`] for OSC 9;4 progress bar updates.
pub const TERMINAL_EVENT_PROGRESS: &str = "terminal.progress";

/// [`TransportPluginEvent::kind`] for OSC 9 / 99 / 777 desktop notifications.
pub const TERMINAL_EVENT_NOTIFICATION: &str = "terminal.notification";

/// [`TransportPluginEvent::kind`] for OSC 52 clipboard read (`?`) requests.
pub const TERMINAL_EVENT_CLIPBOARD_LOAD: &str = "terminal.clipboard_load";

/// [`TransportPluginEvent::kind`] for echo-verified prompt command captures on sessions without
/// OSC 133 shell integration (e.g. standard remote SSH shells).
pub const TERMINAL_EVENT_PROMPT_COMMAND: &str = "terminal.prompt_command";

/// Echo-verified command line captured from a non-OSC-133 interactive shell prompt when the
/// remote or local PTY echoes and commits the submitted line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedPromptCommand {
    /// Trimmed command line text echoed after the shell prompt delimiter.
    pub command: String,
    /// `true` when the submitted command began with an ASCII space `' '` (for `ignore_space_prefix`).
    pub started_with_space: bool,
    /// Best-effort working directory extracted from the prompt prefix (when OSC 7 is absent).
    pub cwd: Option<String>,
}

/// Typed modern terminal protocol events emitted by `pawsh-term` over
/// [`SessionControlEvent::PluginEvent`] without breaking existing exhaustive control matches.
#[derive(Clone, Debug)]
pub enum TerminalProtocolEvent {
    /// OSC 9;4 progress bar state update.
    ProgressChanged(TerminalProgress),
    /// OSC 9, OSC 99, or OSC 777 desktop notification.
    Notification(TerminalNotification),
    /// OSC 52 clipboard read query awaiting app-layer policy enforcement (`disabled | prompt | allow`).
    ClipboardLoad(ClipboardLoadRequest),
    /// Echo-verified command submitted on a non-OSC-133 interactive shell prompt.
    PromptCommandSubmitted(CapturedPromptCommand),
}

impl TerminalProtocolEvent {
    /// Wraps this terminal protocol event into a [`TransportPluginEvent`] suitable for
    /// [`SessionControlEvent::PluginEvent`].
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        let kind = match &self {
            Self::ProgressChanged(_) => TERMINAL_EVENT_PROGRESS,
            Self::Notification(_) => TERMINAL_EVENT_NOTIFICATION,
            Self::ClipboardLoad(_) => TERMINAL_EVENT_CLIPBOARD_LOAD,
            Self::PromptCommandSubmitted(_) => TERMINAL_EVENT_PROMPT_COMMAND,
        };
        TransportPluginEvent::new(TERMINAL_EVENT_SOURCE_ID, session_id, kind, self)
    }

    /// Extracts a [`TerminalProtocolEvent`] from an opaque [`TransportPluginEvent`].
    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != TERMINAL_EVENT_SOURCE_ID {
            return None;
        }
        if let Some(ev) = event.downcast_ref::<Self>() {
            return Some(ev.clone());
        }
        if let Some(progress) = event.downcast_ref::<TerminalProgress>() {
            return Some(Self::ProgressChanged(*progress));
        }
        if let Some(notif) = event.downcast_ref::<TerminalNotification>() {
            return Some(Self::Notification(notif.clone()));
        }
        if let Some(req) = event.downcast_ref::<ClipboardLoadRequest>() {
            return Some(Self::ClipboardLoad(req.clone()));
        }
        if let Some(cmd) = event.downcast_ref::<CapturedPromptCommand>() {
            return Some(Self::PromptCommandSubmitted(cmd.clone()));
        }
        None
    }
}

/// Configuration for spawning a local PTY shell session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalShellConfig {
    /// Explicit shell executable path; `None` selects the OS default shell.
    pub program: Option<String>,
    /// Optional shell arguments (e.g. `["-l"]`).
    pub args: Vec<String>,
    /// Initial working directory; `None` inherits the user's home or process cwd.
    pub working_dir: Option<PathBuf>,
    /// Extra environment variables injected into the PTY process.
    pub env: BTreeMap<String, String>,
}

/// Transport-agnostic session endpoint descriptor.
///
/// Core natively handles [`LOCAL_TRANSPORT_ID`] (`"local"`). Transport plugins register
/// additional schemes (e.g. `"ssh"`, `"serial"`, `"docker"`) and store their scheme-specific
/// parameters in [`SessionTarget::payload`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTarget {
    /// Transport scheme identifier (`"local"`, `"ssh"`, etc.).
    pub transport_id: String,
    /// Human-readable display label for tabs and headers.
    pub label: String,
    /// Optional secondary subtitle (e.g. `user@host`, shell path).
    #[serde(default)]
    pub subtitle: Option<String>,
    /// Optional embedded icon asset path (e.g. `"icons/terminal.svg"`, `"icons/server.svg"`).
    #[serde(default)]
    pub icon_path: Option<String>,
    /// Optional semantic/hex color tag hint.
    #[serde(default)]
    pub color_tag: Option<String>,
    /// Optional environment isolation tag (e.g. `"prod"`, `"staging"`, `"dev"`, `"sandbox"`).
    #[serde(default)]
    pub env_tag: Option<String>,
    /// Scheme-specific structured configuration payload decoded by the owning transport provider.
    #[serde(default)]
    pub payload: serde_json::Value,
}

impl SessionTarget {
    /// Constructs a local shell [`SessionTarget`] from [`LocalShellConfig`].
    pub fn local(cfg: &LocalShellConfig) -> Self {
        let label = cfg
            .program
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name())
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Local Shell")
            .to_string();
        let payload = serde_json::to_value(cfg).unwrap_or(serde_json::Value::Null);
        Self {
            transport_id: LOCAL_TRANSPORT_ID.to_string(),
            label,
            subtitle: Some("Local Shell".to_string()),
            icon_path: Some("icons/terminal.svg".to_string()),
            color_tag: None,
            env_tag: None,
            payload,
        }
    }

    /// Constructs a default local shell [`SessionTarget`].
    pub fn local_default() -> Self {
        Self::local(&LocalShellConfig::default())
    }

    /// Constructs a plugin-defined [`SessionTarget`] with a typed serializable payload.
    pub fn custom<T: Serialize>(
        transport_id: impl Into<String>,
        label: impl Into<String>,
        payload: &T,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            transport_id: transport_id.into(),
            label: label.into(),
            subtitle: None,
            icon_path: None,
            color_tag: None,
            env_tag: None,
            payload: serde_json::to_value(payload)?,
        })
    }

    /// Attaches an environment isolation tag (e.g. `"prod"`, `"staging"`, `"dev"`).
    pub fn with_env_tag(mut self, tag: impl Into<String>) -> Self {
        let trimmed = tag.into().trim().to_string();
        self.env_tag = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    #[inline]
    pub fn is_local(&self) -> bool {
        self.transport_id == LOCAL_TRANSPORT_ID
    }

    /// Attempts to decode [`Self::payload`] as [`LocalShellConfig`] when `transport_id == "local"`.
    pub fn as_local_config(&self) -> Option<LocalShellConfig> {
        if !self.is_local() {
            return None;
        }
        serde_json::from_value(self.payload.clone()).ok()
    }

    /// Attempts to deserialize [`Self::payload`] into a transport-specific config type `T`.
    pub fn decode_payload<T: for<'de> Deserialize<'de>>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_value(self.payload.clone())
    }

    /// Returns a concise display label for tabs, headers, and status displays.
    pub fn display_label(&self) -> String {
        if !self.label.is_empty() {
            self.label.clone()
        } else if let Some(sub) = &self.subtitle
            && !sub.is_empty()
        {
            sub.clone()
        } else {
            self.transport_id.clone()
        }
    }

    /// Extracts optional per-profile / per-host [`crate::AppearanceOverrides`] embedded under
    /// `payload["appearance"]` (used uniformly by local profiles and SSH hosts).
    pub fn appearance_overrides(&self) -> Option<crate::AppearanceOverrides> {
        let val = self.payload.get("appearance")?;
        if val.is_null() {
            return None;
        }
        serde_json::from_value::<crate::AppearanceOverrides>(val.clone())
            .ok()
            .and_then(|ov| ov.normalized())
    }

    /// Stores or clears `payload["appearance"]` when `payload` is a JSON object.
    pub fn set_appearance_overrides(&mut self, overrides: Option<&crate::AppearanceOverrides>) {
        if let Some(obj) = self.payload.as_object_mut() {
            match overrides.and_then(crate::AppearanceOverrides::normalized) {
                Some(norm) => {
                    if let Ok(val) = serde_json::to_value(norm) {
                        obj.insert("appearance".to_string(), val);
                    }
                }
                None => {
                    obj.remove("appearance");
                }
            }
        }
    }

    /// Extracts the originating profile identifier (`payload["profile_id"]` for local profiles,
    /// or `payload["id"]` for SSH hosts), if present and non-blank.
    pub fn profile_id(&self) -> Option<&str> {
        self.payload
            .get("profile_id")
            .or_else(|| self.payload.get("id"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Stores `payload["profile_id"]` when `payload` is a JSON object.
    pub fn set_profile_id(&mut self, profile_id: Option<&str>) {
        if let Some(obj) = self.payload.as_object_mut() {
            match profile_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(id) => {
                    obj.insert(
                        "profile_id".to_string(),
                        serde_json::Value::String(id.to_string()),
                    );
                }
                None => {
                    obj.remove("profile_id");
                }
            }
        }
    }
}

/// Lifecycle state of a session transport.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionState {
    Connecting,
    Authenticating,
    Connected,
    Reconnecting { attempt: u32 },
    Disconnected { reason: Option<String> },
    Failed { error: String },
}

impl ConnectionState {
    /// Returns `true` when the session is actively connected and ready for I/O.
    #[inline]
    #[must_use]
    pub const fn is_connected(&self) -> bool {
        matches!(self, Self::Connected)
    }

    /// Returns `true` when the session is actively auto-reconnecting.
    #[inline]
    #[must_use]
    pub const fn is_reconnecting(&self) -> bool {
        matches!(self, Self::Reconnecting { .. })
    }

    /// Returns `true` when the session is connecting, authenticating, or auto-reconnecting.
    #[inline]
    #[must_use]
    pub const fn is_connecting_or_reconnecting(&self) -> bool {
        matches!(
            self,
            Self::Connecting | Self::Authenticating | Self::Reconnecting { .. }
        )
    }

    /// Returns `true` when the session has stopped (`Disconnected` or `Failed`).
    #[inline]
    #[must_use]
    pub const fn is_inactive(&self) -> bool {
        matches!(self, Self::Disconnected { .. } | Self::Failed { .. })
    }
}

const fn default_reconnect_can_cancel() -> bool {
    true
}

/// Structured, transport-agnostic auto-reconnection lifecycle update emitted over
/// [`SessionControlEvent::PluginEvent`] so terminal panes, tabs, and status bars can render
/// attempt counts, live backoff countdowns, error summaries, and recovery feedback cleanly
/// without coupling Core to any specific transport plugin.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum SessionReconnectUpdate {
    /// Actively dialing or waiting in exponential backoff before the next retry attempt.
    Reconnecting {
        /// 1-indexed current attempt number.
        attempt: u32,
        /// Configured maximum consecutive attempts (`None` = unlimited until cancelled).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_attempts: Option<u32>,
        /// Remaining backoff delay in milliseconds before dialing (`0` = actively connecting now).
        next_retry_ms: u64,
        /// Disconnect or last attempt error reason, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// Whether the transport supports cancelling this auto-reconnect loop via
        /// [`CONTROL_CANCEL_RECONNECT`].
        #[serde(default = "default_reconnect_can_cancel")]
        can_cancel: bool,
    },
    /// Connection recovered after one or more reconnect attempts.
    Reconnected { downtime_ms: u64, attempts: u32 },
    /// Auto-reconnect was explicitly cancelled by the user.
    Cancelled,
    /// Auto-reconnect stopped after exhausting retries or encountering a non-recoverable error.
    Failed {
        attempts: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_attempts: Option<u32>,
        error: String,
    },
}

impl SessionReconnectUpdate {
    /// Wraps this update into a [`TransportPluginEvent`] for [`SessionControlEvent::PluginEvent`].
    pub fn into_plugin_event(
        self,
        transport_id: impl Into<String>,
        session_id: SessionId,
    ) -> TransportPluginEvent {
        TransportPluginEvent::new(transport_id, session_id, SESSION_EVENT_RECONNECT, self)
    }

    /// Extracts a [`SessionReconnectUpdate`] from a [`TransportPluginEvent`].
    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.kind != SESSION_EVENT_RECONNECT {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }
}

/// Generic opaque control command dispatched from a plugin UI back to a running transport
/// (e.g. answering an interactive authentication or host-key verification prompt).
#[derive(Clone)]
pub struct TransportControl {
    pub kind: &'static str,
    pub payload: Arc<dyn Any + Send + Sync>,
}

impl TransportControl {
    pub fn new<T: Send + Sync + 'static>(kind: &'static str, value: T) -> Self {
        Self {
            kind,
            payload: Arc::new(value),
        }
    }

    #[inline]
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.payload.downcast_ref::<T>()
    }
}

impl fmt::Debug for TransportControl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportControl")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Generic plugin-owned event emitted by a transport on its control channel
/// (e.g. SSH host-key verification or interactive credential challenges).
#[derive(Clone)]
pub struct TransportPluginEvent {
    pub transport_id: String,
    pub session_id: SessionId,
    pub kind: &'static str,
    pub payload: Arc<dyn Any + Send + Sync>,
}

impl TransportPluginEvent {
    pub fn new<T: Send + Sync + 'static>(
        transport_id: impl Into<String>,
        session_id: SessionId,
        kind: &'static str,
        value: T,
    ) -> Self {
        Self {
            transport_id: transport_id.into(),
            session_id,
            kind,
            payload: Arc::new(value),
        }
    }

    #[inline]
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.payload.downcast_ref::<T>()
    }
}

impl fmt::Debug for TransportPluginEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportPluginEvent")
            .field("transport_id", &self.transport_id)
            .field("session_id", &self.session_id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Semantic severity level for non-blocking session notices (e.g. silent reconnect hints).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// Subtle, non-blocking notification emitted by a transport or worker (e.g. seamless reconnect).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionNotice {
    pub level: NoticeLevel,
    pub message: String,
    /// Suggested auto-dismiss duration in milliseconds (`0` = sticky until next state change).
    pub transient_ms: u32,
}

impl SessionNotice {
    pub fn info(message: impl Into<String>, transient_ms: u32) -> Self {
        Self {
            level: NoticeLevel::Info,
            message: message.into(),
            transient_ms,
        }
    }

    pub fn success(message: impl Into<String>, transient_ms: u32) -> Self {
        Self {
            level: NoticeLevel::Success,
            message: message.into(),
            transient_ms,
        }
    }

    pub fn warning(message: impl Into<String>, transient_ms: u32) -> Self {
        Self {
            level: NoticeLevel::Warning,
            message: message.into(),
            transient_ms,
        }
    }
}

/// Low-frequency control events separated from the high-bandwidth PTY/SSH output stream
/// so interactive prompts, state changes, and exit signals are never delayed behind output floods.
#[derive(Clone, Debug)]
pub enum SessionControlEvent {
    /// Transport lifecycle state transition.
    StateChanged(ConnectionState),
    /// Window/tab title update from the transport.
    TitleChanged(String),
    /// Working directory update reported via OSC 7.
    CwdChanged(String),
    /// Semantic command block transition reported via OSC 133 A/B/C/D.
    CommandBlockChanged {
        block_id: CommandBlockId,
        marker: Osc133Marker,
    },
    /// Terminal bell notification (BEL / 0x07).
    Bell,
    /// Edge-triggered notification emitted when a non-visible session receives terminal output.
    BackgroundActivity,
    /// Clipboard write requested by the terminal program via OSC 52.
    ClipboardStore(String),
    /// Subtle non-blocking UI notice (e.g. silent reconnect status).
    Notice(SessionNotice),
    /// Plugin-defined transport interaction or notification.
    PluginEvent(TransportPluginEvent),
    /// Remote or local process terminated cleanly with an optional exit status.
    Exited { code: Option<i32> },
    /// Non-fatal or fatal transport error message.
    Error(String),
}

/// Split data + control streams returned by [`crate::SessionTransport::start`].
///
/// - `output_rx`: Bounded channel (default capacity [`DEFAULT_OUTPUT_CHANNEL_CAPACITY`] = `64`
///   chunks ≈ `4 MiB` max) providing automatic OS PTY / SSH flow-control backpressure.
/// - `control_rx`: Priority unbounded control channel for lifecycle & interactive plugin events.
pub struct TransportStreams {
    pub output_rx: mpsc::Receiver<Bytes>,
    pub control_rx: mpsc::UnboundedReceiver<SessionControlEvent>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_session_target_roundtrips_config() {
        let cfg = LocalShellConfig {
            program: Some("/bin/zsh".to_string()),
            args: vec!["-l".to_string()],
            working_dir: Some(PathBuf::from("/tmp")),
            env: BTreeMap::from([("FOO".to_string(), "bar".to_string())]),
        };
        let target = SessionTarget::local(&cfg);
        assert!(target.is_local());
        assert_eq!(target.display_label(), "zsh");
        assert_eq!(target.as_local_config(), Some(cfg));
    }

    #[test]
    fn transport_control_and_plugin_event_downcast_cleanly() {
        let ctrl = TransportControl::new("ssh.auth_response", 42u64);
        assert_eq!(ctrl.kind, "ssh.auth_response");
        assert_eq!(ctrl.downcast_ref::<u64>(), Some(&42));
        assert!(ctrl.downcast_ref::<String>().is_none());

        let sid = SessionId::new();
        let ev = TransportPluginEvent::new("ssh", sid, "ssh.host_key", "SHA256:abc".to_string());
        assert_eq!(ev.transport_id, "ssh");
        assert_eq!(ev.session_id, sid);
        assert_eq!(
            ev.downcast_ref::<String>().map(String::as_str),
            Some("SHA256:abc")
        );
    }

    #[test]
    fn terminal_protocol_event_roundtrips_through_plugin_event() {
        use crate::terminal::{
            NotificationProtocol, TerminalNotificationUrgency, TerminalProgressState,
        };

        let sid = SessionId::new();
        let prog = TerminalProgress::new(TerminalProgressState::Normal, Some(75));
        let wrapped = TerminalProtocolEvent::ProgressChanged(prog).into_plugin_event(sid);
        assert_eq!(wrapped.transport_id, TERMINAL_EVENT_SOURCE_ID);
        assert_eq!(wrapped.kind, TERMINAL_EVENT_PROGRESS);
        assert!(matches!(
            TerminalProtocolEvent::from_plugin_event(&wrapped),
            Some(TerminalProtocolEvent::ProgressChanged(p)) if p == prog
        ));

        let notif = TerminalNotification {
            protocol: NotificationProtocol::Osc777,
            id: None,
            title: Some("Build".to_string()),
            body: "Done".to_string(),
            urgency: TerminalNotificationUrgency::Normal,
            occasion: None,
        };
        let wrapped_n = TerminalProtocolEvent::Notification(notif.clone()).into_plugin_event(sid);
        assert_eq!(wrapped_n.kind, TERMINAL_EVENT_NOTIFICATION);
        assert!(matches!(
            TerminalProtocolEvent::from_plugin_event(&wrapped_n),
            Some(TerminalProtocolEvent::Notification(n)) if n == notif
        ));
    }

    #[test]
    fn utf8_locale_predicates_classify_valid_bare_and_non_utf8_values() {
        assert!(is_bare_utf8_locale("UTF-8"));
        assert!(is_bare_utf8_locale("utf-8"));
        assert!(is_bare_utf8_locale("utf8"));
        assert!(!is_bare_utf8_locale("en_US.UTF-8"));
        assert!(!is_bare_utf8_locale("C.UTF-8"));

        assert!(is_valid_utf8_locale("en_US.UTF-8"));
        assert!(is_valid_utf8_locale("zh_CN.utf8"));
        assert!(is_valid_utf8_locale("C.UTF-8"));
        assert!(is_valid_utf8_locale("C.utf8"));
        assert!(is_valid_utf8_locale("zh_CN.utf8@cjknarrow"));
        assert!(!is_valid_utf8_locale("UTF-8"));
        assert!(!is_valid_utf8_locale(".UTF-8"));
        assert!(!is_valid_utf8_locale("C"));
        assert!(!is_valid_utf8_locale("POSIX"));
        assert!(!is_valid_utf8_locale("en_US"));
        assert!(!is_valid_utf8_locale("zh_CN.GBK"));
        assert!(!is_valid_utf8_locale(""));
    }

    #[test]
    fn plan_utf8_pty_locale_env_covers_windows_macos_and_posix_c_fallbacks() {
        // 1. Unset environment (Windows default / macOS GUI .app default).
        let plan = plan_utf8_pty_locale_env(|_| None);
        assert_eq!(plan.remove, Vec::<&str>::new());
        assert_eq!(
            plan.set,
            vec![
                ("LANG", DEFAULT_UTF8_LOCALE.to_string()),
                ("LESSCHARSET", DEFAULT_LESSCHARSET.to_string()),
            ]
        );

        // 2. macOS GUI launch with bare `LC_CTYPE=UTF-8` and unset `LANG`.
        let plan = plan_utf8_pty_locale_env(|k| match k {
            "LC_CTYPE" => Some("UTF-8"),
            _ => None,
        });
        assert_eq!(plan.remove, vec!["LC_CTYPE"]);
        assert_eq!(
            plan.set,
            vec![
                ("LANG", DEFAULT_UTF8_LOCALE.to_string()),
                ("LESSCHARSET", DEFAULT_LESSCHARSET.to_string()),
            ]
        );

        // 3. Existing valid UTF-8 `LANG` and `LESSCHARSET` are preserved untouched.
        let plan = plan_utf8_pty_locale_env(|k| match k {
            "LANG" => Some("zh_CN.UTF-8"),
            "LESSCHARSET" => Some("utf-8"),
            _ => None,
        });
        assert_eq!(plan.remove, Vec::<&str>::new());
        assert_eq!(plan.set, Vec::<(&str, String)>::new());

        // 4. Non-UTF-8 `LC_ALL=C` + `LC_CTYPE=POSIX` stripped while preserving valid `LANG`.
        let plan = plan_utf8_pty_locale_env(|k| match k {
            "LC_ALL" => Some("C"),
            "LC_CTYPE" => Some("POSIX"),
            "LANG" => Some("ja_JP.UTF-8"),
            _ => None,
        });
        assert_eq!(plan.remove, vec!["LC_ALL", "LC_CTYPE"]);
        assert_eq!(
            plan.set,
            vec![("LESSCHARSET", DEFAULT_LESSCHARSET.to_string())]
        );

        // 5. Valid UTF-8 `LC_ALL` stays intact while bare `LC_CTYPE=UTF-8` is still stripped.
        let plan = plan_utf8_pty_locale_env(|k| match k {
            "LC_ALL" => Some("C.UTF-8"),
            "LC_CTYPE" => Some("UTF-8"),
            _ => None,
        });
        assert_eq!(plan.remove, vec!["LC_CTYPE"]);
        assert_eq!(
            plan.set,
            vec![("LESSCHARSET", DEFAULT_LESSCHARSET.to_string())]
        );

        // 6. Inherited non-UTF-8 `LESSCHARSET` (e.g. `dos` / `ascii` / `latin1`) is normalized.
        let plan = plan_utf8_pty_locale_env(|k| match k {
            "LANG" => Some("en_US.UTF-8"),
            "LESSCHARSET" => Some("dos"),
            _ => None,
        });
        assert_eq!(plan.remove, Vec::<&str>::new());
        assert_eq!(
            plan.set,
            vec![("LESSCHARSET", DEFAULT_LESSCHARSET.to_string())]
        );
    }

    #[test]
    fn merge_wslenv_entries_appends_missing_vars_without_duplicating() {
        assert_eq!(
            merge_wslenv_entries(None, &["LESSCHARSET/u", "COLORTERM/u"]),
            "LESSCHARSET/u:COLORTERM/u"
        );
        assert_eq!(
            merge_wslenv_entries(Some("WT_SESSION:USERPROFILE/up"), &["LESSCHARSET/u"]),
            "WT_SESSION:USERPROFILE/up:LESSCHARSET/u"
        );
        // Existing entries (with or without flags, any case) are preserved untouched.
        assert_eq!(
            merge_wslenv_entries(
                Some("lesscharset/p:WT_SESSION"),
                &["LESSCHARSET/u", "COLORTERM/u"]
            ),
            "lesscharset/p:WT_SESSION:COLORTERM/u"
        );
    }

    #[test]
    fn connection_state_predicates_and_reconnect_update_roundtrip() {
        assert!(ConnectionState::Connected.is_connected());
        assert!(!ConnectionState::Connected.is_inactive());
        assert!(ConnectionState::Connecting.is_connecting_or_reconnecting());
        assert!(ConnectionState::Authenticating.is_connecting_or_reconnecting());
        assert!(ConnectionState::Reconnecting { attempt: 2 }.is_reconnecting());
        assert!(ConnectionState::Reconnecting { attempt: 2 }.is_connecting_or_reconnecting());
        assert!(ConnectionState::Disconnected { reason: None }.is_inactive());
        assert!(
            ConnectionState::Failed {
                error: "timeout".into()
            }
            .is_inactive()
        );

        let sid = SessionId::new();
        let update = SessionReconnectUpdate::Reconnecting {
            attempt: 2,
            max_attempts: Some(5),
            next_retry_ms: 3_000,
            reason: Some("connection reset".into()),
            can_cancel: true,
        };
        let plugin_ev = update.clone().into_plugin_event("ssh", sid);
        assert_eq!(plugin_ev.kind, SESSION_EVENT_RECONNECT);
        assert_eq!(
            SessionReconnectUpdate::from_plugin_event(&plugin_ev),
            Some(update)
        );
    }
}
