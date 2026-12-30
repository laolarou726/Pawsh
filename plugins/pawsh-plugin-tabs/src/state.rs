//! Core pure-Rust state machine for `pawsh.tabs`:
//! - Pinned tabs & Chrome-like tab groups with ordering invariants
//! - Drag-and-drop reorder solver (single tab + whole group, honoring pin zone & groups)
//! - Unfocused tab/session update hints with collapsed group rollup
//! - Per-session watermark overrides
//! - Right-click context menu & Rename/Color/Watermark modal editor state

use crate::config::{TAB_COLOR_PRESETS, TabsConfig, UpdateHintStyle};
use pawsh_core::{SessionId, SessionWatermark, TabId, WindowId, parse_hex_color};
use pawsh_plugin_api::{
    AdoptedTabOrgMetadata, TabGroupSnapshot, TabOrgSnapshot, TerminalProgressState,
    TerminalProgressUpdate,
};
pub use pawsh_plugin_api::{TabDragPayload, TabDropIndicator as DragDropIndicator};
use pawsh_ui::components::TextEditState;
use pawsh_ui::{ActiveSessionSummary, TabSummary};
use std::collections::{HashMap, HashSet};

/// Strips a transient formatted running command prefix (`"{cmd} · "`) or suffix (`" · {cmd}"`)
/// from a tab title so opening the Rename modal mid-command pre-fills only the clean tab label.
pub fn strip_running_command_from_title(title: &str, running_command: Option<&str>) -> String {
    let Some(cmd) = running_command.map(str::trim).filter(|s| !s.is_empty()) else {
        return title.to_string();
    };
    let suffix = format!(" · {cmd}");
    if let Some(stripped) = title.strip_suffix(&suffix)
        && !stripped.trim().is_empty()
    {
        return stripped.trim().to_string();
    }
    let prefix = format!("{cmd} · ");
    if let Some(stripped) = title.strip_prefix(&prefix)
        && !stripped.trim().is_empty()
    {
        return stripped.trim().to_string();
    }
    title.to_string()
}

/// A Chrome-like colored, collapsible tab group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabGroup {
    pub id: u64,
    pub name: String,
    pub color: String,
    pub collapsed: bool,
}

/// Active right-click Z4 context menu state anchored to viewport coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextMenuState {
    Tab {
        tab_id: TabId,
        session_id: Option<SessionId>,
        anchor_x: f32,
        anchor_y: f32,
    },
    Group {
        group_id: u64,
        anchor_x: f32,
        anchor_y: f32,
    },
}

/// Target of the Rename / Custom Hex Color modal dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    Tab(TabId),
    Group(u64),
    TabCustomColor(TabId),
    GroupCustomColor(u64),
}

/// Active Rename / Custom Color modal editor state.
#[derive(Clone, Debug)]
pub struct RenameDialogState {
    pub target: RenameTarget,
    pub input: TextEditState,
    pub has_custom_title: bool,
}

/// Focused text input field inside the Session Watermark modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatermarkField {
    Text,
    ColorHex,
}

/// Active per-session Watermark configuration modal state.
#[derive(Clone, Debug)]
pub struct WatermarkDialogState {
    pub tab_id: TabId,
    pub session_id: Option<SessionId>,
    pub enabled: bool,
    pub text_input: TextEditState,
    pub color_hex_input: TextEditState,
    pub selected_color: Option<String>,
    pub opacity: f32,
    pub font_scale: f32,
    pub focused_field: WatermarkField,
}

impl WatermarkDialogState {
    pub fn to_watermark(&self) -> SessionWatermark {
        let hex_trimmed = self.color_hex_input.text().trim();
        let color = if hex_trimmed.is_empty() {
            None
        } else {
            parse_hex_color(hex_trimmed).ok().or_else(|| {
                self.selected_color
                    .as_deref()
                    .and_then(|hex| parse_hex_color(hex).ok())
            })
        };
        SessionWatermark {
            enabled: self.enabled,
            text: self.text_input.text().trim().to_string(),
            color,
            opacity: self.opacity,
            font_scale: self.font_scale,
        }
        .clamped()
    }

    pub fn active_input_mut(&mut self) -> &mut TextEditState {
        match self.focused_field {
            WatermarkField::Text => &mut self.text_input,
            WatermarkField::ColorHex => &mut self.color_hex_input,
        }
    }

    pub fn active_input(&self) -> &TextEditState {
        match self.focused_field {
            WatermarkField::Text => &self.text_input,
            WatermarkField::ColorHex => &self.color_hex_input,
        }
    }
}

/// Target descriptor for dropping a dragged tab group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupDropTarget {
    Tab(TabId),
    Group(u64),
}

/// Private UI messages dispatched through `HostAction::plugin_message(PLUGIN_ID, msg)`.
#[derive(Clone, Debug)]
pub enum TabsMessage {
    // Sidebar
    ToggleSidebar,
    SetAllGroupsCollapsed(bool),
    CreateGroupForActiveTab,

    // Context menu opening & dismissal
    OpenTabContextMenu {
        tab_id: TabId,
        session_id: Option<SessionId>,
        anchor_x: f32,
        anchor_y: f32,
    },
    OpenGroupContextMenu {
        group_id: u64,
        anchor_x: f32,
        anchor_y: f32,
    },
    DismissContextMenu,

    // Tab operations
    TogglePinTab(TabId),
    SetTabColor {
        tab_id: TabId,
        color: Option<String>,
    },
    ResetTabTitle(TabId),
    DuplicateTab(TabId),
    DetachTabToNewWindow(TabId),
    MoveTabToWindow {
        tab_id: TabId,
        target_window_id: WindowId,
    },
    ReopenClosedTab,
    CloseOtherTabs(TabId),
    CloseTabsToRight(TabId),

    // Group operations
    CreateGroupWithTab(TabId),
    AssignTabToGroup {
        tab_id: TabId,
        group_id: u64,
    },
    RemoveTabFromGroup(TabId),
    ToggleGroupCollapsed(u64),
    SetGroupColor {
        group_id: u64,
        color: String,
    },
    UngroupAll(u64),
    CloseGroup(u64),

    // Rename & Custom Hex modal
    OpenRenameTab {
        tab_id: TabId,
        current_title: String,
        has_custom_title: bool,
    },
    OpenRenameGroup(u64),
    OpenCustomTabColor {
        tab_id: TabId,
        current_color: Option<String>,
    },
    OpenCustomGroupColor(u64),
    SetRenameSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    CommitRenameModal,
    ResetRenameTabTitle,
    CancelRenameModal,

