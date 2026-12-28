//! Pure-Rust Linux AT-SPI2 / D-Bus session accessibility bus discovery, off-UI-thread
//! signal emission, and accessible-tree property synchronization with graceful non-blocking
//! fallback in headless or non-AT-SPI environments.
//!
//! Zero C dependencies (no `libdbus`, no `pkg-config`). All D-Bus wire framing uses
//! [`crate::a11y::atspi_dbus`].

use crate::a11y::atspi_dbus::{
    ATSPI_BUS_PATH, AtSpiEvent, AtSpiNodeProperties, DbusMessageType, DbusWireError,
    MAX_DBUS_MESSAGE_BYTES, decode_dbus_message, encode_dbus_hello_call,
    encode_get_atspi_address_call, encode_sasl_external_auth, parse_sasl_ok_reply,
};
use crate::a11y::platform::protocol::{
    AtSpiBusEndpoint, is_truthy_a11y_env, parse_at_spi_bus_address,
};
use crate::a11y::platform::{NativeWindowHandle, PlatformA11yBackend, PlatformA11yBridge};
use crate::a11y::terminal_adapter::A11yAnnouncement;
use crate::a11y::tree::{A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yTreeUpdate};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const MAX_RECORDED_EVENTS: usize = 64;
const EMITTER_CHANNEL_CAPACITY: usize = 256;
const SOCKET_IO_TIMEOUT: Duration = Duration::from_millis(120);

/// Structured AT-SPI2 object/announcement event queued on Linux for diagnostics and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtSpiQueuedSignal {
    pub interface: &'static str,
    pub member: &'static str,
    pub object_path: String,
    pub detail: String,
    pub politeness: A11yLivePoliteness,
}

impl AtSpiQueuedSignal {
    fn from_event(event: &AtSpiEvent) -> Self {
        let (detail, politeness) = match event {
            AtSpiEvent::FocusChanged { label, .. } => {
                (format!("focused:{label}"), A11yLivePoliteness::Polite)
            }
            AtSpiEvent::TextCaretMoved { caret_offset, .. } => {
                (format!("caret:{caret_offset}"), A11yLivePoliteness::Off)
            }
            AtSpiEvent::TextSelectionChanged {
                start_utf16,
                end_utf16,
                ..
            } => (
                format!("{start_utf16}..{end_utf16}"),
                A11yLivePoliteness::Off,
            ),
            AtSpiEvent::TextInserted { offset, text, .. } => {
                let preview: String = text.chars().take(80).collect();
                (
                    format!("insert@{offset}:{preview}"),
                    A11yLivePoliteness::Off,
                )
            }
            AtSpiEvent::Announcement {
                message,
                politeness,
            } => (message.clone(), *politeness),
            AtSpiEvent::WindowActivate { title } => (title.clone(), A11yLivePoliteness::Off),
            AtSpiEvent::ChildrenChanged {
                added,
                child_index,
                child_id,
                ..
            } => (
                format!(
                    "{}[{}]:{}",
                    if *added { "add" } else { "remove" },
                    child_index,
                    child_id.raw()
                ),
                A11yLivePoliteness::Off,
            ),
            AtSpiEvent::PropertyChange {
                property, value, ..
            } => {
                let preview: String = value.chars().take(120).collect();
                (format!("{property}:{preview}"), A11yLivePoliteness::Off)
            }
        };
        Self {
            interface: event.interface(),
            member: event.member(),
            object_path: event.object_path(),
            detail,
            politeness,
        }
    }
}

#[derive(Debug)]
enum EmitterCommand {
    Send(AtSpiEvent),
    RefreshBus,
}

