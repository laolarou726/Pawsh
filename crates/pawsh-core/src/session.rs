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

/// Default bounded output channel capacity (`64` chunks × up to `64 KiB` ≈ `4 MiB` max in flight).
pub const DEFAULT_OUTPUT_CHANNEL_CAPACITY: usize = 64;

/// Standard [`TransportControl::kind`] broadcast to transports when the OS wakes from sleep/hibernation.
pub const CONTROL_SYSTEM_WAKE: &str = "core.system_wake";

/// Standard [`TransportControl::kind`] broadcast to transports when OS network connectivity changes.
pub const CONTROL_NETWORK_CHANGED: &str = "core.network_changed";

/// Standard [`TransportControl::kind`] requesting a transport perform an in-place silent reconnect.
pub const CONTROL_SILENT_RECONNECT: &str = "core.silent_reconnect";

/// Source identifier used for [`TransportPluginEvent`]s emitted by the terminal emulation engine.
pub const TERMINAL_EVENT_SOURCE_ID: &str = "terminal";

/// [`TransportPluginEvent::kind`] for OSC 9;4 progress bar updates.
pub const TERMINAL_EVENT_PROGRESS: &str = "terminal.progress";

/// [`TransportPluginEvent::kind`] for OSC 9 / 99 / 777 desktop notifications.
pub const TERMINAL_EVENT_NOTIFICATION: &str = "terminal.notification";

/// [`TransportPluginEvent::kind`] for OSC 52 clipboard read (`?`) requests.
pub const TERMINAL_EVENT_CLIPBOARD_LOAD: &str = "terminal.clipboard_load";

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
}

impl TerminalProtocolEvent {
    /// Wraps this terminal protocol event into a [`TransportPluginEvent`] suitable for
    /// [`SessionControlEvent::PluginEvent`].
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        let kind = match &self {
            Self::ProgressChanged(_) => TERMINAL_EVENT_PROGRESS,
            Self::Notification(_) => TERMINAL_EVENT_NOTIFICATION,
            Self::ClipboardLoad(_) => TERMINAL_EVENT_CLIPBOARD_LOAD,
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
}