    // Per-session watermark quick toggle & configurator modal
    QuickToggleWatermark {
        tab_id: TabId,
        session_id: Option<SessionId>,
        fallback_title: String,
    },
    OpenWatermarkModal {
        tab_id: TabId,
        session_id: Option<SessionId>,
        fallback_title: String,
    },
    SetWatermarkModalEnabled(bool),
    SetWatermarkModalColor(Option<String>),
    SetWatermarkModalOpacity(f32),
    SetWatermarkModalScale(f32),
    FocusWatermarkField(WatermarkField),
    SetWatermarkSelection {
        field: WatermarkField,
        anchor: Option<usize>,
        cursor: usize,
    },
    CommitWatermarkModal,
    ClearWatermarkOverride,
    CancelWatermarkModal,

    // Drag and drop (within-window reorder, cross-window merge, and tear-off)
    SetDragIndicator(Option<DragDropIndicator>),
    StartTabDrag {
        source_window_id: WindowId,
        tab_id: TabId,
    },
    DropOnTab {
        payload: TabDragPayload,
        target_window_id: WindowId,
        target_tab_id: TabId,
        place_after: bool,
    },
    DropOnGroup {
        payload: TabDragPayload,
        target_window_id: WindowId,
        target_group_id: u64,
        place_after: bool,
    },
    DropOnStrip {
        payload: TabDragPayload,
        target_window_id: WindowId,
    },

    // Settings tab
    SetUpdateHintStyle(UpdateHintStyle),
    SetAnimateTabs(bool),
    SetCompactPinnedTabs(bool),
    SetShowSidebarButton(bool),
    SetSidebarOpenByDefault(bool),
    SetDefaultWatermarkOpacity(f32),
    SetDefaultWatermarkScale(f32),
    SetDefaultWatermarkColor(Option<String>),
    ResetDefaults,
}

/// Complete live state for `pawsh.tabs` shared between `TabsPlugin`, `TabsUiPlugin`, and
/// `TabsOrganizationService`.
pub struct TabsState {
    pub config: TabsConfig,
    pub sidebar_open: bool,
    /// Last known canonical order of workspace tabs (updated each render frame).
    pub known_tab_order: Vec<TabId>,
    /// Pinned tabs in display order.
    pub pinned_tabs: Vec<TabId>,
    /// Active Chrome-like tab groups.
    pub groups: Vec<TabGroup>,
    /// Membership map (`TabId -> GroupId`) for grouped tabs.
    pub tab_group: HashMap<TabId, u64>,
    pub next_group_id: u64,
    /// Per-session visual watermark overrides.
    pub session_watermarks: HashMap<SessionId, SessionWatermark>,
    /// Per-tab fallback visual watermark overrides (applied when session reconnects or splits).
    pub tab_watermarks: HashMap<TabId, SessionWatermark>,
    /// Unseen background output flags.
    pub unread_sessions: HashSet<SessionId>,
    pub unread_tabs: HashSet<TabId>,
    /// Session-to-tab reverse index kept fresh from events & workspace view.
    pub session_to_tab: HashMap<SessionId, TabId>,
    pub active_tab: Option<TabId>,
    /// Interactive UI overlays/dialogs.
    pub context_menu: Option<ContextMenuState>,
    pub rename_dialog: Option<RenameDialogState>,
    pub watermark_dialog: Option<WatermarkDialogState>,
    pub drag_indicator: Option<DragDropIndicator>,
    /// Active tab currently being dragged from this window (for drag-out tear-off).
    pub active_drag_tab: Option<(WindowId, TabId)>,
    /// Live OSC 9;4 progress indicators per tab and per session.
    pub tab_progress: HashMap<TabId, TerminalProgressUpdate>,
    pub session_progress: HashMap<SessionId, TerminalProgressUpdate>,
}

impl Default for TabsState {
    fn default() -> Self {
        Self {
            config: TabsConfig::default(),
            sidebar_open: false,
            known_tab_order: Vec::new(),
            pinned_tabs: Vec::new(),
            groups: Vec::new(),
            tab_group: HashMap::new(),
            next_group_id: 1,
            session_watermarks: HashMap::new(),
            tab_watermarks: HashMap::new(),
            unread_sessions: HashSet::new(),
            unread_tabs: HashSet::new(),
            session_to_tab: HashMap::new(),
            active_tab: None,
            context_menu: None,
            rename_dialog: None,
            watermark_dialog: None,
            drag_indicator: None,
            active_drag_tab: None,
            tab_progress: HashMap::new(),
            session_progress: HashMap::new(),
        }
    }
}

