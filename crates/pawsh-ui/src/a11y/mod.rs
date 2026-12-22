//! Platform accessibility tree, deterministic keyboard focus traversal & modal focus-trap
//! stack, terminal screen-reader text/announcement adapter, and native OS accessibility bridges
//! (Windows UIA/WinEvent, macOS NSAccessibility, Linux AT-SPI2).

pub mod focus;
pub mod i18n;
pub mod platform;
#[cfg(target_os = "linux")]
pub mod platform_linux;
#[cfg(target_os = "macos")]
pub mod platform_macos;
#[cfg(windows)]
pub mod platform_windows;
pub mod terminal_adapter;
pub mod tree;

pub use focus::{
    FocusDirection, FocusEntry, FocusKeyEvent, FocusMoveOutcome, FocusScopeId, FocusTrapManager,
    RovingKey,
};
pub use i18n::{A11Y_BUNDLE_EN, A11Y_BUNDLE_ZH_CN, A11Y_BUNDLES, A11yKey, a11y_format, a11y_text};
pub use platform::{
    NativeWindowHandle, NoopA11yBridge, PlatformA11yBackend, PlatformA11yBridge, PlatformA11yEvent,
    TestA11yBridge, create_platform_bridge,
};
pub use terminal_adapter::{
    A11yAnnouncement, AnnouncementQueueConfig, TerminalA11yAdapter, TerminalA11yModeState,
    TerminalCursorA11ySummary, TerminalTextIndex,
};
pub use tree::{
    A11yBounds, A11yIdGenerator, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yState,
    A11yTree, A11yTreeError, A11yTreeUpdate,
};

use pawsh_core::{Locale, TerminalSnapshot};
use std::ops::Range;

/// High-level facade coordinating [`A11yTree`], [`FocusTrapManager`], [`TerminalA11yAdapter`],
/// and [`PlatformA11yBridge`] for clean window-level integration.
pub struct A11yController {
    tree: A11yTree,
    focus: FocusTrapManager,
    terminal: TerminalA11yAdapter,
    bridge: Box<dyn PlatformA11yBridge>,
    last_selection_utf16: Option<Range<usize>>,
}

impl A11yController {
    /// Creates a new [`A11yController`] backed by the active OS [`create_platform_bridge`].
    #[must_use]
    pub fn new(window_title: impl Into<String>, locale: Locale) -> Self {
        Self::with_bridge(window_title, locale, create_platform_bridge())
    }

