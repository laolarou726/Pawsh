//! Pure-Rust Linux AT-SPI2 / D-Bus session accessibility bus discovery and structured
//! state/announcement bridge with clean graceful fallback in headless or non-AT-SPI environments.

use crate::a11y::platform::protocol::{
    ATSPI_BUS_OBJECT_PATH, ATSPI_EVENT_OBJECT_INTERFACE, AtSpiBusEndpoint, is_truthy_a11y_env,
    parse_at_spi_bus_address,
};
use crate::a11y::platform::{NativeWindowHandle, PlatformA11yBackend, PlatformA11yBridge};
use crate::a11y::terminal_adapter::A11yAnnouncement;
use crate::a11y::tree::{A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yTreeUpdate};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_RECORDED_EVENTS: usize = 64;

/// Structured AT-SPI2 object/announcement event queued on Linux.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtSpiQueuedSignal {
    pub interface: &'static str,
    pub member: &'static str,
    pub object_path: String,
    pub detail: String,
    pub politeness: A11yLivePoliteness,
}

#[derive(Debug, Default)]
struct LinuxBridgeState {
    window: NativeWindowHandle,
    endpoint: Option<AtSpiBusEndpoint>,
    focused_node: Option<(A11yNodeId, A11yRole, String)>,
    last_revision: u64,
    signals: VecDeque<AtSpiQueuedSignal>,
}

impl LinuxBridgeState {
    fn push_signal(&mut self, signal: AtSpiQueuedSignal) {
        if self.signals.len() >= MAX_RECORDED_EVENTS {
            let _ = self.signals.pop_front();
        }
        self.signals.push_back(signal);
    }
}

/// Discovers a reachable Linux AT-SPI2 / D-Bus accessibility bus endpoint using only pure-Rust
/// environment variables, `$XDG_RUNTIME_DIR/at-spi/bus*`, and non-blocking Unix socket probes.
fn discover_at_spi_bus() -> (Option<AtSpiBusEndpoint>, bool) {
    let env_enabled = [
        "ACCESSIBILITY_ENABLED",
        "GNOME_ACCESSIBILITY",
        "QT_ACCESSIBILITY",
    ]
    .into_iter()
    .any(|var| std::env::var(var).is_ok_and(|val| is_truthy_a11y_env(&val)));

    // 1. Explicit `AT_SPI_BUS_ADDRESS` environment variable.
    if let Ok(addr) = std::env::var("AT_SPI_BUS_ADDRESS")
        && let Some(endpoint) = parse_at_spi_bus_address(&addr)
    {
        let reachable = probe_endpoint(&endpoint);
        return (Some(endpoint), reachable || env_enabled);
    }

    // 2. Standard `$XDG_RUNTIME_DIR/at-spi/bus*` sockets published by `at-spi-bus-launcher`.
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let at_spi_dir = PathBuf::from(runtime_dir).join("at-spi");
        if let Ok(entries) = std::fs::read_dir(&at_spi_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("bus") {
                    let path = entry.path().to_string_lossy().into_owned();
                    let endpoint = AtSpiBusEndpoint::UnixPath(path);
                    if probe_endpoint(&endpoint) {
                        return (Some(endpoint), true);
                    }
                }
            }
        }
    }

    // 3. Fallback: D-Bus session bus (`DBUS_SESSION_BUS_ADDRESS`) where `/org/a11y/bus` lives,
    // activated only when accessibility is explicitly enabled in the environment.
    if env_enabled
        && let Ok(session_addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        && let Some(endpoint) = parse_at_spi_bus_address(&session_addr)
    {
        let reachable = probe_endpoint(&endpoint);
        return (Some(endpoint), reachable);
    }

    (None, false)
}

fn probe_endpoint(endpoint: &AtSpiBusEndpoint) -> bool {
    let stream = match endpoint {
        AtSpiBusEndpoint::UnixPath(path) => {
            if !std::path::Path::new(path).exists() {
                return false;
            }
            UnixStream::connect(path).ok()
        }
        AtSpiBusEndpoint::UnixAbstract(name) => SocketAddr::from_abstract_name(name.as_bytes())
            .ok()
            .and_then(|addr| UnixStream::connect_addr(&addr).ok()),
    };
    if let Some(conn) = stream {
        let _ = conn.set_read_timeout(Some(Duration::from_millis(25)));
        let _ = conn.set_write_timeout(Some(Duration::from_millis(25)));
        true
    } else {
        false
    }
}

/// Linux AT-SPI2 accessibility bridge with pure-Rust bus discovery and headless-safe fallback.
#[derive(Debug)]
pub struct LinuxA11yBridge {
    active: AtomicBool,
    state: Mutex<LinuxBridgeState>,
}

