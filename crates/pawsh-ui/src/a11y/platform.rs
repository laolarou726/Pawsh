//! Cross-platform accessibility bridge abstraction (`PlatformA11yBridge`), deterministic test
//! double (`TestA11yBridge`), platform factory (`create_platform_bridge`), and shared OS protocol
//! constants/parsers verified across all targets.

use crate::a11y::terminal_adapter::A11yAnnouncement;
use crate::a11y::tree::{A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yTreeUpdate};
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};

/// Active native or test accessibility bridge backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlatformA11yBackend {
    /// Windows Win32 `NotifyWinEvent` + dynamic `uiautomationcore.dll` UIA notifications.
    WindowsUiaWinEvent,
    /// macOS AppKit `NSAccessibilityPostNotificationWithUserInfo` (VoiceOver).
    MacOsNsAccessibility,
    /// Linux AT-SPI2 / D-Bus session accessibility bus bridge.
    LinuxAtSpi2,
    /// Deterministic in-memory recording bridge for automated tests.
    Test,
    /// Inert fallback bridge on unsupported platforms.
    Noop,
}

/// Platform-neutral native window handle captured for OS accessibility event routing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NativeWindowHandle {
    #[default]
    None,
    /// Windows `HWND` handle value (`isize`).
    Win32(isize),
    /// macOS `NSView*` pointer address (`usize`).
    AppKit(usize),
    /// Linux X11 window identifier (`u64`).
    X11(u64),
    /// Linux Wayland surface present (AT-SPI2 routes via session D-Bus).
    Wayland,
}

impl NativeWindowHandle {
    /// Extracts a [`NativeWindowHandle`] from a [`raw_window_handle::RawWindowHandle`].
    #[must_use]
    pub fn from_raw(raw: RawWindowHandle) -> Self {
        match raw {
            RawWindowHandle::Win32(h) => Self::Win32(h.hwnd.get()),
            RawWindowHandle::AppKit(h) => Self::AppKit(h.ns_view.as_ptr() as usize),
            // `c_ulong` is `u32` on Windows and `u64` on 64-bit Unix.
            #[allow(
                clippy::useless_conversion,
                reason = "c_ulong is u32 on Windows and u64 on 64-bit Unix"
            )]
            RawWindowHandle::Xlib(h) => Self::X11(u64::from(h.window)),
            RawWindowHandle::Xcb(h) => Self::X11(u64::from(h.window.get())),
            RawWindowHandle::Wayland(_) => Self::Wayland,
            _ => Self::None,
        }
    }

    /// Extracts a [`NativeWindowHandle`] from a live GPUI [`gpui_kit::Window`].
    #[must_use]
    pub fn from_gpui_window(window: &gpui_kit::Window) -> Self {
        HasWindowHandle::window_handle(window).map_or(Self::None, |h| Self::from_raw(h.as_raw()))
    }
}

/// Recorded accessibility event emitted to a [`PlatformA11yBridge`].
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformA11yEvent {
    TreeUpdated(A11yTreeUpdate),
    FocusChanged {
        node_id: A11yNodeId,
        role: A11yRole,
        label: String,
    },
    ValueChanged {
        node_id: A11yNodeId,
        value: String,
    },
    NameChanged {
        node_id: A11yNodeId,
        name: String,
    },
    TextSelectionChanged {
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    },
    CaretMoved {
        node_id: A11yNodeId,
        char_offset: usize,
    },
    TextInserted {
        node_id: A11yNodeId,
        offset: usize,
        text: String,
    },
    WindowActivated {
        title: String,
    },
    Announcement(A11yAnnouncement),
}

/// Unified platform accessibility bridge interface implemented for Windows, macOS, Linux, and tests.
pub trait PlatformA11yBridge: Send + Sync {
    /// Identifies which OS or test backend powers this bridge.
    fn backend(&self) -> PlatformA11yBackend;

    /// Returns `true` when an assistive technology / screen reader is actively listening.
    ///
    /// When `false`, callers and bridge implementations skip expensive tree/event serialization.
    fn is_active(&self) -> bool;

    /// Associates a native OS window handle with this bridge for window-scoped OS notifications.
    fn attach_window(&self, handle: NativeWindowHandle);

    /// Pushes an incremental [`A11yTreeUpdate`] to the platform bridge.
    fn push_tree_update(&self, update: &A11yTreeUpdate);

