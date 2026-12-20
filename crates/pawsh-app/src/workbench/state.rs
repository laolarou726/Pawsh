//! Lean Core workspace state (`CoreState`) free of any SSH, theme-catalog, acrylic,
//! or plugin-private UI fields.

use crate::core_settings::{CoreTerminalUiState, TAB_TERMINAL};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    ConnectionState, LOCAL_TRANSPORT_ID, LayoutNode, PaneId, PluginId, SessionId, SessionNotice,
    SessionTarget, TabId, TerminalSize, WindowId,
};
use pawsh_plugin_api::OverlayId;
use pawsh_term::{LocalProfileCatalog, discover_local_profiles, discover_local_profiles_fast};
use pawsh_ui::{ActiveSessionSummary, SessionSummary, TabSummary};
use std::collections::HashMap;
use std::time::Instant;

/// Lightweight metadata tracked per live session on the workbench (zero grid copies!).
#[derive(Clone, Debug)]
pub struct CoreSessionMeta {
    pub id: SessionId,
    pub target: SessionTarget,
    pub title: String,
    pub connection_state: ConnectionState,
    pub size: TerminalSize,
}

impl CoreSessionMeta {
    pub fn new(id: SessionId, target: SessionTarget, initial_size: TerminalSize) -> Self {
        let initial_state = if target.is_local() {
            ConnectionState::Connected
        } else {
            ConnectionState::Connecting
        };
        let title = target.display_label();
        Self {
            id,
            target,
            title,
            connection_state: initial_state,
            size: initial_size,
        }
    }
}

/// Collects all `(PaneId, SessionId)` leaf pairs from a [`LayoutNode`] in DFS order.
pub fn layout_leaves(layout: &LayoutNode) -> Vec<(PaneId, SessionId)> {
    let mut out = Vec::new();
    collect_layout_leaves(layout, &mut out);
    out
}

fn collect_layout_leaves(node: &LayoutNode, out: &mut Vec<(PaneId, SessionId)>) {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => out.push((*pane_id, *session_id)),
        LayoutNode::Split { first, second, .. } => {
            collect_layout_leaves(first, out);
            collect_layout_leaves(second, out);
        }
    }
}

/// Descriptor for a plugin-contributed workspace tab (e.g. SSH Tunnels or standalone SFTP).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginTabView {
    pub plugin_id: PluginId,
    pub view_id: String,
    pub bound_session: Option<SessionId>,
    pub icon_path: Option<String>,
}

/// Active subtle non-blocking toast notice (e.g. seamless reconnect hint).
#[derive(Clone, Debug)]
pub struct ActiveSessionNotice {
    pub session_id: SessionId,
    pub notice: SessionNotice,
    pub expires_at: Instant,
}

/// Top-level workspace tab containing either a terminal pane layout (`plugin_view == None`)
/// or a plugin-contributed workspace view (`plugin_view == Some(..)`).
#[derive(Clone, Debug)]
pub struct WorkspaceTab {
    pub id: TabId,
    pub title: String,
    pub layout: LayoutNode,
    pub focused_pane: PaneId,
    pub plugin_view: Option<PluginTabView>,
}

impl WorkspaceTab {
    pub fn single_pane(title: impl Into<String>, pane_id: PaneId, session_id: SessionId) -> Self {
        Self {
            id: TabId::new(),
            title: title.into(),
            layout: LayoutNode::Leaf {
                pane_id,
                session_id,
            },
            focused_pane: pane_id,
            plugin_view: None,
        }
    }

    pub fn plugin_view(
        title: impl Into<String>,
        plugin_id: PluginId,
        view_id: String,
        icon_path: Option<String>,
        bound_session: Option<SessionId>,
    ) -> Self {
        let sentinel_pane = PaneId::new();
        let sentinel_session = SessionId::new();
        Self {
            id: TabId::new(),
            title: title.into(),
            layout: LayoutNode::Leaf {
                pane_id: sentinel_pane,
                session_id: sentinel_session,
            },
            focused_pane: sentinel_pane,
            plugin_view: Some(PluginTabView {
                plugin_id,
                view_id,
                bound_session,
                icon_path,
            }),
        }
    }

    #[inline]
    pub fn is_plugin_view(&self) -> bool {
        self.plugin_view.is_some()
    }