impl TabsState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = TabsConfig::from_toml(raw_config);
        self.sidebar_open = self.config.sidebar_open_by_default;
    }

    pub fn deactivate(&mut self) {
        self.sidebar_open = false;
        self.context_menu = None;
        self.rename_dialog = None;
        self.watermark_dialog = None;
        self.drag_indicator = None;
        self.active_drag_tab = None;
        self.unread_sessions.clear();
        self.unread_tabs.clear();
        self.tab_progress.clear();
        self.session_progress.clear();
    }

    /// Updates the live OSC 9;4 progress bar state for a session & its owning tab.
    pub fn set_progress(
        &mut self,
        tab_id: Option<TabId>,
        session_id: SessionId,
        progress: TerminalProgressUpdate,
    ) -> bool {
        let clamped = progress.clamped();
        let resolved_tab = tab_id.or_else(|| self.session_to_tab.get(&session_id).copied());
        let mut changed = false;
        if clamped.state == TerminalProgressState::Hidden {
            changed |= self.session_progress.remove(&session_id).is_some();
            if let Some(tid) = resolved_tab {
                // Recompute tab progress from any remaining active sessions in the same tab.
                let next_tab_prog = self
                    .session_to_tab
                    .iter()
                    .filter(|(_, t)| **t == tid)
                    .filter_map(|(sid, _)| self.session_progress.get(sid).copied())
                    .find(|p| p.state != TerminalProgressState::Hidden);
                match next_tab_prog {
                    Some(p) => {
                        changed |= self.tab_progress.insert(tid, p) != Some(p);
                    }
                    None => {
                        changed |= self.tab_progress.remove(&tid).is_some();
                    }
                }
            }
        } else {
            changed |= self.session_progress.insert(session_id, clamped) != Some(clamped);
            if let Some(tid) = resolved_tab {
                changed |= self.tab_progress.insert(tid, clamped) != Some(clamped);
            }
        }
        changed
    }

    /// Returns the active OSC 9;4 progress indicator for `tab_id`, if any.
    #[inline]
    pub fn progress_for_tab(&self, tab_id: TabId) -> Option<TerminalProgressUpdate> {
        self.tab_progress
            .get(&tab_id)
            .copied()
            .filter(|p| p.state != TerminalProgressState::Hidden)
    }

    /// Synchronizes canonical tab order and `session_id -> tab_id` mappings from the current frame.
    pub fn sync_from_workspace(
        &mut self,
        tabs: &[TabSummary],
        active_tab: TabId,
        all_sessions: &[ActiveSessionSummary],
    ) {
        self.active_tab = Some(active_tab);
        self.known_tab_order.clear();
        self.known_tab_order.extend(tabs.iter().map(|t| t.id));

        let live_tabs: HashSet<TabId> = self.known_tab_order.iter().copied().collect();
        self.pinned_tabs.retain(|id| live_tabs.contains(id));
        self.tab_group.retain(|id, _| live_tabs.contains(id));
        self.unread_tabs.retain(|id| live_tabs.contains(id));
        self.tab_progress.retain(|id, _| live_tabs.contains(id));
        self.prune_empty_groups();

        for tab in tabs {
            if let Some(sid) = tab.focused_session_id {
                self.session_to_tab.insert(sid, tab.id);
            }
        }
        for sess in all_sessions {
            self.session_to_tab.insert(sess.session_id, sess.tab_id);
            if self.unread_sessions.contains(&sess.session_id) && sess.tab_id != active_tab {
                self.unread_tabs.insert(sess.tab_id);
            }
        }

        // Active tab is always read
        self.unread_tabs.remove(&active_tab);
        let active_sids: Vec<SessionId> = self
            .session_to_tab
            .iter()
            .filter_map(|(&sid, &tid)| (tid == active_tab).then_some(sid))
            .collect();
        for sid in active_sids {
            self.unread_sessions.remove(&sid);
        }
    }

    #[inline]
    pub fn is_pinned(&self, tab_id: TabId) -> bool {
        self.pinned_tabs.contains(&tab_id)
    }

    #[inline]
    pub fn group_for_tab(&self, tab_id: TabId) -> Option<&TabGroup> {
        let gid = self.tab_group.get(&tab_id)?;
        self.groups.iter().find(|g| g.id == *gid)
    }

    #[inline]
    pub fn group_by_id(&self, group_id: u64) -> Option<&TabGroup> {
        self.groups.iter().find(|g| g.id == group_id)
    }

    #[inline]
    pub fn group_by_id_mut(&mut self, group_id: u64) -> Option<&mut TabGroup> {
        self.groups.iter_mut().find(|g| g.id == group_id)
    }

    /// Returns ordered member `TabId`s for `group_id` based on `order`.
    pub fn group_member_tabs(&self, group_id: u64, order: &[TabId]) -> Vec<TabId> {
        order
            .iter()
            .copied()
            .filter(|id| self.tab_group.get(id) == Some(&group_id) && !self.is_pinned(*id))
            .collect()
    }

    /// Returns `true` if `tab_id` has unseen background activity (respects `UpdateHintStyle`).
    #[inline]
    pub fn has_unread_tab(&self, tab_id: TabId) -> bool {
        self.config.update_hint_style.is_enabled() && self.unread_tabs.contains(&tab_id)
    }

    /// Returns `true` if any member tab in `group_id` has unseen background activity.
    pub fn group_has_unread(&self, group_id: u64) -> bool {
        if !self.config.update_hint_style.is_enabled() {
            return false;
        }
        self.tab_group
            .iter()
            .any(|(tid, &gid)| gid == group_id && self.unread_tabs.contains(tid))
    }

    /// Counts unread member tabs in `group_id`.
    pub fn group_unread_count(&self, group_id: u64) -> usize {
        if !self.config.update_hint_style.is_enabled() {
            return 0;
        }
        self.tab_group
            .iter()
            .filter(|&(tid, &gid)| gid == group_id && self.unread_tabs.contains(tid))
            .count()
    }

    /// Records background output activity for `session_id` unless its owning tab is focused.
    /// Returns `true` when unread visual state changed.
    pub fn mark_session_activity(&mut self, session_id: SessionId) -> bool {
        if !self.config.update_hint_style.is_enabled() {
            return false;
        }
        let owner_tab = self.session_to_tab.get(&session_id).copied();
        if owner_tab.is_some() && owner_tab == self.active_tab {
            return false;
        }
        let mut changed = self.unread_sessions.insert(session_id);
        if let Some(tid) = owner_tab {
            changed |= self.unread_tabs.insert(tid);
        }
        changed
    }

    /// Clears unread hints for `tab_id` and all sessions belonging to it.
    pub fn clear_tab_unread(&mut self, tab_id: TabId) -> bool {
        let mut changed = self.unread_tabs.remove(&tab_id);
        let to_clear: Vec<SessionId> = self
            .session_to_tab
            .iter()
            .filter_map(|(&sid, &tid)| (tid == tab_id).then_some(sid))
            .collect();
        for sid in to_clear {
            changed |= self.unread_sessions.remove(&sid);
        }
        changed
    }

    /// Records a newly opened tab and its initial session.
    pub fn on_tab_opened(&mut self, tab_id: TabId, session_id: SessionId) {
        self.session_to_tab.insert(session_id, tab_id);
        if !self.known_tab_order.contains(&tab_id) {
            self.known_tab_order.push(tab_id);
        }
    }

    /// Cleans up all state tied to a closed tab.
    pub fn on_tab_closed(&mut self, tab_id: TabId) {
        self.known_tab_order.retain(|&id| id != tab_id);
        self.pinned_tabs.retain(|&id| id != tab_id);
        self.tab_group.remove(&tab_id);
        self.unread_tabs.remove(&tab_id);
        self.tab_watermarks.remove(&tab_id);
        self.tab_progress.remove(&tab_id);
        let closed_sids: Vec<SessionId> = self
            .session_to_tab
            .iter()
            .filter_map(|(&sid, &tid)| (tid == tab_id).then_some(sid))
            .collect();
        for sid in closed_sids {
            self.session_to_tab.remove(&sid);
            self.unread_sessions.remove(&sid);
            self.session_watermarks.remove(&sid);
            self.session_progress.remove(&sid);
        }
        if matches!(
            self.context_menu,
            Some(ContextMenuState::Tab { tab_id: tid, .. }) if tid == tab_id
        ) {
            self.context_menu = None;
        }
        if matches!(
            self.rename_dialog.as_ref().map(|d| d.target),
            Some(RenameTarget::Tab(tid) | RenameTarget::TabCustomColor(tid)) if tid == tab_id
        ) {
            self.rename_dialog = None;
        }
        if self
            .watermark_dialog
            .as_ref()
            .is_some_and(|d| d.tab_id == tab_id)
        {
            self.watermark_dialog = None;
        }
        self.prune_empty_groups();
    }

    /// Migrates live per-session metadata (tab ownership, unread hints, watermarks, OSC 9;4
    /// progress) from `from_tab` to `to_tab` when sessions move across tabs during split-docking
    /// or break-pane operations so subsequent `on_tab_closed(from_tab)` cleanup never wipes
    /// metadata belonging to still-live sessions.
    pub fn migrate_sessions_to_tab(
        &mut self,
        from_tab: TabId,
        to_tab: TabId,
        session_ids: &[SessionId],
    ) {
        if from_tab == to_tab || session_ids.is_empty() {
            return;
        }
        let fallback_watermark = self.tab_watermarks.get(&from_tab).cloned();
        let mut moved_unread = false;
        for &sid in session_ids {
            self.session_to_tab.insert(sid, to_tab);
            if let Some(ref wm) = fallback_watermark {
                self.session_watermarks
                    .entry(sid)
                    .or_insert_with(|| wm.clone());
            }
            if self.unread_sessions.contains(&sid) {
                if self.active_tab == Some(to_tab) {
                    self.unread_sessions.remove(&sid);
                } else {
                    moved_unread = true;
                }
            }
        }
        if moved_unread {
            self.unread_tabs.insert(to_tab);
        }
        let from_still_unread = self
            .session_to_tab
            .iter()
            .any(|(sid, &tid)| tid == from_tab && self.unread_sessions.contains(sid));
        if !from_still_unread {
            self.unread_tabs.remove(&from_tab);
        }
        for tid in [from_tab, to_tab] {
            let next_prog = self
                .session_to_tab
                .iter()
                .filter(|(_, t)| **t == tid)
                .filter_map(|(sid, _)| self.session_progress.get(sid).copied())
                .find(|p| p.state != TerminalProgressState::Hidden);
            match next_prog {
                Some(p) => {
                    self.tab_progress.insert(tid, p);
                }
                None => {
                    self.tab_progress.remove(&tid);
                }
            }
        }
    }

    /// Registers sessions adopted into `target_tab` via cross-window split-drop, preserving an
    /// optional carried watermark per adopted session without mutating `target_tab`'s own
    /// tab-level watermark, pin, or group state.
    pub fn adopt_split_sessions(
        &mut self,
        target_tab: TabId,
        session_ids: &[SessionId],
        watermark: Option<SessionWatermark>,
    ) {
        if session_ids.is_empty() {
            return;
        }
        let clamped = watermark.map(|w| w.clamped());
        for &sid in session_ids {
            self.session_to_tab.insert(sid, target_tab);
            if let Some(ref wm) = clamped {
                self.session_watermarks
                    .entry(sid)
                    .or_insert_with(|| wm.clone());
            }
        }
    }

    /// Cleans up state tied to a closed session. Returns `true` if visible tab progress changed.
    pub fn on_session_closed(&mut self, session_id: SessionId) -> bool {
        let owner_tab = self.session_to_tab.remove(&session_id);
        self.unread_sessions.remove(&session_id);
        self.session_watermarks.remove(&session_id);
        let removed_progress = self.session_progress.remove(&session_id).is_some();
        let mut changed = false;
        if let Some(tid) = owner_tab
            && removed_progress
        {
            let next_tab_prog = self
                .session_to_tab
                .iter()
                .filter(|(_, t)| **t == tid)
                .filter_map(|(sid, _)| self.session_progress.get(sid).copied())
                .find(|p| p.state != TerminalProgressState::Hidden);
            match next_tab_prog {
                Some(p) => {
                    changed |= self.tab_progress.insert(tid, p) != Some(p);
                }
                None => {
                    changed |= self.tab_progress.remove(&tid).is_some();
                }
            }
        }
        changed
    }

    /// Resolves a per-session watermark override (session override takes precedence over tab fallback).
    pub fn resolve_watermark(
        &self,
        tab_id: TabId,
        session_id: SessionId,
    ) -> Option<SessionWatermark> {
        self.session_watermarks
            .get(&session_id)
            .or_else(|| self.tab_watermarks.get(&tab_id))
            .map(SessionWatermark::clamped)
    }

    /// Stores a session watermark override (and tab-level fallback).
    pub fn set_watermark(
        &mut self,
        tab_id: TabId,
        session_id: Option<SessionId>,
        watermark: &SessionWatermark,
    ) {
        let clamped = watermark.clamped();
        if let Some(sid) = session_id {
            self.session_watermarks.insert(sid, clamped.clone());
        }
        self.tab_watermarks.insert(tab_id, clamped);
    }

    /// Removes any session/tab watermark override so environment-isolation fallback resumes.
    pub fn clear_watermark(&mut self, tab_id: TabId, session_id: Option<SessionId>) {
        if let Some(sid) = session_id {
            self.session_watermarks.remove(&sid);
        }
        self.tab_watermarks.remove(&tab_id);
    }

    /// Builds a quick toggle watermark (enables with sensible defaults or disables existing).
    pub fn quick_toggle_watermark(
        &mut self,
        tab_id: TabId,
        session_id: Option<SessionId>,
        fallback_title: &str,
    ) {
        let existing = session_id
            .and_then(|sid| self.session_watermarks.get(&sid))
            .or_else(|| self.tab_watermarks.get(&tab_id))
            .cloned();

        let next = if let Some(mut wm) = existing {
            wm.enabled = !wm.enabled;
            if wm.enabled && wm.text.trim().is_empty() {
                wm.text = fallback_title.trim().to_string();
            }
            wm
        } else {
            let default_color = self
                .config
                .default_watermark_color
                .as_deref()
                .and_then(|hex| parse_hex_color(hex).ok());
            SessionWatermark {
                enabled: true,
                text: fallback_title.trim().to_string(),
                color: default_color,
                opacity: self.config.default_watermark_opacity,
                font_scale: self.config.default_watermark_scale,
            }
        };
        self.set_watermark(tab_id, session_id, &next);
    }

    /// Enforces the canonical ordering invariants on `current_order`:
    /// 1. All pinned tabs appear first (`0..pinned_count`) in their relative order.
    /// 2. Unpinned tabs follow; every group's member tabs stay contiguous starting at the position
    ///    of the group's first encountered member.
    pub fn normalize_tab_order(&self, current_order: &[TabId]) -> Vec<TabId> {
        let mut out = Vec::with_capacity(current_order.len());
        let mut emitted: HashSet<TabId> = HashSet::with_capacity(current_order.len());

        // 1. Pinned zone
        for &id in current_order {
            if self.is_pinned(id) && emitted.insert(id) {
                out.push(id);
            }
        }

        // 2. Unpinned zone with contiguous groups
        for &id in current_order {
            if emitted.contains(&id) {
                continue;
            }
            if let Some(&gid) = self.tab_group.get(&id) {
                for &candidate in current_order {
                    if !emitted.contains(&candidate) && self.tab_group.get(&candidate) == Some(&gid)
                    {
                        emitted.insert(candidate);
                        out.push(candidate);
                    }
                }
            } else {
                emitted.insert(id);
                out.push(id);
            }
        }

        out
    }

    /// Pins `tab_id` (detaching it from any group) and returns the normalized tab order.
    pub fn pin_tab(&mut self, tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        self.tab_group.remove(&tab_id);
        self.prune_empty_groups();
        if !self.pinned_tabs.contains(&tab_id) {
            self.pinned_tabs.push(tab_id);
        }
        // Place newly pinned tab at the end of the pinned zone
        let mut order: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|&id| id != tab_id)
            .collect();
        let insert_idx = order.iter().filter(|id| self.is_pinned(**id)).count();
        order.insert(insert_idx, tab_id);
        self.normalize_tab_order(&order)
    }

    /// Unpins `tab_id` and places it cleanly right after the remaining pinned zone.
    pub fn unpin_tab(&mut self, tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        self.pinned_tabs.retain(|&id| id != tab_id);
        let mut order: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|&id| id != tab_id)
            .collect();
        let insert_idx = order.iter().filter(|id| self.is_pinned(**id)).count();
        order.insert(insert_idx, tab_id);
        self.normalize_tab_order(&order)
    }

    /// Toggles pin state for `tab_id` and returns the normalized order.
    pub fn toggle_pin_tab(&mut self, tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        if self.is_pinned(tab_id) {
            self.unpin_tab(tab_id, current_order)
        } else {
            self.pin_tab(tab_id, current_order)
        }
    }

    /// Creates a new colored tab group containing `tab_id` (unpinning if needed) and returns
    /// `(new_group_id, normalized_order)`.
    pub fn create_group_with_tab(
        &mut self,
        tab_id: TabId,
        name: Option<String>,
        color: Option<String>,
        current_order: &[TabId],
    ) -> (u64, Vec<TabId>) {
        let was_pinned = self.is_pinned(tab_id);
        self.pinned_tabs.retain(|&id| id != tab_id);
        let group_id = self.next_group_id;
        self.next_group_id = self.next_group_id.saturating_add(1);
        let preset_len = u64::try_from(TAB_COLOR_PRESETS.len()).unwrap_or(1);
        let preset_idx = usize::try_from(group_id.saturating_sub(1) % preset_len).unwrap_or(0);
        let group_color = color.unwrap_or_else(|| TAB_COLOR_PRESETS[preset_idx].hex.to_string());
        let group_name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Group {group_id}"));
        self.groups.push(TabGroup {
            id: group_id,
            name: group_name,
            color: group_color,
            collapsed: false,
        });
        self.tab_group.insert(tab_id, group_id);
        self.prune_empty_groups();

        let order = if was_pinned {
            let mut next: Vec<TabId> = current_order
                .iter()
                .copied()
                .filter(|&id| id != tab_id)
                .collect();
            let pin_end = next.iter().filter(|id| self.is_pinned(**id)).count();
            next.insert(pin_end, tab_id);
            next
        } else {
            current_order.to_vec()
        };
        (group_id, self.normalize_tab_order(&order))
    }

    /// Assigns `tab_id` to an existing `group_id` (unpinning if needed) and keeps group contiguous.
    pub fn assign_tab_to_group(
        &mut self,
        tab_id: TabId,
        group_id: u64,
        current_order: &[TabId],
    ) -> Vec<TabId> {
        if !self.groups.iter().any(|g| g.id == group_id) {
            return current_order.to_vec();
        }
        self.pinned_tabs.retain(|&id| id != tab_id);
        self.tab_group.insert(tab_id, group_id);
        if let Some(group) = self.group_by_id_mut(group_id) {
            group.collapsed = false;
        }
        self.prune_empty_groups();

        // Append tab to the tail of the target group so dragging/adding feels natural
        let mut order: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|&id| id != tab_id)
            .collect();
        if let Some(last_member_idx) = order
            .iter()
            .rposition(|id| self.tab_group.get(id) == Some(&group_id))
        {
            order.insert(last_member_idx + 1, tab_id);
        } else {
            let pin_end = order.iter().filter(|id| self.is_pinned(**id)).count();
            order.insert(pin_end, tab_id);
        }
        self.normalize_tab_order(&order)
    }

    /// Removes `tab_id` from its group and places it immediately after its former group so the
    /// remaining group stays unbroken.
    pub fn ungroup_tab(&mut self, tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        let Some(old_group_id) = self.tab_group.remove(&tab_id) else {
            return current_order.to_vec();
        };
        let mut order: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|&id| id != tab_id)
            .collect();
        if let Some(last_member_idx) = order
            .iter()
            .rposition(|id| self.tab_group.get(id) == Some(&old_group_id))
        {
            order.insert(last_member_idx + 1, tab_id);
        } else {
            let orig_idx = current_order
                .iter()
                .position(|&id| id == tab_id)
                .unwrap_or(order.len())
                .min(order.len());
            order.insert(orig_idx, tab_id);
        }
        self.prune_empty_groups();
        self.normalize_tab_order(&order)
    }

    /// Dissolves `group_id` while keeping all of its tabs open in place.
    pub fn ungroup_all(&mut self, group_id: u64) {
        self.tab_group.retain(|_, &mut gid| gid != group_id);
        self.groups.retain(|g| g.id != group_id);
        if matches!(
            self.context_menu,
            Some(ContextMenuState::Group { group_id: gid, .. }) if gid == group_id
        ) {
            self.context_menu = None;
        }
    }

    /// Toggles collapse state for `group_id`. Returns `true` if the group existed.
    pub fn toggle_group_collapsed(&mut self, group_id: u64) -> bool {
        if let Some(g) = self.group_by_id_mut(group_id) {
            g.collapsed = !g.collapsed;
            true
        } else {
            false
        }
    }

    /// Sets collapse state for all groups.
    pub fn set_all_groups_collapsed(&mut self, collapsed: bool) {
        for g in &mut self.groups {
            g.collapsed = collapsed;
        }
    }

    /// Computes non-pinned tabs to close for "Close Other Tabs".
    pub fn close_other_tabs(&self, keep_tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        current_order
            .iter()
            .copied()
            .filter(|&id| id != keep_tab_id && !self.is_pinned(id))
            .collect()
    }

    /// Computes non-pinned tabs strictly to the right of `anchor_tab_id`.
    pub fn close_tabs_to_right(&self, anchor_tab_id: TabId, current_order: &[TabId]) -> Vec<TabId> {
        let Some(pos) = current_order.iter().position(|&id| id == anchor_tab_id) else {
            return Vec::new();
        };
        current_order
            .iter()
            .skip(pos + 1)
            .copied()
            .filter(|&id| !self.is_pinned(id))
            .collect()
    }

    /// Computes all tabs belonging to `group_id`.
    pub fn close_group_tabs(&self, group_id: u64, current_order: &[TabId]) -> Vec<TabId> {
        self.group_member_tabs(group_id, current_order)
    }

    /// Reorders tabs when dropping `dragged` before/after `target`, strictly respecting the pinned
    /// zone boundary and group contiguity rules.
    pub fn drop_tab_relative(
        &mut self,
        dragged: TabId,
        target: TabId,
        place_after: bool,
        current_order: &[TabId],
    ) -> Vec<TabId> {
        if dragged == target
            || !current_order.contains(&dragged)
            || !current_order.contains(&target)
        {
            return current_order.to_vec();
        }

        let dragged_pinned = self.is_pinned(dragged);
        let target_pinned = self.is_pinned(target);

        let mut order: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|&id| id != dragged)
            .collect();

        let pin_count = order.iter().filter(|id| self.is_pinned(**id)).count();

        if dragged_pinned {
            // Pinned tabs always stay inside 0..=pin_count
            let insert_idx = if target_pinned {
                let target_idx = order.iter().position(|&id| id == target).unwrap_or(0);
                if place_after {
                    (target_idx + 1).min(pin_count)
                } else {
                    target_idx.min(pin_count)
                }
            } else {
                pin_count
            };
            order.insert(insert_idx, dragged);
            return self.normalize_tab_order(&order);
        }

        if target_pinned {
            // Unpinned tab dropped onto pinned zone clamps to start of unpinned zone & ungroups
            self.tab_group.remove(&dragged);
            self.prune_empty_groups();
            order.insert(pin_count, dragged);
            return self.normalize_tab_order(&order);
        }

        // Both dragged and target are unpinned
        let target_group = self.tab_group.get(&target).copied();
        let dragged_group = self.tab_group.get(&dragged).copied();
        let target_idx = order
            .iter()
            .position(|&id| id == target)
            .unwrap_or(order.len());

        let next_group = match target_group {
            Some(tg) => {
                // Determine whether dropping at the exterior edge of `tg` (from outside) or inside `tg`
                let group_first = order
                    .iter()
                    .position(|id| self.tab_group.get(id) == Some(&tg));
                let group_last = order
                    .iter()
                    .rposition(|id| self.tab_group.get(id) == Some(&tg));
                let at_outer_left = !place_after && group_first == Some(target_idx);
                let at_outer_right = place_after && group_last == Some(target_idx);
                if dragged_group == Some(tg) || (!at_outer_left && !at_outer_right) {
                    Some(tg)
                } else {
                    None
                }
            }
            None => None,
        };

        if let Some(gid) = next_group {
            self.tab_group.insert(dragged, gid);
        } else {
            self.tab_group.remove(&dragged);
        }
        self.prune_empty_groups();

        let insert_idx = if place_after {
            (target_idx + 1).min(order.len())
        } else {
            target_idx
        }
        .max(pin_count);
        order.insert(insert_idx, dragged);
        self.normalize_tab_order(&order)
    }

    /// Drops `dragged` directly onto a group header chip, joining that group.
    pub fn drop_tab_into_group(
        &mut self,
        dragged: TabId,
        group_id: u64,
        current_order: &[TabId],
    ) -> Vec<TabId> {
        if !current_order.contains(&dragged) || !self.groups.iter().any(|g| g.id == group_id) {
            return current_order.to_vec();
        }
        self.assign_tab_to_group(dragged, group_id, current_order)
    }

    /// Moves an entire tab group atomically before or after `target`, staying strictly after the
    /// pinned zone.
    pub fn drop_group_relative(
        &mut self,
        dragged_group_id: u64,
        target: GroupDropTarget,
        place_after: bool,
        current_order: &[TabId],
    ) -> Vec<TabId> {
        if matches!(target, GroupDropTarget::Group(gid) if gid == dragged_group_id) {
            return current_order.to_vec();
        }
        let members = self.group_member_tabs(dragged_group_id, current_order);
        if members.is_empty() {
            return current_order.to_vec();
        }
        let member_set: HashSet<TabId> = members.iter().copied().collect();
        let mut remaining: Vec<TabId> = current_order
            .iter()
            .copied()
            .filter(|id| !member_set.contains(id))
            .collect();
        let pin_count = remaining.iter().filter(|id| self.is_pinned(**id)).count();

        let insert_idx = match target {
            GroupDropTarget::Tab(target_tab) => {
                if member_set.contains(&target_tab) {
                    return current_order.to_vec();
                }
                if self.is_pinned(target_tab) {
                    pin_count
                } else if let Some(&target_gid) = self.tab_group.get(&target_tab) {
                    // Place cleanly outside the target's group so we never split it
                    if place_after {
                        remaining
                            .iter()
                            .rposition(|id| self.tab_group.get(id) == Some(&target_gid))
                            .map_or(remaining.len(), |i| i + 1)
                    } else {
                        remaining
                            .iter()
                            .position(|id| self.tab_group.get(id) == Some(&target_gid))
                            .unwrap_or(pin_count)
                    }
                } else {
                    let pos = remaining
                        .iter()
                        .position(|&id| id == target_tab)
                        .unwrap_or(remaining.len());
                    if place_after { pos + 1 } else { pos }
                }
            }
            GroupDropTarget::Group(target_gid) => {
                if place_after {
                    remaining
                        .iter()
                        .rposition(|id| self.tab_group.get(id) == Some(&target_gid))
                        .map_or(remaining.len(), |i| i + 1)
                } else {
                    remaining
                        .iter()
                        .position(|id| self.tab_group.get(id) == Some(&target_gid))
                        .unwrap_or(pin_count)
                }
            }
        }
        .clamp(pin_count, remaining.len());

        remaining.splice(insert_idx..insert_idx, members);
        self.normalize_tab_order(&remaining)
    }

    /// Produces a read-only cross-plugin [`TabOrgSnapshot`] for `ServiceRegistry`.
    pub fn org_snapshot(&self) -> TabOrgSnapshot {
        let pinned_tabs: Vec<TabId> = self
            .known_tab_order
            .iter()
            .copied()
            .filter(|id| self.is_pinned(*id))
            .collect();

        let groups: Vec<TabGroupSnapshot> = self
            .groups
            .iter()
            .filter_map(|g| {
                let tab_ids = self.group_member_tabs(g.id, &self.known_tab_order);
                (!tab_ids.is_empty()).then(|| TabGroupSnapshot {
                    id: g.id,
                    name: g.name.clone(),
                    color: g.color.clone(),
                    collapsed: g.collapsed,
                    tab_ids,
                })
            })
            .collect();

        let (unread_tabs, unread_sessions) = if self.config.update_hint_style.is_enabled() {
            (
                self.unread_tabs.iter().copied().collect(),
                self.unread_sessions.iter().copied().collect(),
            )
        } else {
            (Vec::new(), Vec::new())
        };

        TabOrgSnapshot {
            pinned_tabs,
            groups,
            unread_tabs,
            unread_sessions,
        }
    }

    /// Restores pin, group, and watermark metadata for tabs adopted from another window.
    pub fn apply_adopted_tab_metadata(&mut self, meta: AdoptedTabOrgMetadata) {
        for tid in meta.pinned_tabs {
            if !self.pinned_tabs.contains(&tid) {
                self.pinned_tabs.push(tid);
            }
            if !self.known_tab_order.contains(&tid) {
                self.known_tab_order.push(tid);
            }
        }
        if let Some(group_info) = meta.group
            && !meta.group_tabs.is_empty()
        {
            let group_id = self.next_group_id;
            self.next_group_id = self.next_group_id.saturating_add(1);
            let group_name = if group_info.name.trim().is_empty() {
                format!("Group {group_id}")
            } else {
                group_info.name
            };
            let group_color = if group_info.color.trim().is_empty() {
                let preset_len = u64::try_from(TAB_COLOR_PRESETS.len()).unwrap_or(1);
                let preset_idx =
                    usize::try_from(group_id.saturating_sub(1) % preset_len).unwrap_or(0);
                TAB_COLOR_PRESETS[preset_idx].hex.to_string()
            } else {
                group_info.color
            };
            self.groups.push(TabGroup {
                id: group_id,
                name: group_name,
                color: group_color,
                collapsed: group_info.collapsed,
            });
            for tid in meta.group_tabs {
                if !self.pinned_tabs.contains(&tid) {
                    self.tab_group.insert(tid, group_id);
                }
                if !self.known_tab_order.contains(&tid) {
                    self.known_tab_order.push(tid);
                }
            }
        }
        for (tid, wm) in meta.tab_watermarks {
            self.tab_watermarks.insert(tid, wm.clamped());
        }
    }

    pub fn prune_empty_groups(&mut self) {
        let active_group_ids: HashSet<u64> = self.tab_group.values().copied().collect();
        self.groups.retain(|g| active_group_ids.contains(&g.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::RgbColor;

    fn make_tabs(n: usize) -> Vec<TabId> {
        (0..n).map(|_| TabId::new()).collect()
    }

    #[test]
    fn pin_and_unpin_enforce_left_pinned_zone_invariant() {
        let mut st = TabsState::default();
        let tabs = make_tabs(4);
        let [t0, t1, t2, t3] = [tabs[0], tabs[1], tabs[2], tabs[3]];

        // Pin t2 -> moves to index 0
        let order = st.pin_tab(t2, &tabs);
        assert_eq!(order, vec![t2, t0, t1, t3]);
        assert!(st.is_pinned(t2));

        // Pin t3 -> moves to index 1 (end of pinned zone)
        let order = st.pin_tab(t3, &order);
        assert_eq!(order, vec![t2, t3, t0, t1]);

        // Unpin t2 -> moves cleanly to right after remaining pinned tab t3
        let order = st.unpin_tab(t2, &order);
        assert_eq!(order, vec![t3, t2, t0, t1]);
        assert!(!st.is_pinned(t2));
        assert!(st.is_pinned(t3));
    }

    #[test]
    fn groups_stay_contiguous_and_respect_pinned_tabs() {
        let mut st = TabsState::default();
        let tabs = make_tabs(5);
        let [t0, t1, t2, t3, t4] = [tabs[0], tabs[1], tabs[2], tabs[3], tabs[4]];

        let order = st.pin_tab(t0, &tabs);
        let (gid, order) = st.create_group_with_tab(t1, Some("Prod".into()), None, &order);
        // Add t4 into Prod -> must move contiguously right next to t1!
        let order = st.assign_tab_to_group(t4, gid, &order);
        assert_eq!(order, vec![t0, t1, t4, t2, t3]);
        assert_eq!(st.group_member_tabs(gid, &order), vec![t1, t4]);

        // Close others from t2 preserves pinned t0 and t2, closes t1, t4, t3
        let others = st.close_other_tabs(t2, &order);
        assert_eq!(others, vec![t1, t4, t3]);

        // Close right from t0 closes all unpinned tabs, never pinned tabs
        let right = st.close_tabs_to_right(t0, &order);
        assert_eq!(right, vec![t1, t4, t2, t3]);

        // Ungroup t1 moves it cleanly after remaining member t4
        let order = st.ungroup_tab(t1, &order);
        assert_eq!(order, vec![t0, t4, t1, t2, t3]);
        assert_eq!(st.group_member_tabs(gid, &order), vec![t4]);
    }

    #[test]
    fn drag_and_drop_respects_pinned_zone_and_moves_groups_atomically() {
        let mut st = TabsState::default();
        let tabs = make_tabs(5);
        let [t0, t1, t2, t3, t4] = [tabs[0], tabs[1], tabs[2], tabs[3], tabs[4]];

        let order = st.pin_tab(t0, &tabs);
        let (gid, order) = st.create_group_with_tab(t1, Some("API".into()), None, &order);
        let order = st.assign_tab_to_group(t2, gid, &order);
        // Current order: [t0(pin), [t1, t2](API), t3, t4]
        assert_eq!(order, vec![t0, t1, t2, t3, t4]);

        // Dragging pinned t0 onto unpinned t4 clamps to pinned zone
        let clamped = st.drop_tab_relative(t0, t4, true, &order);
        assert_eq!(clamped[0], t0);

        // Dragging unpinned t4 onto pinned t0 clamps right after pinned zone
        let after_pin = st.drop_tab_relative(t4, t0, false, &order);
        assert_eq!(after_pin, vec![t0, t4, t1, t2, t3]);

        // Dropping t3 directly onto group chip API joins API at tail
        let joined = st.drop_tab_into_group(t3, gid, &after_pin);
        assert_eq!(joined, vec![t0, t4, t1, t2, t3]);
        assert_eq!(st.group_member_tabs(gid, &joined), vec![t1, t2, t3]);

        // Dragging entire group API before t4 moves all 3 members atomically
        let moved_group = st.drop_group_relative(gid, GroupDropTarget::Tab(t4), false, &joined);
        assert_eq!(moved_group, vec![t0, t1, t2, t3, t4]);
    }

    #[test]
    fn unread_tracking_ignores_active_tab_and_rolls_up_to_groups() {
        let mut st = TabsState::default();
        let t1 = TabId::new();
        let t2 = TabId::new();
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        st.on_tab_opened(t1, s1);
        st.on_tab_opened(t2, s2);
        st.active_tab = Some(t1);
        let (gid, _) = st.create_group_with_tab(t2, Some("BG".into()), None, &[t1, t2]);

        // Activity on active tab is ignored
        assert!(!st.mark_session_activity(s1));
        assert!(!st.has_unread_tab(t1));

        // Activity on unfocused tab marks tab & rolls up to its group
        assert!(st.mark_session_activity(s2));
        assert!(st.has_unread_tab(t2));
        assert!(st.group_has_unread(gid));
        assert_eq!(st.group_unread_count(gid), 1);

        // Focusing clears both tab & group unread hints
        assert!(st.clear_tab_unread(t2));
        assert!(!st.has_unread_tab(t2));
        assert!(!st.group_has_unread(gid));
    }

    #[test]
    fn watermark_resolution_and_quick_toggle_work_per_session() {
        let mut st = TabsState::default();
        let tid = TabId::new();
        let sid = SessionId::new();
        assert!(st.resolve_watermark(tid, sid).is_none());

        st.quick_toggle_watermark(tid, Some(sid), "prod-db");
        let wm = st.resolve_watermark(tid, sid).expect("watermark enabled");
        assert!(wm.is_visible());
        assert_eq!(wm.text, "prod-db");

        // Second toggle suppresses watermark explicitly (enabled = false, still returns Some)
        st.quick_toggle_watermark(tid, Some(sid), "prod-db");
        let suppressed = st.resolve_watermark(tid, sid).expect("explicit override");
        assert!(!suppressed.enabled);
        assert!(!suppressed.is_visible());

        // Custom explicit watermark with color & extreme opacity clamps cleanly
        st.set_watermark(
            tid,
            Some(sid),
            &SessionWatermark {
                enabled: true,
                text: "STAGING".to_string(),
                color: Some(RgbColor::from_u32(0xF59E0B)),
                opacity: 9.0,
                font_scale: 0.1,
            },
        );
        let custom = st.resolve_watermark(tid, sid).unwrap();
        assert_eq!(custom.opacity, SessionWatermark::MAX_OPACITY);
        assert_eq!(custom.font_scale, SessionWatermark::MIN_FONT_SCALE);

        // Clearing override returns None (falls back to env-isolation)
        st.clear_watermark(tid, Some(sid));
        assert!(st.resolve_watermark(tid, sid).is_none());
    }

    #[test]
    fn strip_running_command_preserves_clean_base_or_custom_title() {
        assert_eq!(
            strip_running_command_from_title("cargo test · PowerShell", Some("cargo test")),
            "PowerShell"
        );
        assert_eq!(
            strip_running_command_from_title("Deploy Box · cargo test", Some("cargo test")),
            "Deploy Box"
        );
        assert_eq!(
            strip_running_command_from_title("PowerShell", Some("cargo test")),
            "PowerShell"
        );
        assert_eq!(
            strip_running_command_from_title("cargo test", Some("cargo test")),
            "cargo test"
        );
        assert_eq!(
            strip_running_command_from_title("PowerShell", None),
            "PowerShell"
        );
    }

    #[test]
    fn session_closed_recomputes_or_clears_split_tab_progress() {
        let mut st = TabsState::default();
        let tid = TabId::new();
        let s1 = SessionId::new();
        let s2 = SessionId::new();
        st.on_tab_opened(tid, s1);
        st.session_to_tab.insert(s2, tid);

        let p1 = TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: Some(40),
        };
        let p2 = TerminalProgressUpdate {
            state: TerminalProgressState::Paused,
            progress: Some(75),
        };
        assert!(st.set_progress(Some(tid), s1, p1));
        assert!(st.set_progress(Some(tid), s2, p2));
        assert_eq!(st.progress_for_tab(tid), Some(p2));

        // Closing s2 falls back to sibling session s1's active progress.
        assert!(st.on_session_closed(s2));
        assert_eq!(st.progress_for_tab(tid), Some(p1));

        // Closing s1 removes tab progress completely.
        assert!(st.on_session_closed(s1));
        assert_eq!(st.progress_for_tab(tid), None);
    }

    #[test]
    fn migrate_sessions_to_tab_preserves_watermarks_and_progress_across_tab_close() {
        let mut st = TabsState::default();
        let src_tab = TabId::new();
        let dst_tab = TabId::new();
        let s_src = SessionId::new();
        let s_dst = SessionId::new();
        st.on_tab_opened(src_tab, s_src);
        st.on_tab_opened(dst_tab, s_dst);
        st.active_tab = Some(dst_tab);

        let wm = SessionWatermark {
            enabled: true,
            text: "PROD-DB".to_string(),
            color: Some(RgbColor::new(239, 68, 68)),
            opacity: 0.25,
            font_scale: 1.0,
        };
        st.set_watermark(src_tab, None, &wm);
        let prog = TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: Some(64),
        };
        assert!(st.set_progress(Some(src_tab), s_src, prog));
        assert!(st.mark_session_activity(s_src));
        assert!(st.unread_tabs.contains(&src_tab));

        // Migrate before closing src_tab (exact dock-tab-into-split sequence).
        st.migrate_sessions_to_tab(src_tab, dst_tab, &[s_src]);
        st.on_tab_closed(src_tab);

        // Watermark & progress survived on s_src under dst_tab; unread cleared since dst_tab is active.
        assert_eq!(st.session_to_tab.get(&s_src), Some(&dst_tab));
        assert_eq!(
            st.resolve_watermark(dst_tab, s_src)
                .map(|resolved| resolved.text),
            Some("PROD-DB".to_string())
        );
        assert_eq!(st.progress_for_tab(dst_tab), Some(prog));
        assert!(!st.unread_sessions.contains(&s_src));
        assert!(!st.unread_tabs.contains(&src_tab));

        // Cross-window split adoption registers session ownership & carries watermark without
        // overwriting target tab's own tab-level watermark.
        let s_remote = SessionId::new();
        let remote_wm = SessionWatermark {
            enabled: true,
            text: "STAGING".to_string(),
            color: None,
            opacity: 0.2,
            font_scale: 1.0,
        };
        st.adopt_split_sessions(dst_tab, &[s_remote], Some(remote_wm));
        assert_eq!(st.session_to_tab.get(&s_remote), Some(&dst_tab));
        assert_eq!(
            st.resolve_watermark(dst_tab, s_remote).map(|w| w.text),
            Some("STAGING".to_string())
        );
        assert_eq!(st.resolve_watermark(dst_tab, s_dst), None);
    }
}