    /// Signals that keyboard focus moved to `node`.
    fn notify_focus_changed(&self, node: &A11yNode);

    /// Signals that a node's accessible text or control value changed.
    fn notify_value_changed(&self, node_id: A11yNodeId, value: &str);

    /// Signals that a node's accessible name/label changed.
    fn notify_name_changed(&self, node_id: A11yNodeId, name: &str);

    /// Signals that a text control or terminal's UTF-16 selection range changed.
    fn notify_text_selection_changed(
        &self,
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    );

    /// Signals that the terminal or text-input caret moved to `char_offset`.
    fn notify_caret_moved(&self, _node_id: A11yNodeId, _char_offset: usize) {}

    /// Signals that text was inserted into a terminal or text-input control at `offset`.
    fn notify_text_inserted(&self, _node_id: A11yNodeId, _offset: usize, _text: &str) {}

    /// Signals that the top-level window became active with `title`.
    fn notify_window_activated(&self, _title: &str) {}

    /// Dispatches a live announcement (polite or assertive) to the active screen reader.
    fn announce(&self, announcement: &A11yAnnouncement);
}

/// Creates the native OS [`PlatformA11yBridge`] for the current compilation target.
#[must_use]
pub fn create_platform_bridge() -> Box<dyn PlatformA11yBridge> {
    #[cfg(windows)]
    {
        Box::new(crate::a11y::platform_windows::WindowsA11yBridge::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(crate::a11y::platform_macos::MacOsA11yBridge::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(crate::a11y::platform_linux::LinuxA11yBridge::new())
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Box::new(NoopA11yBridge)
    }
}

/// Inert no-op [`PlatformA11yBridge`] fallback.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopA11yBridge;

impl PlatformA11yBridge for NoopA11yBridge {
    fn backend(&self) -> PlatformA11yBackend {
        PlatformA11yBackend::Noop
    }

    fn is_active(&self) -> bool {
        false
    }

    fn attach_window(&self, _handle: NativeWindowHandle) {}

    fn push_tree_update(&self, _update: &A11yTreeUpdate) {}

    fn notify_focus_changed(&self, _node: &A11yNode) {}

    fn notify_value_changed(&self, _node_id: A11yNodeId, _value: &str) {}

    fn notify_name_changed(&self, _node_id: A11yNodeId, _name: &str) {}

    fn notify_text_selection_changed(
        &self,
        _node_id: A11yNodeId,
        _start_utf16: usize,
        _end_utf16: usize,
    ) {
    }

    fn announce(&self, _announcement: &A11yAnnouncement) {}
}

/// Deterministic in-memory [`PlatformA11yBridge`] recording every event for cross-platform tests.
#[derive(Debug)]
pub struct TestA11yBridge {
    active: AtomicBool,
    window: Mutex<NativeWindowHandle>,
    events: Mutex<Vec<PlatformA11yEvent>>,
}

impl Default for TestA11yBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl TestA11yBridge {
    /// Creates an active [`TestA11yBridge`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_active(true)
    }

    /// Creates a [`TestA11yBridge`] with explicit initial `active` status.
    #[must_use]
    pub fn with_active(active: bool) -> Self {
        Self {
            active: AtomicBool::new(active),
            window: Mutex::new(NativeWindowHandle::None),
            events: Mutex::new(Vec::new()),
        }
    }

    /// Toggles whether this test bridge reports an active assistive technology listener.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::SeqCst);
    }

    /// Returns the attached [`NativeWindowHandle`].
    #[must_use]
    pub fn attached_window(&self) -> NativeWindowHandle {
        *self.window.lock()
    }

    /// Returns a cloned snapshot of all recorded [`PlatformA11yEvent`]s.
    #[must_use]
    pub fn events(&self) -> Vec<PlatformA11yEvent> {
        self.events.lock().clone()
    }

    /// Returns all recorded [`A11yAnnouncement`]s in dispatch order.
    #[must_use]
    pub fn announcements(&self) -> Vec<A11yAnnouncement> {
        self.events
            .lock()
            .iter()
            .filter_map(|e| match e {
                PlatformA11yEvent::Announcement(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }

    /// Clears all recorded events.
    pub fn clear(&self) {
        self.events.lock().clear();
    }
}

impl PlatformA11yBridge for TestA11yBridge {
    fn backend(&self) -> PlatformA11yBackend {
        PlatformA11yBackend::Test
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    fn attach_window(&self, handle: NativeWindowHandle) {
        *self.window.lock() = handle;
    }

    fn push_tree_update(&self, update: &A11yTreeUpdate) {
        if !self.is_active() || update.is_empty() {
            return;
        }
        self.events
            .lock()
            .push(PlatformA11yEvent::TreeUpdated(update.clone()));
    }

    fn notify_focus_changed(&self, node: &A11yNode) {
        if !self.is_active() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::FocusChanged {
            node_id: node.id,
            role: node.role,
            label: node.label.clone(),
        });
    }

    fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
        if !self.is_active() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::ValueChanged {
            node_id,
            value: value.to_string(),
        });
    }

    fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
        if !self.is_active() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::NameChanged {
            node_id,
            name: name.to_string(),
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
        self.events
            .lock()
            .push(PlatformA11yEvent::TextSelectionChanged {
                node_id,
                start_utf16,
                end_utf16,
            });
    }

    fn notify_caret_moved(&self, node_id: A11yNodeId, char_offset: usize) {
        if !self.is_active() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::CaretMoved {
            node_id,
            char_offset,
        });
    }

    fn notify_text_inserted(&self, node_id: A11yNodeId, offset: usize, text: &str) {
        if !self.is_active() || text.is_empty() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::TextInserted {
            node_id,
            offset,
            text: text.to_string(),
        });
    }

    fn notify_window_activated(&self, title: &str) {
        if !self.is_active() {
            return;
        }
        self.events.lock().push(PlatformA11yEvent::WindowActivated {
            title: title.to_string(),
        });
    }

    fn announce(&self, announcement: &A11yAnnouncement) {
        if !self.is_active() || announcement.politeness == A11yLivePoliteness::Off {
            return;
        }
        self.events
            .lock()
            .push(PlatformA11yEvent::Announcement(announcement.clone()));
    }
}