    /// Returns terminal `(PaneId, SessionId)` leaves for terminal tabs, or an empty `Vec`
    /// for plugin-contributed workspace tabs.
    pub fn terminal_leaves(&self) -> Vec<(PaneId, SessionId)> {
        if self.plugin_view.is_some() {
            Vec::new()
        } else {
            layout_leaves(&self.layout)
        }
    }
}

/// Lean Core workspace state owned by `PawshWorkbench`.
pub struct CoreState {
    pub window_id: WindowId,
    pub config_store: ConfigStore,
    pub config: AppConfig,
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab: TabId,
    pub sessions: HashMap<SessionId, CoreSessionMeta>,
    pub zoomed_pane: Option<PaneId>,
    pub active_overlay: Option<OverlayId>,
    pub active_popover: Option<OverlayId>,
    pub settings_open: bool,
    pub active_settings_tab: String,
    pub base_font_size: f32,
    pub terminal_ui: CoreTerminalUiState,
    pub active_notice: Option<ActiveSessionNotice>,
    pub local_profiles: LocalProfileCatalog,
}

impl CoreState {
    /// Initializes Core workspace state with one local shell tab ready to spawn.
    pub fn new(
        config_store: ConfigStore,
        config: AppConfig,
        open_settings: bool,
        settings_tab: Option<String>,
    ) -> (Self, PaneId, SessionId) {
        let initial_size = TerminalSize::default();
        let mut local_profiles = discover_local_profiles_fast();
        if let Some(ref pref) = config.terminal.default_profile
            && !pref.trim().is_empty()
            && !local_profiles
                .profiles
                .iter()
                .any(|p| p.id.eq_ignore_ascii_case(pref) || p.name.eq_ignore_ascii_case(pref))
        {
            local_profiles = discover_local_profiles();
        }
        let target = local_profiles.resolve_default(
            config.terminal.default_profile.as_deref(),
            config.terminal.default_shell.as_deref(),
        );
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let meta = CoreSessionMeta::new(session_id, target, initial_size);
        let tab = WorkspaceTab::single_pane(meta.title.clone(), pane_id, session_id);
        let active_tab = tab.id;
        let base_font_size = config.terminal.font_size;
        let bold_as_bright = config.terminal.bold_as_bright;

        let mut sessions = HashMap::new();
        sessions.insert(session_id, meta);

        let state = Self {
            window_id: WindowId::new(),
            config_store,
            config,
            tabs: vec![tab],
            active_tab,
            sessions,
            zoomed_pane: None,
            active_overlay: None,
            active_popover: None,
            settings_open: open_settings,
            active_settings_tab: settings_tab.unwrap_or_else(|| TAB_TERMINAL.to_string()),
            base_font_size,
            terminal_ui: CoreTerminalUiState {
                bold_as_bright,
                ..CoreTerminalUiState::default()
            },
            active_notice: None,
            local_profiles,
        };

        (state, pane_id, session_id)
    }

    /// Resolves the default local [`SessionTarget`] honoring `terminal.default_profile`
    /// and `terminal.default_shell`.
    pub fn default_local_target(&self) -> SessionTarget {
        self.local_profiles.resolve_default(
            self.config.terminal.default_profile.as_deref(),
            self.config.terminal.default_shell.as_deref(),
        )
    }

    /// Returns the effective default local profile ID for UI highlighting.
    pub fn effective_default_profile_id(&self) -> Option<&str> {
        self.local_profiles
            .effective_default_id(self.config.terminal.default_profile.as_deref())
    }

