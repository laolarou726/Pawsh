//! Cross-plugin [`TabOrganizationProvider`] implementation published into `ServiceRegistry`
//! so other sidebars (e.g. `pawsh.ssh`) can render grouped tab trees, open full tab/group
//! right-click context menus, and perform drag-and-drop reordering with zero compile-time deps.

use crate::ACTIONS;
use crate::state::{TabsMessage, TabsState};
use parking_lot::RwLock;
use pawsh_core::{SessionId, SessionWatermark, TabId, WindowId};
use pawsh_plugin_api::{
    AdoptedTabOrgMetadata, HostAction, TabDragPayload, TabDropIndicator, TabOrgSnapshot,
    TabOrganizationProvider,
};
use std::sync::Arc;

/// Thread-safe handle registered under `Arc<dyn TabOrganizationProvider>` in `ServiceRegistry`.
pub struct TabsOrganizationService {
    shared: Arc<RwLock<TabsState>>,
}

impl TabsOrganizationService {
    pub fn new(shared: Arc<RwLock<TabsState>>) -> Self {
        Self { shared }
    }
}

impl TabOrganizationProvider for TabsOrganizationService {
    fn snapshot(&self) -> TabOrgSnapshot {
        self.shared.read().org_snapshot()
    }

    fn is_pinned(&self, tab_id: TabId) -> bool {
        self.shared.read().is_pinned(tab_id)
    }

    fn has_unread_tab(&self, tab_id: TabId) -> bool {
        self.shared.read().has_unread_tab(tab_id)
    }

    fn has_unread_session(&self, session_id: SessionId) -> bool {
        let guard = self.shared.read();
        guard.config.update_hint_style.is_enabled() && guard.unread_sessions.contains(&session_id)
    }

    fn toggle_group_collapsed(&self, group_id: u64) -> bool {
        self.shared.write().toggle_group_collapsed(group_id)
    }

    fn open_tab_context_menu(
        &self,
        tab_id: TabId,
        session_id: Option<SessionId>,
        anchor_x: f32,
        anchor_y: f32,
    ) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::OpenTabContextMenu {
            tab_id,
            session_id,
            anchor_x,
            anchor_y,
        })]
    }

    fn open_group_context_menu(
        &self,
        group_id: u64,
        anchor_x: f32,
        anchor_y: f32,
    ) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::OpenGroupContextMenu {
            group_id,
            anchor_x,
            anchor_y,
        })]
    }

    fn create_group_for_tab(&self, tab_id: TabId) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::CreateGroupWithTab(tab_id))]
    }

    fn set_all_groups_collapsed(&self, collapsed: bool) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::SetAllGroupsCollapsed(collapsed))]
    }

    fn toggle_pin_tab(&self, tab_id: TabId) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::TogglePinTab(tab_id))]
    }

    fn drag_indicator(&self) -> Option<TabDropIndicator> {
        self.shared.read().drag_indicator
    }

    fn set_drag_indicator(&self, indicator: Option<TabDropIndicator>) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::SetDragIndicator(indicator))]
    }

    fn drop_on_tab(
        &self,
        payload: TabDragPayload,
        target_window_id: WindowId,
        target_tab_id: TabId,
        place_after: bool,
    ) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::DropOnTab {
            payload,
            target_window_id,
            target_tab_id,
            place_after,
        })]
    }

    fn drop_on_group(
        &self,
        payload: TabDragPayload,
        target_window_id: WindowId,
        target_group_id: u64,
        place_after: bool,
    ) -> Vec<HostAction> {
        vec![ACTIONS.message(TabsMessage::DropOnGroup {
            payload,
            target_window_id,
            target_group_id,
            place_after,
        })]
    }

    fn resolve_tab_watermark(&self, tab_id: TabId) -> Option<SessionWatermark> {
        self.shared
            .read()
            .tab_watermarks
            .get(&tab_id)
            .map(SessionWatermark::clamped)
    }

    fn apply_adopted_tab_metadata(&self, meta: AdoptedTabOrgMetadata) {
        self.shared.write().apply_adopted_tab_metadata(meta);
    }

    fn migrate_sessions_to_tab(&self, from_tab: TabId, to_tab: TabId, session_ids: &[SessionId]) {
        self.shared
            .write()
            .migrate_sessions_to_tab(from_tab, to_tab, session_ids);
    }

    fn adopt_split_sessions(
        &self,
        target_tab: TabId,
        session_ids: &[SessionId],
        watermark: Option<SessionWatermark>,
    ) {
        self.shared
            .write()
            .adopt_split_sessions(target_tab, session_ids, watermark);
    }
}