/// Platform-independent OS accessibility wire constants and parsers (compiled & tested on all OSes).
pub mod protocol {
    use crate::a11y::tree::{A11yLivePoliteness, A11yNodeId};

    // --- Windows WinEvent & UI Automation constants ---

    pub const WIN_EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
    pub const WIN_EVENT_OBJECT_REORDER: u32 = 0x8004;
    pub const WIN_EVENT_OBJECT_FOCUS: u32 = 0x8005;
    pub const WIN_EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
    pub const WIN_EVENT_OBJECT_VALUECHANGE: u32 = 0x800E;
    pub const WIN_EVENT_OBJECT_TEXTSELECTIONCHANGED: u32 = 0x8014;
    pub const WIN_EVENT_OBJECT_LIVEREGIONCHANGED: u32 = 0x8019;
    pub const WIN_OBJID_CLIENT: i32 = -4;
    pub const WIN_CHILDID_SELF: i32 = 0;

    /// `UIA_AutomationFocusChangedEventId` (`20005`) from `UIAutomationClient.h`.
    pub const UIA_AUTOMATION_FOCUS_CHANGED_EVENT_ID: i32 = 20005;
    /// `UIA_Text_TextSelectionChangedEventId` (`20014`) from `UIAutomationClient.h`.
    pub const UIA_TEXT_SELECTION_CHANGED_EVENT_ID: i32 = 20014;
    /// `UIA_Text_TextChangedEventId` (`20015`) from `UIAutomationClient.h`.
    pub const UIA_TEXT_CHANGED_EVENT_ID: i32 = 20015;
    /// `NotificationKind_Other` (`4`) from `UIAutomationCore.h`.
    pub const UIA_NOTIFICATION_KIND_OTHER: i32 = 4;
    /// `NotificationProcessing_ImportantAll` (`0`) — interrupts screen reader immediately.
    pub const UIA_NOTIFICATION_PROCESSING_IMPORTANT_ALL: i32 = 0;
    /// `NotificationProcessing_CurrentThenMostRecent` (`3`) — polite, drops stale backlog.
    pub const UIA_NOTIFICATION_PROCESSING_CURRENT_THEN_MOST_RECENT: i32 = 3;