    pub fn active_tab_ref(&self) -> Option<&WorkspaceTab> {
        self.tabs.iter().find(|t| t.id == self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut WorkspaceTab> {
        self.tabs.iter_mut().find(|t| t.id == self.active_tab)
    }

    pub fn active_pane_and_session(&self) -> Option<(PaneId, SessionId)> {
        let tab = self.active_tab_ref()?;
        if tab.is_plugin_view() {
            return None;
        }
        let sid = tab.layout.session_for_pane(tab.focused_pane)?;
        Some((tab.focused_pane, sid))
    }

    pub fn active_session_meta(&self) -> Option<&CoreSessionMeta> {
        let tab = self.active_tab_ref()?;
        if let Some(pv) = &tab.plugin_view {
            return pv.bound_session.and_then(|sid| self.sessions.get(&sid));
        }
        let sid = tab.layout.session_for_pane(tab.focused_pane)?;
        self.sessions.get(&sid)
    }

    /// Returns current font zoom percentage when zoomed away from baseline (`Some(115)` etc.).
    pub fn font_zoom_percent(&self) -> Option<u16> {
        let base = self.base_font_size.max(8.0);
        let ratio = self.config.terminal.font_size / base;
        if (ratio - 1.0).abs() < 0.015 {
            None
        } else {
            Some((ratio * 100.0).round() as u16)
        }
    }

    /// Updates a session's title and propagates it to any tab whose focused pane owns it.
    /// Returns `true` only if any visible title actually changed.
    pub fn apply_session_title(&mut self, session_id: SessionId, title: &str) -> bool {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut changed = false;
        if let Some(meta) = self.sessions.get_mut(&session_id)
            && meta.title != trimmed
        {
            meta.title = trimmed.to_string();
            changed = true;
        }
        for tab in &mut self.tabs {
            if !tab.is_plugin_view()
                && tab.layout.session_for_pane(tab.focused_pane) == Some(session_id)
                && tab.title != trimmed
            {
                tab.title = trimmed.to_string();
                changed = true;
            }
        }
        changed
    }

    /// Promotes any secondary split panes across all multi-pane tabs into standalone top-level
    /// tabs so disabling `pawsh.split_panes` preserves 100% of live shell sessions.
    pub fn promote_splits_to_tabs(&mut self) -> bool {
        let mut promoted_any = false;
        let mut next_tabs = Vec::with_capacity(self.tabs.len());

        for mut tab in self.tabs.drain(..) {
            if tab.is_plugin_view() || tab.layout.pane_count() <= 1 {
                next_tabs.push(tab);
                continue;
            }

            promoted_any = true;
            let leaves = layout_leaves(&tab.layout);
            let primary = leaves
                .iter()
                .copied()
                .find(|(pid, _)| *pid == tab.focused_pane)
                .or_else(|| leaves.first().copied());

            if let Some((primary_pane, primary_session)) = primary {
                tab.layout = LayoutNode::Leaf {
                    pane_id: primary_pane,
                    session_id: primary_session,
                };
                tab.focused_pane = primary_pane;
                if let Some(meta) = self.sessions.get(&primary_session) {
                    tab.title.clone_from(&meta.title);
                }
                next_tabs.push(tab);

                for (pane_id, session_id) in leaves {
                    if pane_id == primary_pane {
                        continue;
                    }
                    let title = self
                        .sessions
                        .get(&session_id)
                        .map_or_else(|| "Shell".to_string(), |m| m.title.clone());
                    next_tabs.push(WorkspaceTab::single_pane(title, pane_id, session_id));
                }
            } else {
                next_tabs.push(tab);
            }
        }

        self.tabs = next_tabs;
        if promoted_any {
            self.zoomed_pane = None;
        }
        promoted_any
    }

    /// Builds lightweight [`TabSummary`] records for the titlebar and UI plugins.
    pub fn build_tab_summaries(&self) -> Vec<TabSummary> {
        self.tabs
            .iter()
            .map(|tab| {
                if let Some(pv) = &tab.plugin_view {
                    let connection_state = pv
                        .bound_session
                        .and_then(|sid| self.sessions.get(&sid))
                        .map_or(ConnectionState::Connected, |m| m.connection_state.clone());
                    return TabSummary {
                        id: tab.id,
                        title: tab.title.clone(),
                        transport_id: pv.plugin_id.as_str().to_string(),
                        icon_path: pv.icon_path.clone(),
                        color_tag: None,
                        connection_state,
                        pane_count: 1,
                        is_active: tab.id == self.active_tab,
                    };
                }

                let focused_meta = tab
                    .layout
                    .session_for_pane(tab.focused_pane)
                    .and_then(|sid| self.sessions.get(&sid));

                let (transport_id, icon_path, color_tag, connection_state, title) =
                    match focused_meta {
                        Some(meta) => (
                            meta.target.transport_id.clone(),
                            meta.target.icon_path.clone(),
                            meta.target.color_tag.clone(),
                            meta.connection_state.clone(),
                            if meta.title.is_empty() {
                                tab.title.clone()
                            } else {
                                meta.title.clone()
                            },
                        ),
                        None => (
                            LOCAL_TRANSPORT_ID.to_string(),
                            None,
                            None,
                            ConnectionState::Disconnected { reason: None },
                            tab.title.clone(),
                        ),
                    };

                TabSummary {
                    id: tab.id,
                    title,
                    transport_id,
                    icon_path,
                    color_tag,
                    connection_state,
                    pane_count: tab.layout.pane_count(),
                    is_active: tab.id == self.active_tab,
                }
            })
            .collect()
    }

    /// Builds the active session summary for status bars and plugins.
    pub fn build_active_session_summary(&self) -> Option<SessionSummary> {
        let meta = self.active_session_meta()?;
        Some(SessionSummary {
            id: meta.id,
            target: meta.target.clone(),
            title: meta.title.clone(),
            detail_text: meta.target.subtitle.clone(),
            connection_state: meta.connection_state.clone(),
            size: meta.size,
        })
    }

    /// Builds lightweight entries for every open pane/session across all tabs (used by sidebars).
    pub fn build_all_session_summaries(&self) -> Vec<ActiveSessionSummary> {
        let active_pane = self
            .active_tab_ref()
            .filter(|t| !t.is_plugin_view())
            .map(|t| t.focused_pane);
        let mut out = Vec::new();
        for tab in &self.tabs {
            for (pane_id, session_id) in tab.terminal_leaves() {
                if let Some(meta) = self.sessions.get(&session_id) {
                    let subtitle = meta
                        .target
                        .subtitle
                        .clone()
                        .unwrap_or_else(|| format!("{}×{}", meta.size.cols, meta.size.rows));
                    out.push(ActiveSessionSummary {
                        tab_id: tab.id,
                        pane_id,
                        session_id,
                        transport_id: meta.target.transport_id.clone(),
                        icon_path: meta.target.icon_path.clone(),
                        title: meta.title.clone(),
                        subtitle,
                        connection_state: meta.connection_state.clone(),
                        is_active: tab.id == self.active_tab && active_pane == Some(pane_id),
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::SplitDirection;
    use std::path::PathBuf;

    fn test_state() -> (CoreState, PaneId, SessionId) {
        let store = ConfigStore::at_dir(PathBuf::from("/tmp/pawsh-core-state-test"));
        CoreState::new(store, AppConfig::default(), false, None)
    }

    #[test]
    fn promote_splits_to_tabs_preserves_all_sessions_without_killing_shells() {
        let (mut state, p1, s1) = test_state();
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let p3 = PaneId::new();
        let s3 = SessionId::new();

        state.sessions.insert(
            s2,
            CoreSessionMeta::new(s2, SessionTarget::local_default(), TerminalSize::default()),
        );
        state.sessions.insert(
            s3,
            CoreSessionMeta::new(s3, SessionTarget::local_default(), TerminalSize::default()),
        );

        {
            let tab = state.active_tab_mut().unwrap();
            assert!(
                tab.layout
                    .split_pane(p1, SplitDirection::Horizontal, p2, s2)
            );
            assert!(tab.layout.split_pane(p2, SplitDirection::Vertical, p3, s3));
            tab.focused_pane = p2;
            assert_eq!(tab.layout.pane_count(), 3);
        }
        state.zoomed_pane = Some(p2);

        assert!(state.promote_splits_to_tabs());
        assert_eq!(state.tabs.len(), 3);
        assert!(state.zoomed_pane.is_none());

        // Primary tab retains focused pane p2; p1 and p3 are promoted to standalone tabs.
        assert_eq!(state.tabs[0].focused_pane, p2);
        assert_eq!(state.tabs[0].layout.pane_count(), 1);
        assert_eq!(state.tabs[1].layout.pane_count(), 1);
        assert_eq!(state.tabs[2].layout.pane_count(), 1);

        let all_sessions: Vec<SessionId> = state
            .tabs
            .iter()
            .flat_map(|t| layout_leaves(&t.layout).into_iter().map(|(_, s)| s))
            .collect();
        assert_eq!(all_sessions.len(), 3);
        assert!(all_sessions.contains(&s1));
        assert!(all_sessions.contains(&s2));
        assert!(all_sessions.contains(&s3));
    }

    #[test]
    fn title_update_propagates_to_focused_tab_and_deduplicates() {
        let (mut state, _, s1) = test_state();
        assert!(state.apply_session_title(s1, "vim main.rs"));
        assert_eq!(state.tabs[0].title, "vim main.rs");
        assert!(!state.apply_session_title(s1, "vim main.rs"));
        assert!(!state.apply_session_title(s1, "   "));
    }
}