#[derive(Debug, Default)]
struct LinuxBridgeState {
    window: NativeWindowHandle,
    endpoint: Option<AtSpiBusEndpoint>,
    focused_node: Option<(A11yNodeId, A11yRole, String)>,
    last_revision: u64,
    nodes: HashMap<A11yNodeId, AtSpiNodeProperties>,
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

/// Pure-Rust Unix domain socket D-Bus client supporting SASL `EXTERNAL` auth, `Hello`,
/// `org.a11y.Bus.GetAddress`, and fire-and-forget AT-SPI2 `SIGNAL` emission.
struct PureRustDbusConn {
    stream: UnixStream,
    next_serial: u32,
}

impl PureRustDbusConn {
    fn connect(endpoint: &AtSpiBusEndpoint) -> Option<Self> {
        let stream = connect_unix_endpoint(endpoint)?;
        let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
        let mut conn = Self {
            stream,
            next_serial: 1,
        };
        if !conn.authenticate_external() {
            return None;
        }
        if !conn.send_hello() {
            return None;
        }
        Some(conn)
    }

    fn alloc_serial(&mut self) -> u32 {
        let s = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        s
    }

    fn authenticate_external(&mut self) -> bool {
        let uid = current_effective_uid();
        let auth_bytes = encode_sasl_external_auth(uid);
        if self.stream.write_all(&auth_bytes).is_err() {
            return false;
        }
        let mut line = String::new();
        {
            let mut reader = BufReader::new(&self.stream);
            if reader.read_line(&mut line).is_err() {
                return false;
            }
        }
        if parse_sasl_ok_reply(&line).is_none() {
            return false;
        }
        self.stream.write_all(b"BEGIN\r\n").is_ok()
    }

    fn read_reply_for(&mut self, expected_serial: u32) -> Option<String> {
        let mut buf = Vec::with_capacity(512);
        let mut chunk = [0u8; 512];
        for _ in 0..8 {
            match self.stream.read(&mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => {
                    if buf.len().saturating_add(n) > MAX_DBUS_MESSAGE_BYTES {
                        return None;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
            }
            loop {
                match decode_dbus_message(&buf) {
                    Ok((msg, consumed)) => {
                        let _ = buf.drain(..consumed);
                        if msg.reply_serial == Some(expected_serial) {
                            return match msg.msg_type {
                                DbusMessageType::MethodReturn => msg.body_first_string(),
                                _ => None,
                            };
                        }
                    }
                    Err(DbusWireError::Incomplete) => break,
                    Err(_) => return None,
                }
            }
        }
        None
    }

    fn send_hello(&mut self) -> bool {
        let serial = self.alloc_serial();
        let frame = encode_dbus_hello_call(serial);
        if self.stream.write_all(&frame).is_err() {
            return false;
        }
        self.read_reply_for(serial).is_some()
    }

    fn query_atspi_bus_address(&mut self) -> Option<String> {
        let serial = self.alloc_serial();
        let frame = encode_get_atspi_address_call(serial);
        if self.stream.write_all(&frame).is_err() {
            return None;
        }
        self.read_reply_for(serial)
    }

    fn emit_signal(&mut self, event: &AtSpiEvent) -> bool {
        let serial = self.alloc_serial();
        let frame = event.encode_dbus_signal(serial);
        self.stream.write_all(&frame).is_ok()
    }
}

fn current_effective_uid() -> u32 {
    // Read effective UID from `/proc/self/status` (`Uid:\t<real>\t<eff>\t...`) using pure Rust
    // without calling libc FFI.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                let mut fields = rest.split_whitespace();
                let real = fields.next().and_then(|s| s.parse::<u32>().ok());
                let eff = fields.next().and_then(|s| s.parse::<u32>().ok());
                if let Some(uid) = eff.or(real) {
                    return uid;
                }
            }
        }
    }
    std::env::var("UID")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1000)
}

fn connect_unix_endpoint(endpoint: &AtSpiBusEndpoint) -> Option<UnixStream> {
    match endpoint {
        AtSpiBusEndpoint::UnixPath(path) => {
            if !std::path::Path::new(path).exists() {
                return None;
            }
            UnixStream::connect(path).ok()
        }
        AtSpiBusEndpoint::UnixAbstract(name) => SocketAddr::from_abstract_name(name.as_bytes())
            .ok()
            .and_then(|addr| UnixStream::connect_addr(&addr).ok()),
    }
}