impl Default for LinuxA11yBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxA11yBridge {
    #[must_use]
    pub fn new() -> Self {
        let (endpoint, active) = discover_at_spi_bus();
        if active {
            tracing::debug!(
                ?endpoint,
                path = ATSPI_BUS_OBJECT_PATH,
                "AT-SPI2 accessibility bus discovered"
            );
        } else {
            tracing::debug!(
                "no active AT-SPI2 accessibility bus detected; running in low-overhead standby"
            );
        }
        Self {
            active: AtomicBool::new(active),
            state: Mutex::new(LinuxBridgeState {
                endpoint,
                ..LinuxBridgeState::default()
            }),
        }
    }

    /// Re-probes the Linux session AT-SPI2 bus (e.g. if Orca is started mid-session).
    pub fn refresh_bus_status(&self) -> bool {
        let (endpoint, active) = discover_at_spi_bus();
        let mut guard = self.state.lock();
        guard.endpoint = endpoint;
        self.active.store(active, Ordering::Release);
        active
    }

    /// Returns the discovered [`AtSpiBusEndpoint`], if any.
    #[must_use]
    pub fn bus_endpoint(&self) -> Option<AtSpiBusEndpoint> {
        self.state.lock().endpoint.clone()
    }

    /// Returns the attached [`NativeWindowHandle`].
    #[must_use]
    pub fn attached_window(&self) -> NativeWindowHandle {
        self.state.lock().window
    }

    /// Returns the most recently focused node summary `(id, role, label)`, if any.
    #[must_use]
    pub fn focused_node(&self) -> Option<(A11yNodeId, A11yRole, String)> {
        self.state.lock().focused_node.clone()
    }

    /// Returns the latest tree revision observed by this bridge.
    #[must_use]
    pub fn last_revision(&self) -> u64 {
        self.state.lock().last_revision
    }

    /// Drains structured AT-SPI2 signals queued while the bus is active.
    pub fn drain_queued_signals(&self) -> Vec<AtSpiQueuedSignal> {
        self.state.lock().signals.drain(..).collect()
    }
}

impl PlatformA11yBridge for LinuxA11yBridge {
    fn backend(&self) -> PlatformA11yBackend {
        PlatformA11yBackend::LinuxAtSpi2
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn attach_window(&self, handle: NativeWindowHandle) {
        self.state.lock().window = handle;
    }

    fn push_tree_update(&self, update: &A11yTreeUpdate) {
        if !self.is_active() || update.is_empty() {
            return;
        }
        let mut guard = self.state.lock();
        guard.last_revision = update.revision;
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "ChildrenChanged",
            object_path: ATSPI_BUS_OBJECT_PATH.to_string(),
            detail: format!(
                "rev={} +{} ~{} -{}",
                update.revision,
                update.added.len(),
                update.updated.len(),
                update.removed.len()
            ),
            politeness: A11yLivePoliteness::Off,
        });
    }

    fn notify_focus_changed(&self, node: &A11yNode) {
        if !self.is_active() {
            return;
        }
        let mut guard = self.state.lock();
        guard.focused_node = Some((node.id, node.role, node.label.clone()));
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "StateChanged",
            object_path: format!("{ATSPI_BUS_OBJECT_PATH}/node/{}", node.id.raw()),
            detail: format!("focused:{}", node.label),
            politeness: A11yLivePoliteness::Polite,
        });
    }

    fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
        if !self.is_active() {
            return;
        }
        let mut guard = self.state.lock();
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "PropertyChange",
            object_path: format!("{ATSPI_BUS_OBJECT_PATH}/node/{}", node_id.raw()),
            detail: value.chars().take(120).collect(),
            politeness: A11yLivePoliteness::Off,
        });
    }

    fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
        if !self.is_active() {
            return;
        }
        let mut guard = self.state.lock();
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "PropertyChange",
            object_path: format!("{ATSPI_BUS_OBJECT_PATH}/node/{}", node_id.raw()),
            detail: format!("accessible-name:{name}"),
            politeness: A11yLivePoliteness::Off,
        });
    }

    fn notify_text_selection_changed(
        &self,
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    ) {
        if !self.is_active() {
            return;
        }
        let mut guard = self.state.lock();
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "TextSelectionChanged",
            object_path: format!("{ATSPI_BUS_OBJECT_PATH}/node/{}", node_id.raw()),
            detail: format!("{start_utf16}..{end_utf16}"),
            politeness: A11yLivePoliteness::Off,
        });
    }

    fn announce(&self, announcement: &A11yAnnouncement) {
        if announcement.politeness == A11yLivePoliteness::Off || !self.is_active() {
            return;
        }
        let mut guard = self.state.lock();
        guard.push_signal(AtSpiQueuedSignal {
            interface: ATSPI_EVENT_OBJECT_INTERFACE,
            member: "Announcement",
            object_path: ATSPI_BUS_OBJECT_PATH.to_string(),
            detail: announcement.message.clone(),
            politeness: announcement.politeness,
        });
    }
}