    /// Creates a new [`A11yController`] with an explicit [`PlatformA11yBridge`] (e.g. [`TestA11yBridge`]).
    #[must_use]
    pub fn with_bridge(
        window_title: impl Into<String>,
        locale: Locale,
        bridge: Box<dyn PlatformA11yBridge>,
    ) -> Self {
        let root = A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, window_title);
        Self {
            tree: A11yTree::new(root),
            focus: FocusTrapManager::new(),
            terminal: TerminalA11yAdapter::new(locale),
            bridge,
            last_selection_utf16: None,
        }
    }

    /// Attaches a native window handle to the underlying OS accessibility bridge.
    pub fn attach_window(&self, handle: NativeWindowHandle) {
        self.bridge.attach_window(handle);
    }

    /// Extracts and attaches the native window handle from a live GPUI [`gpui_kit::Window`].
    pub fn attach_gpui_window(&self, window: &gpui_kit::Window) {
        self.bridge
            .attach_window(NativeWindowHandle::from_gpui_window(window));
    }

    /// Returns `true` when an assistive technology client is actively listening.
    #[inline]
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.bridge.is_active()
    }

    /// Updates the bilingual [`Locale`] (`en` / `zh-CN`) used for summaries and live announcements.
    pub fn set_locale(&mut self, locale: Locale) {
        self.terminal.set_locale(locale);
    }

    #[inline]
    #[must_use]
    pub const fn tree(&self) -> &A11yTree {
        &self.tree
    }

    #[inline]
    pub fn tree_mut(&mut self) -> &mut A11yTree {
        &mut self.tree
    }

    #[inline]
    #[must_use]
    pub const fn focus_manager(&self) -> &FocusTrapManager {
        &self.focus
    }

    #[inline]
    pub fn focus_manager_mut(&mut self) -> &mut FocusTrapManager {
        &mut self.focus
    }

    #[inline]
    #[must_use]
    pub const fn terminal(&self) -> &TerminalA11yAdapter {
        &self.terminal
    }

    #[inline]
    pub fn terminal_mut(&mut self) -> &mut TerminalA11yAdapter {
        &mut self.terminal
    }

    #[inline]
    #[must_use]
    pub fn bridge(&self) -> &dyn PlatformA11yBridge {
        self.bridge.as_ref()
    }

    /// Diffs and commits `next` into the controller's [`A11yTree`], pushing incremental updates
    /// and focus notifications to the platform bridge when active.
    pub fn commit_tree(&mut self, next: A11yTree) -> Result<A11yTreeUpdate, A11yTreeError> {
        let update = self.tree.diff_to(&next)?;
        if !update.is_empty() {
            self.tree = next;
            if self.bridge.is_active() {
                self.bridge.push_tree_update(&update);
                if update.focus_changed
                    && let Some(focus_id) = update.focus
                    && let Some(node) = self.tree.node(focus_id)
                {
                    self.bridge.notify_focus_changed(node);
                }
            }
        }
        Ok(update)
    }

    /// Synchronizes a terminal snapshot into [`TerminalA11yAdapter`], updates `terminal_node_id`
    /// under `parent_id` in the tree, notifies selection changes, and flushes live announcements.
    #[allow(
        clippy::too_many_arguments,
        reason = "terminal sync binds tree parent/node IDs, snapshot, mode state, bounds, focus, and timestamp in one atomic update"
    )]
    pub fn sync_terminal(
        &mut self,
        parent_id: A11yNodeId,
        terminal_node_id: A11yNodeId,
        snapshot: &TerminalSnapshot,
        mode_state: &TerminalA11yModeState,
        bounds: A11yBounds,
        focused: bool,
        now_ms: u64,
    ) -> Result<(), A11yTreeError> {
        let summary = self
            .terminal
            .sync_snapshot(snapshot, mode_state, now_ms)
            .clone();
        let node = self.terminal.build_terminal_node(
            terminal_node_id,
            mode_state.session_label.as_deref(),
            bounds,
            focused,
        );
        self.tree.upsert_node(parent_id, node)?;
        if focused {
            let _ = self.tree.set_focus(Some(terminal_node_id));
        }

        if self.bridge.is_active() {
            if summary.selection_range_utf16 != self.last_selection_utf16 {
                self.last_selection_utf16
                    .clone_from(&summary.selection_range_utf16);
                if let Some(range) = summary.selection_range_utf16 {
                    self.bridge.notify_text_selection_changed(
                        terminal_node_id,
                        range.start,
                        range.end,
                    );
                }
            }
            let _ = self.flush_announcements();
        }
        Ok(())
    }

    /// Drains pending announcements from [`TerminalA11yAdapter`] and delivers them to the platform bridge.
    pub fn flush_announcements(&mut self) -> usize {
        let announcements = self.terminal.drain_announcements();
        let count = announcements.len();
        for ann in &announcements {
            self.bridge.announce(ann);
        }
        count
    }

    /// Routes a keyboard traversal event (`Tab`, `Shift+Tab`, roving arrows, `Escape`) through
    /// [`FocusTrapManager`], mirrors focus into [`A11yTree`], and notifies the platform bridge.
    pub fn handle_focus_key(&mut self, event: FocusKeyEvent) -> FocusMoveOutcome {
        let outcome = self.focus.handle_key(event);
        let new_focus = match outcome {
            FocusMoveOutcome::Moved(id) => Some(id),
            FocusMoveOutcome::ScopePopped { restored, .. } => restored,
            FocusMoveOutcome::Unchanged => return outcome,
        };
        if let Some(id) = new_focus
            && self.tree.set_focus(Some(id)).unwrap_or(false)
            && self.bridge.is_active()
            && let Some(node) = self.tree.node(id)
        {
            self.bridge.notify_focus_changed(node);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;
    use std::sync::Arc;

    struct SharedTestBridge(Arc<TestA11yBridge>);

    impl PlatformA11yBridge for SharedTestBridge {
        fn backend(&self) -> PlatformA11yBackend {
            self.0.backend()
        }
        fn is_active(&self) -> bool {
            self.0.is_active()
        }
        fn attach_window(&self, handle: NativeWindowHandle) {
            self.0.attach_window(handle);
        }
        fn push_tree_update(&self, update: &A11yTreeUpdate) {
            self.0.push_tree_update(update);
        }
        fn notify_focus_changed(&self, node: &A11yNode) {
            self.0.notify_focus_changed(node);
        }
        fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
            self.0.notify_value_changed(node_id, value);
        }
        fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
            self.0.notify_name_changed(node_id, name);
        }
        fn notify_text_selection_changed(
            &self,
            node_id: A11yNodeId,
            start_utf16: usize,
            end_utf16: usize,
        ) {
            self.0
                .notify_text_selection_changed(node_id, start_utf16, end_utf16);
        }
        fn announce(&self, announcement: &A11yAnnouncement) {
            self.0.announce(announcement);
        }
    }

    #[test]
    fn controller_integrates_tree_focus_terminal_and_bridge() {
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );

        let btn_id = A11yNodeId(2);
        let term_id = A11yNodeId(3);
        ctrl.tree_mut()
            .upsert_node(
                A11yNodeId::ROOT,
                A11yNode::new(btn_id, A11yRole::Button, "New Tab"),
            )
            .unwrap();
        let snap = TerminalSnapshot::blank(TerminalSize::new(40, 10));
        ctrl.sync_terminal(
            A11yNodeId::ROOT,
            term_id,
            &snap,
            &TerminalA11yModeState {
                session_label: Some("local — zsh".to_string()),
                ..Default::default()
            },
            A11yBounds::new(0.0, 38.0, 800.0, 500.0),
            true,
            100,
        )
        .unwrap();

        ctrl.focus_manager_mut().set_scope_entries(
            FocusScopeId::ROOT,
            vec![
                FocusEntry::new(btn_id, 0, A11yRole::Button),
                FocusEntry::new(term_id, 1, A11yRole::Terminal),
            ],
        );
        ctrl.focus_manager_mut().set_focus(term_id);

        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(btn_id)
        );
        assert_eq!(ctrl.tree().focus(), Some(btn_id));

        assert!(
            ctrl.terminal_mut()
                .announce_command_finished(Some("ls"), Some(0), 200)
        );
        assert_eq!(ctrl.flush_announcements(), 1);
        assert!(probe.events().iter().any(|e| matches!(
            e,
            PlatformA11yEvent::FocusChanged { node_id, .. } if *node_id == btn_id
        )));
        assert_eq!(probe.announcements().len(), 1);
    }
}