/// Discovers a reachable Linux AT-SPI2 accessibility bus endpoint using pure Rust:
/// 1. Explicit `$AT_SPI_BUS_ADDRESS`
/// 2. `$XDG_RUNTIME_DIR/at-spi/bus*` sockets published by `at-spi-bus-launcher`
/// 3. Pure-Rust D-Bus session bus query `org.a11y.Bus.GetAddress` on `$DBUS_SESSION_BUS_ADDRESS`
///    (or `$XDG_RUNTIME_DIR/bus`)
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
        let reachable = connect_unix_endpoint(&endpoint).is_some();
        return (Some(endpoint), reachable || env_enabled);
    }

    // 2. Standard `$XDG_RUNTIME_DIR/at-spi/bus*` sockets published by `at-spi-bus-launcher`.
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let at_spi_dir = PathBuf::from(&runtime_dir).join("at-spi");
        if let Ok(entries) = std::fs::read_dir(&at_spi_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with("bus") {
                    let path = entry.path().to_string_lossy().into_owned();
                    let endpoint = AtSpiBusEndpoint::UnixPath(path);
                    if connect_unix_endpoint(&endpoint).is_some() {
                        return (Some(endpoint), true);
                    }
                }
            }
        }
    }

    // 3. Query `org.a11y.Bus.GetAddress` on the D-Bus session bus (`DBUS_SESSION_BUS_ADDRESS`
    //    or `$XDG_RUNTIME_DIR/bus`).
    let session_endpoint = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .ok()
        .and_then(|addr| parse_at_spi_bus_address(&addr))
        .or_else(|| {
            std::env::var("XDG_RUNTIME_DIR").ok().and_then(|dir| {
                let path = PathBuf::from(dir).join("bus");
                path.exists()
                    .then(|| AtSpiBusEndpoint::UnixPath(path.to_string_lossy().into_owned()))
            })
        });

    if let Some(session_ep) = session_endpoint
        && let Some(mut session_conn) = PureRustDbusConn::connect(&session_ep)
        && let Some(atspi_addr) = session_conn.query_atspi_bus_address()
        && let Some(atspi_ep) = parse_at_spi_bus_address(&atspi_addr)
    {
        let reachable = connect_unix_endpoint(&atspi_ep).is_some();
        if reachable || env_enabled {
            return (Some(atspi_ep), true);
        }
    }

    (None, false)
}

/// Linux AT-SPI2 accessibility bridge with pure-Rust off-UI-thread bus discovery and D-Bus signal
/// emission via a bounded channel, accessible property mirroring, and headless-safe fallback.
#[derive(Debug)]
pub struct LinuxA11yBridge {
    active: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    dropped_events: AtomicU64,
    emitted_frames: Arc<AtomicU64>,
    state: Arc<Mutex<LinuxBridgeState>>,
    tx: Mutex<Option<mpsc::SyncSender<EmitterCommand>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for LinuxA11yBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxA11yBridge {
    /// Creates the Linux AT-SPI2 bridge without performing any blocking socket or filesystem I/O
    /// on the calling (UI) thread; bus discovery (`$AT_SPI_BUS_ADDRESS`,
    /// `$XDG_RUNTIME_DIR/at-spi/bus*`, or session-bus `org.a11y.Bus.GetAddress`) runs on the
    /// background `pawsh-atspi-dbus` worker thread.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<EmitterCommand>(EMITTER_CHANNEL_CAPACITY);
        let active = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let emitted_frames = Arc::new(AtomicU64::new(0));
        let state = Arc::new(Mutex::new(LinuxBridgeState::default()));

        let worker_active = Arc::clone(&active);
        let worker_shutdown = Arc::clone(&shutdown);
        let worker_emitted = Arc::clone(&emitted_frames);
        let worker_state = Arc::clone(&state);

        let worker = thread::Builder::new()
            .name("pawsh-atspi-dbus".to_string())
            .spawn(move || {
                run_emitter_loop(
                    &rx,
                    &worker_active,
                    &worker_shutdown,
                    &worker_state,
                    &worker_emitted,
                );
            })
            .ok();

        Self {
            active,
            shutdown,
            dropped_events: AtomicU64::new(0),
            emitted_frames,
            state,
            tx: Mutex::new(Some(tx)),
            worker: Mutex::new(worker),
        }
    }