    /// Maps an [`A11yNodeId`] to a non-negative Win32 `NotifyWinEvent` `idChild` value.
    #[inline]
    #[must_use]
    pub const fn win_child_id_for_node(node_id: A11yNodeId) -> i32 {
        if node_id.raw() <= A11yNodeId::ROOT.raw() {
            WIN_CHILDID_SELF
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "modulo (i32::MAX - 1) strictly bounds the value below i32::MAX"
            )]
            let child_offset = (node_id.raw() % ((i32::MAX as u64) - 1)) as i32;
            child_offset + 1
        }
    }

    /// Maps [`A11yLivePoliteness`] to Windows UIA `NotificationProcessing`.
    #[inline]
    #[must_use]
    pub const fn uia_notification_processing(politeness: A11yLivePoliteness) -> i32 {
        match politeness {
            A11yLivePoliteness::Assertive => UIA_NOTIFICATION_PROCESSING_IMPORTANT_ALL,
            A11yLivePoliteness::Polite | A11yLivePoliteness::Off => {
                UIA_NOTIFICATION_PROCESSING_CURRENT_THEN_MOST_RECENT
            }
        }
    }

    // --- macOS NSAccessibility notification & priority constants ---

    pub const MACOS_ANNOUNCEMENT_REQUESTED: &str = "AXAnnouncementRequested";
    pub const MACOS_FOCUSED_UI_ELEMENT_CHANGED: &str = "AXFocusedUIElementChanged";
    pub const MACOS_VALUE_CHANGED: &str = "AXValueChanged";
    pub const MACOS_TITLE_CHANGED: &str = "AXTitleChanged";
    pub const MACOS_SELECTED_TEXT_CHANGED: &str = "AXSelectedTextChanged";
    pub const MACOS_MAIN_WINDOW_CHANGED: &str = "AXMainWindowChanged";
    pub const MACOS_LAYOUT_CHANGED: &str = "AXLayoutChanged";
    pub const MACOS_ANNOUNCEMENT_KEY: &str = "AXAnnouncementKey";
    pub const MACOS_PRIORITY_KEY: &str = "AXPriorityKey";
    pub const MACOS_PRIORITY_LOW: i64 = 10;
    pub const MACOS_PRIORITY_MEDIUM: i64 = 50;
    pub const MACOS_PRIORITY_HIGH: i64 = 90;

    /// Maps [`A11yLivePoliteness`] to macOS `NSAccessibilityPriorityLevel`.
    #[inline]
    #[must_use]
    pub const fn macos_announcement_priority(politeness: A11yLivePoliteness) -> i64 {
        match politeness {
            A11yLivePoliteness::Assertive => MACOS_PRIORITY_HIGH,
            A11yLivePoliteness::Polite => MACOS_PRIORITY_MEDIUM,
            A11yLivePoliteness::Off => MACOS_PRIORITY_LOW,
        }
    }

    // --- Linux AT-SPI2 / D-Bus constants & address parser ---

    pub const ATSPI_BUS_OBJECT_PATH: &str = "/org/a11y/bus";
    pub const ATSPI_BUS_INTERFACE: &str = "org.a11y.Bus";
    pub const ATSPI_EVENT_OBJECT_INTERFACE: &str = "org.a11y.atspi.Event.Object";

    /// Parsed Linux AT-SPI2 / D-Bus Unix domain socket endpoint.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub enum AtSpiBusEndpoint {
        /// Filesystem Unix socket (`unix:path=/run/user/1000/at-spi/bus_0`).
        UnixPath(String),
        /// Linux abstract namespace Unix socket (`unix:abstract=/tmp/dbus-...`).
        UnixAbstract(String),
    }

    /// Parses a D-Bus / AT-SPI2 address string (e.g. `unix:path=/run/user/1000/at-spi/bus_0,guid=abc`
    /// or `unix:abstract=/tmp/dbus-12345`) into an [`AtSpiBusEndpoint`].
    #[must_use]
    pub fn parse_at_spi_bus_address(raw: &str) -> Option<AtSpiBusEndpoint> {
        for segment in raw.split(';') {
            let trimmed = segment.trim();
            let Some(rest) = trimmed.strip_prefix("unix:") else {
                continue;
            };
            for kv in rest.split(',') {
                let Some((k, v)) = kv.split_once('=') else {
                    continue;
                };
                let decoded = percent_decode_dbus(v.trim());
                if decoded.is_empty() {
                    continue;
                }
                match k.trim() {
                    "path" => return Some(AtSpiBusEndpoint::UnixPath(decoded)),
                    "abstract" => return Some(AtSpiBusEndpoint::UnixAbstract(decoded)),
                    _ => {}
                }
            }
        }
        None
    }

    /// Evaluates common Linux accessibility environment flag strings (`"1"`, `"true"`, `"yes"`, `"on"`).
    #[must_use]
    pub fn is_truthy_a11y_env(raw: &str) -> bool {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    }

    fn percent_decode_dbus(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && i + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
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

    const fn hex_val(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::protocol::*;
    use super::*;

    #[test]
    fn test_bridge_respects_active_state_and_records_events() {
        let bridge = TestA11yBridge::with_active(false);
        assert_eq!(bridge.backend(), PlatformA11yBackend::Test);
        assert!(!bridge.is_active());

        let ann = A11yAnnouncement {
            message: "Command succeeded".to_string(),
            politeness: A11yLivePoliteness::Polite,
            timestamp_ms: 42,
        };
        bridge.announce(&ann);
        assert!(
            bridge.events().is_empty(),
            "inactive bridge must drop events"
        );

        bridge.set_active(true);
        assert!(bridge.is_active());
        bridge.attach_window(NativeWindowHandle::Win32(0x1234));
        assert_eq!(bridge.attached_window(), NativeWindowHandle::Win32(0x1234));

        let node = A11yNode::new(A11yNodeId(7), A11yRole::Button, "Connect");
        bridge.notify_focus_changed(&node);
        bridge.notify_name_changed(A11yNodeId(7), "Reconnect");
        bridge.notify_value_changed(A11yNodeId(7), "ready");
        bridge.notify_text_selection_changed(A11yNodeId(8), 2, 10);
        bridge.announce(&ann);

        assert_eq!(bridge.events().len(), 5);
        assert_eq!(bridge.announcements(), vec![ann]);

        bridge.clear();
        assert_eq!(bridge.events().len(), 0);
    }

    #[test]
    fn create_platform_bridge_smoke_test() {
        let bridge = create_platform_bridge();
        #[cfg(windows)]
        assert_eq!(bridge.backend(), PlatformA11yBackend::WindowsUiaWinEvent);
        #[cfg(target_os = "macos")]
        assert_eq!(bridge.backend(), PlatformA11yBackend::MacOsNsAccessibility);
        #[cfg(target_os = "linux")]
        assert_eq!(bridge.backend(), PlatformA11yBackend::LinuxAtSpi2);

        // Must never panic regardless of whether a screen reader is running.
        let _active = bridge.is_active();
        bridge.notify_focus_changed(&A11yNode::new(
            A11yNodeId(2),
            A11yRole::Terminal,
            "Terminal",
        ));
        bridge.announce(&A11yAnnouncement {
            message: "Smoke test".to_string(),
            politeness: A11yLivePoliteness::Polite,
            timestamp_ms: 1,
        });
    }

    #[test]
    fn cross_platform_protocol_mappings_and_at_spi_parser_are_exact() {
        assert_eq!(win_child_id_for_node(A11yNodeId::ROOT), WIN_CHILDID_SELF);
        assert!(win_child_id_for_node(A11yNodeId(42)) > 0);
        assert_eq!(
            uia_notification_processing(A11yLivePoliteness::Assertive),
            UIA_NOTIFICATION_PROCESSING_IMPORTANT_ALL
        );
        assert_eq!(
            uia_notification_processing(A11yLivePoliteness::Polite),
            UIA_NOTIFICATION_PROCESSING_CURRENT_THEN_MOST_RECENT
        );
        assert_eq!(
            macos_announcement_priority(A11yLivePoliteness::Assertive),
            MACOS_PRIORITY_HIGH
        );
        assert_eq!(
            macos_announcement_priority(A11yLivePoliteness::Polite),
            MACOS_PRIORITY_MEDIUM
        );

        assert_eq!(
            parse_at_spi_bus_address("unix:path=/run/user/1000/at-spi/bus_0,guid=abcdef"),
            Some(AtSpiBusEndpoint::UnixPath(
                "/run/user/1000/at-spi/bus_0".to_string()
            ))
        );
        assert_eq!(
            parse_at_spi_bus_address("unix:abstract=/tmp/dbus-abc%201,guid=001"),
            Some(AtSpiBusEndpoint::UnixAbstract(
                "/tmp/dbus-abc 1".to_string()
            ))
        );
        assert_eq!(parse_at_spi_bus_address("tcp:host=127.0.0.1"), None);
        assert!(is_truthy_a11y_env("1"));
        assert!(is_truthy_a11y_env("TRUE"));
        assert!(!is_truthy_a11y_env("0"));
    }
}
