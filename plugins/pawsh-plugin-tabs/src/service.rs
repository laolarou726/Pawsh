//! Cross-plugin [`TabOrganizationProvider`] implementation published into `ServiceRegistry`
//! so other sidebars (e.g. `pawsh.ssh`) can render grouped tab trees with zero compile-time deps.

use crate::state::TabsState;
use parking_lot::RwLock;
use pawsh_core::{SessionId, TabId};
use pawsh_plugin_api::{TabOrgSnapshot, TabOrganizationProvider};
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
}