    /// Requests an asynchronous re-probe of the Linux session AT-SPI2 bus on the background
    /// worker thread (zero UI-thread blocking I/O) and returns the currently cached active state.
    pub fn refresh_bus_status(&self) -> bool {
        if let Some(tx) = self.tx.lock().as_ref() {
            let _ = tx.try_send(EmitterCommand::RefreshBus);
        }
        self.active.load(Ordering::Acquire)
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

    /// Returns the mirrored AT-SPI2 accessible properties snapshot for `node_id`, if present.
    #[must_use]
    pub fn node_properties(&self, node_id: A11yNodeId) -> Option<AtSpiNodeProperties> {
        self.state.lock().nodes.get(&node_id).cloned()
    }

    /// Returns the count of D-Bus wire frames written to the live AT-SPI2 socket.
    #[must_use]
    pub fn emitted_frame_count(&self) -> u64 {
        self.emitted_frames.load(Ordering::Relaxed)
    }

    /// Returns the count of events dropped due to bounded-channel backpressure.
    #[must_use]
    pub fn dropped_event_count(&self) -> u64 {
        self.dropped_events.load(Ordering::Relaxed)
    }

    /// Drains structured AT-SPI2 signals queued while the bus is active.
    pub fn drain_queued_signals(&self) -> Vec<AtSpiQueuedSignal> {
        self.state.lock().signals.drain(..).collect()
    }

    fn dispatch_event(&self, event: AtSpiEvent) {
        let queued = AtSpiQueuedSignal::from_event(&event);
        self.state.lock().push_signal(queued);
        let sent = self
            .tx
            .lock()
            .as_ref()
            .is_some_and(|tx| tx.try_send(EmitterCommand::Send(event)).is_ok());
        if !sent {
            self.dropped_events.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for LinuxA11yBridge {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        // Drop the sender BEFORE joining the worker so `rx.recv()` wakes immediately with
        // `Err(RecvError)` even when the bounded channel was completely full (zero deadlock).
        let _ = self.tx.lock().take();
        let worker = self.worker.lock().take();
        if let Some(handle) = worker {
            let _ = handle.join();
        }
    }
}

fn run_emitter_loop(
    rx: &mpsc::Receiver<EmitterCommand>,
    active: &AtomicBool,
    shutdown: &AtomicBool,
    state: &Mutex<LinuxBridgeState>,
    emitted_frames: &AtomicU64,
) {
    if shutdown.load(Ordering::Acquire) {
        return;
    }
    let (endpoint, discovered_active) = discover_at_spi_bus();
    if discovered_active {
        tracing::debug!(
            ?endpoint,
            path = ATSPI_BUS_PATH,
            "AT-SPI2 accessibility bus discovered"
        );
    } else {
        tracing::debug!(
            "no active AT-SPI2 accessibility bus detected; running in low-overhead standby"
        );
    }
    state.lock().endpoint.clone_from(&endpoint);
    active.store(discovered_active, Ordering::Release);

    if shutdown.load(Ordering::Acquire) {
        return;
    }
    let conn: Option<PureRustDbusConn> = endpoint.as_ref().and_then(PureRustDbusConn::connect);
    run_emitter_commands(rx, endpoint, conn, active, shutdown, state, emitted_frames);
}

fn run_emitter_commands(
    rx: &mpsc::Receiver<EmitterCommand>,
    mut endpoint: Option<AtSpiBusEndpoint>,
    mut conn: Option<PureRustDbusConn>,
    active: &AtomicBool,
    shutdown: &AtomicBool,
    state: &Mutex<LinuxBridgeState>,
    emitted_frames: &AtomicU64,
) {
    while let Ok(cmd) = rx.recv() {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        match cmd {
            EmitterCommand::RefreshBus => {
                let (next_ep, next_active) = discover_at_spi_bus();
                endpoint = next_ep;
                state.lock().endpoint.clone_from(&endpoint);
                active.store(next_active, Ordering::Release);
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
                conn = endpoint.as_ref().and_then(PureRustDbusConn::connect);
            }
            EmitterCommand::Send(event) => {
                if conn.is_none()
                    && let Some(ref ep) = endpoint
                {
                    conn = PureRustDbusConn::connect(ep);
                }
                if let Some(active_conn) = conn.as_mut() {
                    if active_conn.emit_signal(&event) {
                        emitted_frames.fetch_add(1, Ordering::Relaxed);
                    } else {
                        // Drop broken socket cleanly; next event retries non-blocking connect.
                        conn = None;
                    }
                }
            }
        }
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
        let mut child_events = Vec::new();
        {
            let mut guard = self.state.lock();
            guard.last_revision = update.revision;
            for &rem_id in &update.removed {
                let parent_id = guard
                    .nodes
                    .remove(&rem_id)
                    .and_then(|props| props.parent_id)
                    .unwrap_or(A11yNodeId::ROOT);
                child_events.push(AtSpiEvent::ChildrenChanged {
                    parent_id,
                    added: false,
                    child_index: 0,
                    child_id: rem_id,
                });
            }
            for (idx, node) in update.added.iter().enumerate() {
                guard
                    .nodes
                    .insert(node.id, AtSpiNodeProperties::from_node(node));
                child_events.push(AtSpiEvent::ChildrenChanged {
                    parent_id: node.parent.unwrap_or(A11yNodeId::ROOT),
                    added: true,
                    child_index: idx,
                    child_id: node.id,
                });
            }
            for node in &update.updated {
                guard
                    .nodes
                    .insert(node.id, AtSpiNodeProperties::from_node(node));
            }
        }
        for ev in child_events {
            self.dispatch_event(ev);
        }
    }

    fn notify_focus_changed(&self, node: &A11yNode) {
        if !self.is_active() {
            return;
        }
        {
            let mut guard = self.state.lock();
            guard.focused_node = Some((node.id, node.role, node.label.clone()));
            guard
                .nodes
                .insert(node.id, AtSpiNodeProperties::from_node(node));
        }
        self.dispatch_event(AtSpiEvent::FocusChanged {
            node_id: node.id,
            focused: true,
            label: node.label.clone(),
            role: node.role,
        });
    }

    fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
        if !self.is_active() {
            return;
        }
        if let Some(props) = self.state.lock().nodes.get_mut(&node_id) {
            props.text_value = Some(value.to_string());
        }
        self.dispatch_event(AtSpiEvent::PropertyChange {
            node_id,
            property: "accessible-value",
            value: value.chars().take(120).collect(),
        });
    }

    fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
        if !self.is_active() {
            return;
        }
        if let Some(props) = self.state.lock().nodes.get_mut(&node_id) {
            props.name = name.to_string();
        }
        self.dispatch_event(AtSpiEvent::PropertyChange {
            node_id,
            property: "accessible-name",
            value: name.to_string(),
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
        if let Some(props) = self.state.lock().nodes.get_mut(&node_id) {
            props.selection_utf16 = Some((start_utf16, end_utf16));
        }
        self.dispatch_event(AtSpiEvent::TextSelectionChanged {
            node_id,
            start_utf16,
            end_utf16,
        });
    }

    fn notify_caret_moved(&self, node_id: A11yNodeId, char_offset: usize) {
        if !self.is_active() {
            return;
        }
        if let Some(props) = self.state.lock().nodes.get_mut(&node_id) {
            props.caret_offset = char_offset;
        }
        self.dispatch_event(AtSpiEvent::TextCaretMoved {
            node_id,
            caret_offset: char_offset,
        });
    }

    fn notify_text_inserted(&self, node_id: A11yNodeId, offset: usize, text: &str) {
        if !self.is_active() || text.is_empty() {
            return;
        }
        self.dispatch_event(AtSpiEvent::TextInserted {
            node_id,
            offset,
            text: text.chars().take(240).collect(),
        });
    }

    fn notify_window_activated(&self, title: &str) {
        if !self.is_active() {
            return;
        }
        self.dispatch_event(AtSpiEvent::WindowActivate {
            title: title.to_string(),
        });
    }

    fn announce(&self, announcement: &A11yAnnouncement) {
        if announcement.politeness == A11yLivePoliteness::Off || !self.is_active() {
            return;
        }
        self.dispatch_event(AtSpiEvent::Announcement {
            message: announcement.message.clone(),
            politeness: announcement.politeness,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::a11y::atspi_dbus::atspi_object_path_for_node;
    use crate::a11y::tree::A11yTree;

    fn make_active_test_bridge_without_worker() -> (LinuxA11yBridge, mpsc::Receiver<EmitterCommand>)
    {
        let (tx, rx) = mpsc::sync_channel::<EmitterCommand>(EMITTER_CHANNEL_CAPACITY);
        let bridge = LinuxA11yBridge {
            active: Arc::new(AtomicBool::new(true)),
            shutdown: Arc::new(AtomicBool::new(false)),
            dropped_events: AtomicU64::new(0),
            emitted_frames: Arc::new(AtomicU64::new(0)),
            state: Arc::new(Mutex::new(LinuxBridgeState::default())),
            tx: Mutex::new(Some(tx)),
            worker: Mutex::new(None),
        };
        (bridge, rx)
    }

    #[test]
    fn linux_bridge_drop_never_deadlocks_when_channel_is_full() {
        let (tx, rx) = mpsc::sync_channel::<EmitterCommand>(EMITTER_CHANNEL_CAPACITY);
        let active = Arc::new(AtomicBool::new(true));
        let shutdown = Arc::new(AtomicBool::new(false));
        let emitted_frames = Arc::new(AtomicU64::new(0));
        let state = Arc::new(Mutex::new(LinuxBridgeState::default()));

        // Gate worker start until the test thread has deterministically saturated `tx`.
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let worker_active = Arc::clone(&active);
        let worker_shutdown = Arc::clone(&shutdown);
        let worker_emitted = Arc::clone(&emitted_frames);
        let worker_state = Arc::clone(&state);
        let handle = thread::Builder::new()
            .name("pawsh-atspi-test".to_string())
            .spawn(move || {
                let _ = gate_rx.recv();
                run_emitter_commands(
                    &rx,
                    None,
                    None,
                    &worker_active,
                    &worker_shutdown,
                    &worker_state,
                    &worker_emitted,
                );
            })
            .expect("spawn test worker");

        let bridge = LinuxA11yBridge {
            active,
            shutdown,
            dropped_events: AtomicU64::new(0),
            emitted_frames,
            state,
            tx: Mutex::new(Some(tx)),
            worker: Mutex::new(Some(handle)),
        };

        for i in 0..(EMITTER_CHANNEL_CAPACITY + 64) {
            bridge.notify_caret_moved(A11yNodeId(42), i);
        }
        assert_eq!(
            bridge.dropped_event_count(),
            64,
            "bounded channel must be saturated before Drop"
        );

        let _ = gate_tx.send(());
        drop(bridge);
    }

    #[test]
    fn linux_bridge_removal_emits_actual_parent_object_path() {
        let (bridge, _rx) = make_active_test_bridge_without_worker();

        let tree_a = A11yTree::new(A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, "Pawsh"));
        let mut tree_b = tree_a.clone();
        tree_b
            .upsert_node(
                A11yNodeId::ROOT,
                A11yNode::new(A11yNodeId(400), A11yRole::Dialog, "Settings"),
            )
            .expect("insert dialog");
        tree_b
            .upsert_node(
                A11yNodeId(400),
                A11yNode::new(A11yNodeId(401), A11yRole::Button, "Close"),
            )
            .expect("insert close button");
        let add_update = tree_a.diff_to(&tree_b).expect("add diff");
        bridge.push_tree_update(&add_update);
        assert_eq!(
            bridge
                .node_properties(A11yNodeId(401))
                .and_then(|p| p.parent_id),
            Some(A11yNodeId(400))
        );
        let _ = bridge.drain_queued_signals();

        let mut tree_c = tree_b.clone();
        let _ = tree_c.remove_subtree(A11yNodeId(401));
        let remove_update = tree_b.diff_to(&tree_c).expect("remove diff");
        bridge.push_tree_update(&remove_update);

        let signals = bridge.drain_queued_signals();
        assert!(signals.iter().any(|sig| {
            sig.member == "ChildrenChanged"
                && sig.object_path == atspi_object_path_for_node(A11yNodeId(400))
                && sig.detail.starts_with("remove")
        }));
    }
}
