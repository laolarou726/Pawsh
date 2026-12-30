//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.containers"`.

use crate::actions::{
    ActionFeedback, ContainerAction, ManagedTarget, RemoveConfirmState, execute_lifecycle_action,
    handle_remove_confirm_key_down, render_remove_confirm_modal,
};
use crate::i18n::{ContainersKey, localize, localize_fmt};
use crate::inspect::{InspectModalState, fetch_inspect, render_inspect_modal};
use crate::model::{ContainerSessionMode, ContainerTargetSpec, DiscoverySource};
use crate::plugin::{
    ContainersSharedState, DiscoveryRefreshMode, RemoteSessionCandidate, containers_capabilities,
    spawn_background_discovery_for_source_with_mode, spawn_background_discovery_with_mode,
};
use crate::port_forward::{
    PortForwardField, PortForwardModalState, PortForwardRequest, PublishedPort,
    open_url_in_browser, render_port_forward_modal, validate_browser_url,
};
use crate::settings_tab::render_containers_settings_tab;
use crate::sidebar::{SidebarActionContext, render_containers_sidebar};
use crate::stats::{
    StatsModalState, StatsPollDirective, fetch_stats_once_cancellable, next_stats_poll_directive,
    render_stats_modal,
};
use crate::{
    CMD_REFRESH, CMD_TOGGLE_SIDEBAR, OVERLAY_INSPECT, OVERLAY_PORT_FORWARD, OVERLAY_REMOVE_CONFIRM,
    OVERLAY_STATS, PLUGIN_ID, TAB_CONTAINERS,
};
use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, MouseButton, ParentElement,
    Styled, Task, Window, div,
};
use parking_lot::RwLock;
use pawsh_core::{ConnectionState, PaneId, PluginId, SessionId, TabId};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, OverlayId, PluginActions, PluginCapabilities,
    SettingsSearchItem, SettingsTabDescriptor, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{
    ButtonVariant, DrawerContainer, DrawerDock, IconButton, TextEditOutcome, TextEditState,
};
use pawsh_ui::motion::{MotionPolicy, PresenceController, SpringPreset};
use pawsh_ui::{
    BASE_UI_REM_PX, FormKeyDispatch, HostActionSink, ICON_TOOLBAR, IconName, SidebarRenderOutput,
    UiPlugin, WorkspaceRenderView, is_escape_key, spawn_notify_refresh_task,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Active runtime filter tab inside the Containers sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContainersRuntimeFilter {
    #[default]
    All,
    Docker,
    Podman,
    Nerdctl,
    Kubernetes,
}

/// Plugin-private UI mutation messages dispatched via [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContainersUiMsg {
    ToggleSidebar,
    RefreshNow,
    SelectSource(DiscoverySource),
    FollowActiveSource,
    SetRuntimeFilter(ContainersRuntimeFilter),
    FocusSearch(bool),
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SelectKubeContext(String),
    SelectKubeNamespace(Option<String>),
    ToggleAllNamespaces,
    SetDefaultShell(String),
    SetDefaultLogTail(u32),
    ToggleLogTimestamps,
    SetAutoRefreshSecs(u64),
    ToggleShowStopped,
    ToggleRemoteDiscovery,
    ToggleFollowActiveRemote,
    OpenOrFocusTarget(ContainerTargetSpec),

    // P4.6 lifecycle actions & confirm-before-remove modal
    ExecuteAction {
        target: ManagedTarget,
        action: ContainerAction,
        source: DiscoverySource,
    },
    PromptRemove {
        target: ManagedTarget,
        source: DiscoverySource,
    },
    ToggleRemoveForce,
    ConfirmRemove,
    CloseRemoveConfirm,
    DismissFeedback,

    // P4.6 Inspect JSON modal
    OpenInspect {
        target: ManagedTarget,
        source: DiscoverySource,
    },
    RefreshInspect,
    CloseInspect,
    FocusInspectSearch(bool),
    SetInspectSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearInspectSearch,
    CopyInspectJson,

    // P4.6 Live Stats modal (strictly on-demand polling)
    OpenStats {
        target: ManagedTarget,
        source: DiscoverySource,
    },
    RefreshStatsNow,
    CloseStats,

    // P4.6 Published Ports & kubectl port-forward modal
    OpenPortsModal {
        target: ManagedTarget,
        source: DiscoverySource,
        published_ports: Vec<PublishedPort>,
    },
    ClosePortForwardModal,
    FocusPortForwardField(PortForwardField),
    SetPortForwardFieldSelection {
        field: PortForwardField,
        anchor: Option<usize>,
        cursor: usize,
    },
    StartKubePortForward,
    StopKubePortForward(u64),
    StopAllPortForwards,
    CopyText {
        text: String,
        label: String,
    },
    OpenExternalUrl(String),
}

#[derive(Clone, Debug)]
enum PendingBgOp {
    LifecycleAction {
        target: ManagedTarget,
        action: ContainerAction,
        source: DiscoverySource,
    },
    FetchInspect {
        request_id: u64,
        target: ManagedTarget,
        source: DiscoverySource,
    },
    StartStatsPolling {
        session_id: u64,
        target: ManagedTarget,
        source: DiscoverySource,
    },
    FetchStatsOnce {
        session_id: u64,
        target: ManagedTarget,
        source: DiscoverySource,
    },
    StartKubePortForward {
        context: Option<String>,
        namespace: String,
        pod: String,
        local_port: u16,
        remote_port: u16,
    },
    OpenBrowserUrl(String),
}

#[derive(Clone, Debug)]
struct WindowSessionEntry {
    tab_id: TabId,
    pane_id: Option<PaneId>,
    session_id: SessionId,
    connection_state: ConnectionState,
    is_active: bool,
}

/// Foreground GPUI state for the Containers sidebar and modals.
#[derive(Clone, Debug, Default)]
pub struct ContainersUiState {
    pub search: TextEditState,
    pub search_focused: bool,
    pub runtime_filter: ContainersRuntimeFilter,
    pub remove_confirm: Option<RemoveConfirmState>,
    pub inspect_search: TextEditState,
    pub inspect_search_focused: bool,
    pub port_forward_modal: Option<PortForwardModalState>,
}

/// RAII guard that aborts an in-flight Tokio task immediately when dropped.
struct AbortHandleGuard(tokio::task::AbortHandle);

impl Drop for AbortHandleGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// GPUI 0.3 [`UiPlugin`] companion to [`crate::ContainersPlugin`].
pub struct ContainersUiPlugin {
    shared: Arc<RwLock<ContainersSharedState>>,
    ui_state: ContainersUiState,
    window_sessions: Vec<WindowSessionEntry>,
    sidebar_presence: PresenceController,
    poll_task: Option<Task<()>>,
    stats_poll_task: Option<Task<()>>,
    stats_fetch_aborts: Vec<AbortHandleGuard>,
    ui_refresh_task: Option<Task<()>>,
    pending_refresh: Option<DiscoveryRefreshMode>,
    pending_ops: Vec<PendingBgOp>,
}

impl ContainersUiPlugin {
    pub fn new(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        let initially_open = shared.read().config.sidebar_open;
        Self {
            shared,
            ui_state: ContainersUiState::default(),
            window_sessions: Vec::new(),
            sidebar_presence: PresenceController::new(initially_open, &MotionPolicy::instant())
                .with_spring(SpringPreset::Smooth),
            poll_task: None,
            stats_poll_task: None,
            stats_fetch_aborts: Vec::new(),
            ui_refresh_task: None,
            pending_refresh: None,
            pending_ops: Vec::new(),
        }
    }

    pub fn ui_state(&self) -> &ContainersUiState {
        &self.ui_state
    }

    /// Stops any active live stats polling and immediately aborts in-flight stats fetches.
    pub fn stop_stats_polling(&mut self) {
        self.stats_poll_task = None;
        self.stats_fetch_aborts.clear();
        let _ = self.shared.write().close_stats_modal();
    }

    fn is_own_overlay(overlay: Option<&OverlayId>) -> bool {
        overlay.is_some_and(|id| {
            matches!(
                id.as_str(),
                OVERLAY_REMOVE_CONFIRM | OVERLAY_INSPECT | OVERLAY_STATS | OVERLAY_PORT_FORWARD
            )
        })
    }

    fn queue_refresh(&mut self, mode: DiscoveryRefreshMode) {
        self.pending_refresh = match (self.pending_refresh, mode) {
            (Some(DiscoveryRefreshMode::Interactive), _)
            | (_, DiscoveryRefreshMode::Interactive) => Some(DiscoveryRefreshMode::Interactive),
            _ => Some(DiscoveryRefreshMode::Background),
        };
    }

    fn find_matching_window_session(
        &self,
        spec: &ContainerTargetSpec,
    ) -> Option<WindowSessionEntry> {
        let matched_ids: Vec<SessionId> = {
            let st = self.shared.read();
            self.window_sessions
                .iter()
                .filter(|entry| {
                    st.open_sessions
                        .get(&entry.session_id)
                        .is_some_and(|existing| existing.matches_session(spec))
                })
                .map(|entry| entry.session_id)
                .collect()
        };
        if matched_ids.is_empty() {
            return None;
        }
        let state_rank = |state: &ConnectionState| match state {
            ConnectionState::Connecting
            | ConnectionState::Authenticating
            | ConnectionState::Connected
            | ConnectionState::Reconnecting { .. } => 0u8,
            ConnectionState::Disconnected { .. } => 1u8,
            ConnectionState::Failed { .. } => 2u8,
        };
        self.window_sessions
            .iter()
            .filter(|entry| matched_ids.contains(&entry.session_id))
            .min_by_key(|entry| (state_rank(&entry.connection_state), !entry.is_active))
            .cloned()
    }

    /// Pure message processor callable from both GPUI `handle_message` and headless unit tests.
    pub fn process_message(&mut self, msg: ContainersUiMsg) -> Vec<HostAction> {
        match msg {
            ContainersUiMsg::ToggleSidebar => {
                let (opening, cfg) = {
                    let mut st = self.shared.write();
                    st.config.sidebar_open = !st.config.sidebar_open;
                    st.bump_revision();
                    st.wake_poll_loop();
                    (st.config.sidebar_open, st.config.to_toml())
                };
                if opening {
                    self.queue_refresh(DiscoveryRefreshMode::Background);
                } else {
                    self.ui_state.search_focused = false;
                }
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::RefreshNow => {
                self.queue_refresh(DiscoveryRefreshMode::Interactive);
                self.shared.read().wake_poll_loop();
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SelectSource(source) => {
                {
                    let mut st = self.shared.write();
                    st.pinned_source = Some(source.clone());
                    st.active_source = source;
                    st.bump_revision();
                    st.wake_poll_loop();
                }
                self.queue_refresh(DiscoveryRefreshMode::Background);
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::FollowActiveSource => {
                {
                    let mut st = self.shared.write();
                    st.pinned_source = None;
                    st.bump_revision();
                    st.wake_poll_loop();
                }
                self.queue_refresh(DiscoveryRefreshMode::Background);
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetRuntimeFilter(filter) => {
                self.ui_state.runtime_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::FocusSearch(focused) => {
                self.ui_state.search_focused = focused;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetSearchSelection { anchor, cursor } => {
                self.ui_state.search.set_selection(anchor, cursor);
                self.ui_state.search_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ClearSearch => {
                self.ui_state.search.clear();
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SelectKubeContext(ctx_name) => {
                let cfg_to_save = {
                    let mut st = self.shared.write();
                    if let Some(remote_sid) = st.active_source.remote_session_id() {
                        let sel = st.remote_kube_selections.entry(remote_sid).or_default();
                        sel.selected_context = Some(ctx_name);
                        sel.selected_namespace = None;
                        st.bump_revision();
                        st.wake_poll_loop();
                        None
                    } else {
                        st.config.selected_kube_context = Some(ctx_name);
                        st.config.selected_kube_namespace = None;
                        st.bump_revision();
                        st.wake_poll_loop();
                        Some(st.config.to_toml())
                    }
                };
                self.queue_refresh(DiscoveryRefreshMode::Interactive);
                match cfg_to_save {
                    Some(cfg) => ACTIONS.save_config_and_notify(cfg),
                    None => vec![HostAction::NotifyPluginUi],
                }
            }
            ContainersUiMsg::SelectKubeNamespace(ns) => {
                let cfg_to_save = {
                    let mut st = self.shared.write();
                    if let Some(remote_sid) = st.active_source.remote_session_id() {
                        let sel = st.remote_kube_selections.entry(remote_sid).or_default();
                        sel.all_namespaces = false;
                        sel.selected_namespace = ns;
                        st.bump_revision();
                        st.wake_poll_loop();
                        None
                    } else {
                        st.config.all_namespaces = false;
                        st.config.selected_kube_namespace = ns;
                        st.bump_revision();
                        st.wake_poll_loop();
                        Some(st.config.to_toml())
                    }
                };
                self.queue_refresh(DiscoveryRefreshMode::Interactive);
                match cfg_to_save {
                    Some(cfg) => ACTIONS.save_config_and_notify(cfg),
                    None => vec![HostAction::NotifyPluginUi],
                }
            }
            ContainersUiMsg::ToggleAllNamespaces => {
                let cfg_to_save = {
                    let mut st = self.shared.write();
                    if let Some(remote_sid) = st.active_source.remote_session_id() {
                        let sel = st.remote_kube_selections.entry(remote_sid).or_default();
                        sel.all_namespaces = !sel.all_namespaces;
                        st.bump_revision();
                        st.wake_poll_loop();
                        None
                    } else {
                        st.config.all_namespaces = !st.config.all_namespaces;
                        st.bump_revision();
                        st.wake_poll_loop();
                        Some(st.config.to_toml())
                    }
                };
                self.queue_refresh(DiscoveryRefreshMode::Interactive);
                match cfg_to_save {
                    Some(cfg) => ACTIONS.save_config_and_notify(cfg),
                    None => vec![HostAction::NotifyPluginUi],
                }
            }
            ContainersUiMsg::SetDefaultShell(shell) => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.default_shell = shell;
                    st.config.normalize();
                    st.bump_revision();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::SetDefaultLogTail(lines) => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.default_log_tail = lines;
                    st.config.normalize();
                    st.bump_revision();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::ToggleLogTimestamps => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.log_timestamps = !st.config.log_timestamps;
                    st.bump_revision();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::SetAutoRefreshSecs(secs) => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.auto_refresh_secs = secs;
                    st.config.normalize();
                    st.bump_revision();
                    st.wake_poll_loop();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::ToggleShowStopped => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.show_stopped_containers = !st.config.show_stopped_containers;
                    st.bump_revision();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::ToggleRemoteDiscovery => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.remote_discovery_enabled = !st.config.remote_discovery_enabled;
                    if !st.config.remote_discovery_enabled {
                        st.active_source = DiscoverySource::Local;
                        if st
                            .pinned_source
                            .as_ref()
                            .is_some_and(DiscoverySource::is_remote)
                        {
                            st.pinned_source = None;
                        }
                    }
                    st.bump_revision();
                    st.wake_poll_loop();
                    st.config.to_toml()
                };
                self.queue_refresh(DiscoveryRefreshMode::Background);
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::ToggleFollowActiveRemote => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.config.follow_active_remote = !st.config.follow_active_remote;
                    if st.config.follow_active_remote {
                        st.pinned_source = None;
                    }
                    st.bump_revision();
                    st.config.to_toml()
                };
                ACTIONS.save_config_and_notify(cfg)
            }
            ContainersUiMsg::OpenOrFocusTarget(spec) => {
                if let Some(existing) = self.find_matching_window_session(&spec) {
                    let focus_action = match existing.pane_id {
                        Some(pane_id) => HostAction::FocusSession {
                            tab_id: existing.tab_id,
                            pane_id,
                        },
                        None => HostAction::SelectTab(existing.tab_id),
                    };
                    let should_reconnect = match &existing.connection_state {
                        ConnectionState::Failed { .. } => true,
                        ConnectionState::Disconnected { reason } => {
                            spec.mode() == ContainerSessionMode::Exec || reason.is_some()
                        }
                        _ => false,
                    };
                    if should_reconnect {
                        vec![
                            focus_action,
                            HostAction::ReconnectSession(existing.session_id),
                        ]
                    } else {
                        vec![focus_action]
                    }
                } else {
                    vec![HostAction::OpenTab(spec.to_session_target())]
                }
            }
            ContainersUiMsg::ExecuteAction {
                target,
                action,
                source,
            } => {
                // Destructive removals ALWAYS route through the confirm-before-remove modal.
                if action.is_destructive() {
                    self.stop_stats_polling();
                    self.ui_state.remove_confirm = Some(RemoveConfirmState::new(target, source));
                    return vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_REMOVE_CONFIRM)),
                        HostAction::NotifyPluginUi,
                    ];
                }
                let key = target.unique_key(&source);
                {
                    let mut st = self.shared.write();
                    if !st.in_flight_actions.insert(key) {
                        return Vec::new();
                    }
                    st.bump_revision();
                }
                self.pending_ops.push(PendingBgOp::LifecycleAction {
                    target,
                    action,
                    source,
                });
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::PromptRemove { target, source } => {
                self.stop_stats_polling();
                self.ui_state.remove_confirm = Some(RemoveConfirmState::new(target, source));
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_REMOVE_CONFIRM)),
                    HostAction::NotifyPluginUi,
                ]
            }
            ContainersUiMsg::ToggleRemoveForce => {
                if let Some(ref mut confirm) = self.ui_state.remove_confirm {
                    confirm.force = !confirm.force;
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ConfirmRemove => {
                let Some(confirm) = self.ui_state.remove_confirm.take() else {
                    return vec![HostAction::CloseOverlay];
                };
                let action = ContainerAction::Remove {
                    force: confirm.force,
                };
                let key = confirm.target.unique_key(&confirm.source);
                let inserted = {
                    let mut st = self.shared.write();
                    let inserted = st.in_flight_actions.insert(key);
                    if inserted {
                        st.bump_revision();
                    }
                    inserted
                };
                if !inserted {
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
                self.pending_ops.push(PendingBgOp::LifecycleAction {
                    target: confirm.target,
                    action,
                    source: confirm.source,
                });
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::CloseRemoveConfirm => {
                self.ui_state.remove_confirm = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::DismissFeedback => {
                let mut st = self.shared.write();
                st.action_feedback = None;
                st.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::OpenInspect { target, source } => {
                self.stop_stats_polling();
                self.ui_state.inspect_search.clear();
                self.ui_state.inspect_search_focused = true;
                let request_id = {
                    let mut st = self.shared.write();
                    let req = st.next_modal_seq();
                    st.inspect_modal = Some(InspectModalState::loading(
                        req,
                        target.clone(),
                        source.clone(),
                    ));
                    st.bump_revision();
                    req
                };
                self.pending_ops.push(PendingBgOp::FetchInspect {
                    request_id,
                    target,
                    source,
                });
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_INSPECT)),
                    HostAction::NotifyPluginUi,
                ]
            }
            ContainersUiMsg::RefreshInspect => {
                let maybe_req = {
                    let mut st = self.shared.write();
                    if let Some(cur) = st.inspect_modal.as_ref() {
                        let target = cur.target.clone();
                        let source = cur.source.clone();
                        let req = st.next_modal_seq();
                        if let Some(m) = st.inspect_modal.as_mut() {
                            m.request_id = req;
                            m.loading = true;
                            m.error = None;
                        }
                        st.bump_revision();
                        Some((req, target, source))
                    } else {
                        None
                    }
                };
                if let Some((request_id, target, source)) = maybe_req {
                    self.pending_ops.push(PendingBgOp::FetchInspect {
                        request_id,
                        target,
                        source,
                    });
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::CloseInspect => {
                self.ui_state.inspect_search.clear();
                self.ui_state.inspect_search_focused = false;
                let mut st = self.shared.write();
                st.inspect_modal = None;
                st.bump_revision();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::FocusInspectSearch(focused) => {
                self.ui_state.inspect_search_focused = focused;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetInspectSearchSelection { anchor, cursor } => {
                self.ui_state.inspect_search.set_selection(anchor, cursor);
                self.ui_state.inspect_search_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::ClearInspectSearch => {
                self.ui_state.inspect_search.clear();
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::CopyInspectJson => {
                let json = self
                    .shared
                    .read()
                    .inspect_modal
                    .as_ref()
                    .and_then(|m| m.document.as_ref())
                    .map(|d| d.pretty_json.clone());
                if let Some(text) = json {
                    {
                        let mut st = self.shared.write();
                        st.action_feedback = Some(ActionFeedback::success(localize(
                            ContainersKey::FeedbackCopiedInspectJson,
                        )));
                        st.bump_revision();
                    }
                    vec![HostAction::WriteClipboard(text), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            ContainersUiMsg::OpenStats { target, source } => {
                self.stop_stats_polling();
                let session_id = {
                    let mut st = self.shared.write();
                    let sid = st.next_modal_seq();
                    st.stats_modal =
                        Some(StatsModalState::open(sid, target.clone(), source.clone()));
                    st.bump_revision();
                    sid
                };
                self.pending_ops.push(PendingBgOp::StartStatsPolling {
                    session_id,
                    target,
                    source,
                });
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_STATS)),
                    HostAction::NotifyPluginUi,
                ]
            }
            ContainersUiMsg::RefreshStatsNow => {
                let maybe_active = self
                    .shared
                    .read()
                    .stats_modal
                    .as_ref()
                    .map(|m| (m.session_id, m.target.clone(), m.source.clone()));
                if let Some((session_id, target, source)) = maybe_active {
                    self.pending_ops.push(PendingBgOp::FetchStatsOnce {
                        session_id,
                        target,
                        source,
                    });
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::CloseStats => {
                self.stop_stats_polling();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::OpenPortsModal {
                target,
                source,
                published_ports,
            } => {
                self.stop_stats_polling();
                self.shared.write().port_forward_error = None;
                self.ui_state.port_forward_modal =
                    Some(PortForwardModalState::new(target, source, published_ports));
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_PORT_FORWARD)),
                    HostAction::NotifyPluginUi,
                ]
            }
            ContainersUiMsg::ClosePortForwardModal => {
                self.shared.write().port_forward_error = None;
                self.ui_state.port_forward_modal = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::FocusPortForwardField(field) => {
                if let Some(ref mut modal) = self.ui_state.port_forward_modal {
                    modal.focused_field = field;
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::SetPortForwardFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(ref mut modal) = self.ui_state.port_forward_modal {
                    modal.focused_field = field;
                    if let Some(edit) = modal.active_edit_mut() {
                        edit.set_selection(anchor, cursor);
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::StartKubePortForward => {
                let Some(ref mut modal) = self.ui_state.port_forward_modal else {
                    return Vec::new();
                };
                self.shared.write().port_forward_error = None;
                if modal.source.is_remote() {
                    modal.validation_error =
                        Some(localize(ContainersKey::PortForwardRemoteUnsupported));
                    return vec![HostAction::NotifyPluginUi];
                }
                let ManagedTarget::KubePod {
                    context,
                    namespace,
                    pod,
                } = modal.target.clone()
                else {
                    return Vec::new();
                };
                match modal.parse_ports() {
                    Ok((local_port, remote_port)) => {
                        modal.validation_error = None;
                        self.pending_ops.push(PendingBgOp::StartKubePortForward {
                            context,
                            namespace,
                            pod,
                            local_port,
                            remote_port,
                        });
                    }
                    Err(err_key) => {
                        modal.validation_error = Some(localize(err_key));
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::StopKubePortForward(id) => {
                let mut st = self.shared.write();
                if let Some(entry) = st.port_forwards.stop(id) {
                    st.action_feedback = Some(ActionFeedback::info(localize_fmt(
                        ContainersKey::feedback_forward_stopped(entry.pod.as_str()),
                    )));
                    st.bump_revision();
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::StopAllPortForwards => {
                let mut st = self.shared.write();
                let stopped = st.port_forwards.stop_all();
                if stopped > 0 {
                    st.action_feedback = Some(ActionFeedback::info(localize_fmt(
                        ContainersKey::feedback_forward_stopped_all(stopped),
                    )));
                    st.bump_revision();
                }
                vec![HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::CopyText { text, label } => {
                {
                    let mut st = self.shared.write();
                    st.action_feedback = Some(ActionFeedback::success(localize_fmt(
                        ContainersKey::feedback_copied(label.as_str()),
                    )));
                    st.bump_revision();
                }
                vec![HostAction::WriteClipboard(text), HostAction::NotifyPluginUi]
            }
            ContainersUiMsg::OpenExternalUrl(url) => match validate_browser_url(&url) {
                Ok(validated) => {
                    self.pending_ops
                        .push(PendingBgOp::OpenBrowserUrl(validated));
                    vec![HostAction::NotifyPluginUi]
                }
                Err(err) => {
                    let mut st = self.shared.write();
                    st.action_feedback = Some(ActionFeedback::error(localize_fmt(
                        ContainersKey::feedback_browser_failed(err.as_str()),
                    )));
                    st.bump_revision();
                    vec![HostAction::NotifyPluginUi]
                }
            },
        }
    }

    /// Pure lifecycle event processor callable from both GPUI `handle_event` and unit tests.
    pub fn process_host_event(
        &mut self,
        event: &HostEvent,
    ) -> (Vec<HostAction>, Option<DiscoverySource>) {
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                let _ = self.shared.write().record_open_session(*session_id, target);
            }
            HostEvent::TabOpened { tab_id, session_id } => {
                if !self
                    .window_sessions
                    .iter()
                    .any(|e| e.session_id == *session_id)
                {
                    self.window_sessions.push(WindowSessionEntry {
                        tab_id: *tab_id,
                        pane_id: None,
                        session_id: *session_id,
                        connection_state: ConnectionState::Connecting,
                        is_active: true,
                    });
                }
            }
            HostEvent::TabClosed { tab_id } => {
                self.window_sessions.retain(|e| e.tab_id != *tab_id);
            }
            HostEvent::SessionClosed { session_id } => {
                self.window_sessions.retain(|e| e.session_id != *session_id);
                if self.shared.write().remove_session(*session_id) {
                    return (vec![HostAction::NotifyPluginUi], None);
                }
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                for entry in &mut self.window_sessions {
                    if entry.session_id == *session_id {
                        entry.connection_state = state.clone();
                    }
                }
                match state {
                    ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. } => {
                        if self.shared.write().remove_remote_session(*session_id) {
                            return (vec![HostAction::NotifyPluginUi], None);
                        }
                    }
                    ConnectionState::Connected => {
                        let target_source = {
                            let st = self.shared.read();
                            if st.config.sidebar_open
                                && st.config.remote_discovery_enabled
                                && st.active_source.remote_session_id() == Some(*session_id)
                            {
                                Some(st.active_source.clone())
                            } else {
                                None
                            }
                        };
                        return (Vec::new(), target_source);
                    }
                    _ => {}
                }
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_)
                if self.ui_state.search_focused =>
            {
                self.ui_state.search_focused = false;
                return (vec![HostAction::NotifyPluginUi], None);
            }
            _ => {}
        }
        (Vec::new(), None)
    }

    fn sync_shared_view_state(&self, view: &WorkspaceRenderView<'_>) -> bool {
        let mut st = self.shared.write();
        st.sync_services(view.services);
        if let Some(sess) = view.active_session {
            let _ = st.record_open_session(sess.id, &sess.target);
        }
        let active = view.active_session.map(|sess| {
            (
                sess.id,
                &sess.target,
                matches!(sess.connection_state, ConnectionState::Connected),
                sess.title.as_str(),
            )
        });
        let candidates: Vec<RemoteSessionCandidate> = view
            .all_sessions
            .iter()
            .map(|sess| RemoteSessionCandidate {
                session_id: sess.session_id,
                is_local: sess.transport_id == pawsh_core::LOCAL_TRANSPORT_ID,
                connected: matches!(sess.connection_state, ConnectionState::Connected),
                label: sess.title.clone(),
                subtitle: (!sess.subtitle.trim().is_empty()).then(|| sess.subtitle.clone()),
            })
            .collect();
        st.sync_from_workspace_sessions(active, &candidates)
    }

    fn sync_view_state(&mut self, view: &WorkspaceRenderView<'_>) -> bool {
        self.window_sessions = view
            .all_sessions
            .iter()
            .map(|sess| WindowSessionEntry {
                tab_id: sess.tab_id,
                pane_id: Some(sess.pane_id),
                session_id: sess.session_id,
                connection_state: sess.connection_state.clone(),
                is_active: sess.is_active,
            })
            .collect();
        self.sync_shared_view_state(view)
    }

    fn ensure_ui_refresh_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.ui_refresh_task.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let notify = Arc::clone(&shared.read().ui_notify);
        self.ui_refresh_task = Some(spawn_notify_refresh_task(
            notify,
            move || {
                let st = shared.read();
                st.active.then_some(st.revision)
            },
            window,
            cx,
        ));
    }

    fn flush_pending_refresh(&mut self, window: &Window, cx: &mut App) {
        let Some(mode) = self.pending_refresh.take() else {
            return;
        };
        // Under GPUI `TestScheduler`, external OS discovery threads waking a GPUI task's
        // `Waker` via `oneshot::Sender::send` trip `TestScheduler::assert_correct_thread()`.
        if cx.is_test() {
            return;
        }
        let window_handle = window.window_handle();
        let shared = Arc::clone(&self.shared);
        let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
        spawn_background_discovery_with_mode(
            shared,
            mode,
            Some(Box::new(move |changed| {
                let _ = tx.send(changed);
            })),
        );
        cx.spawn(async move |cx| {
            let changed = cx.background_executor().spawn(rx).await.unwrap_or(false);
            if changed {
                let _ = window_handle.update(cx, |_, window, _| {
                    window.refresh();
                });
            }
        })
        .detach();
    }

    fn flush_pending_ops(&mut self, window: &Window, cx: &mut App) {
        let ops = std::mem::take(&mut self.pending_ops);
        if ops.is_empty() || cx.is_test() {
            return;
        }
        let window_handle = window.window_handle();

        for op in ops {
            match op {
                PendingBgOp::LifecycleAction {
                    target,
                    action,
                    source,
                } => {
                    let shared = Arc::clone(&self.shared);
                    let (handle, config, runner) = {
                        let st = shared.read();
                        (
                            st.tokio_handle(),
                            st.config.clone(),
                            st.remote_runner.clone(),
                        )
                    };
                    let key = target.unique_key(&source);
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    handle.spawn(async move {
                        let res = execute_lifecycle_action(
                            &target,
                            action,
                            &source,
                            &config,
                            runner.as_deref(),
                        )
                        .await;
                        let ok = res.ok;
                        let refresh_source = res.source.clone();
                        let should_refresh = {
                            let mut st = shared.write();
                            st.in_flight_actions.remove(&key);
                            if st.active {
                                st.action_feedback = Some(res.into_feedback());
                                st.bump_revision();
                                ok
                            } else {
                                false
                            }
                        };
                        if should_refresh {
                            spawn_background_discovery_for_source_with_mode(
                                Arc::clone(&shared),
                                refresh_source,
                                DiscoveryRefreshMode::Background,
                                None,
                            );
                        }
                        let _ = tx.send(());
                    });
                    cx.spawn(async move |cx| {
                        let _ = cx.background_executor().spawn(rx).await;
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
                PendingBgOp::FetchInspect {
                    request_id,
                    target,
                    source,
                } => {
                    let shared = Arc::clone(&self.shared);
                    let (handle, config, runner) = {
                        let st = shared.read();
                        (
                            st.tokio_handle(),
                            st.config.clone(),
                            st.remote_runner.clone(),
                        )
                    };
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    handle.spawn(async move {
                        let res = fetch_inspect(&target, &source, &config, runner.as_deref()).await;
                        {
                            let mut st = shared.write();
                            if st.active
                                && let Some(modal) = st.inspect_modal.as_mut()
                                && modal.request_id == request_id
                            {
                                modal.loading = false;
                                match res {
                                    Ok(doc) => {
                                        modal.document = Some(doc);
                                        modal.error = None;
                                    }
                                    Err(err) => {
                                        modal.error = Some(err);
                                    }
                                }
                                st.bump_revision();
                            }
                        }
                        let _ = tx.send(());
                    });
                    cx.spawn(async move |cx| {
                        let _ = cx.background_executor().spawn(rx).await;
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
                PendingBgOp::StartStatsPolling {
                    session_id,
                    target,
                    source,
                } => {
                    self.start_stats_poll_task(session_id, target, source, window, cx);
                }
                PendingBgOp::FetchStatsOnce {
                    session_id,
                    target,
                    source,
                } => {
                    self.stats_fetch_aborts.retain(|g| !g.0.is_finished());
                    let shared = Arc::clone(&self.shared);
                    let maybe_ctx = {
                        let st = shared.read();
                        st.stats_modal
                            .as_ref()
                            .filter(|m| m.session_id == session_id && !m.is_cancelled())
                            .map(|m| {
                                (
                                    st.tokio_handle(),
                                    st.config.clone(),
                                    st.remote_runner.clone(),
                                    Arc::clone(&m.cancel),
                                    Arc::clone(&m.cancel_notify),
                                )
                            })
                    };
                    let Some((handle, config, runner, cancel, cancel_notify)) = maybe_ctx else {
                        continue;
                    };
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    let join = handle.spawn(async move {
                        let Some(res) = fetch_stats_once_cancellable(
                            &target,
                            &source,
                            &config,
                            runner.as_deref(),
                            &cancel,
                            &cancel_notify,
                        )
                        .await
                        else {
                            return;
                        };
                        {
                            let mut st = shared.write();
                            if st.active
                                && let Some(modal) = st.stats_modal.as_mut()
                                && modal.session_id == session_id
                                && !modal.is_cancelled()
                            {
                                modal.loading = false;
                                match res {
                                    Ok(sample) => {
                                        modal.sample = Some(sample);
                                        modal.error = None;
                                    }
                                    Err(err) => {
                                        modal.error = Some(err);
                                    }
                                }
                                st.bump_revision();
                            }
                        }
                        let _ = tx.send(());
                    });
                    self.stats_fetch_aborts
                        .push(AbortHandleGuard(join.abort_handle()));
                    cx.spawn(async move |cx| {
                        if cx.background_executor().spawn(rx).await.is_ok() {
                            let _ = window_handle.update(cx, |_, window, _| {
                                window.refresh();
                            });
                        }
                    })
                    .detach();
                }
                PendingBgOp::StartKubePortForward {
                    context,
                    namespace,
                    pod,
                    local_port,
                    remote_port,
                } => {
                    let shared = Arc::clone(&self.shared);
                    let (handle, config, pf_mgr) = {
                        let st = shared.read();
                        (
                            st.tokio_handle(),
                            st.config.clone(),
                            Arc::clone(&st.port_forwards),
                        )
                    };
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    let spawn_handle = handle.clone();
                    handle.spawn(async move {
                        let shared_cb = Arc::clone(&shared);
                        let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                            shared_cb.write().bump_revision();
                        });
                        let req = PortForwardRequest {
                            context,
                            namespace,
                            pod,
                            local_port,
                            remote_port,
                            local_address: "127.0.0.1".to_string(),
                        };
                        let pf_mgr_bg = Arc::clone(&pf_mgr);
                        crate::cli_env::ensure_local_env_hydrated().await;
                        let spawn_res = tokio::task::spawn_blocking(move || {
                            pf_mgr_bg.start_kubectl_forward(&spawn_handle, &config, req, &on_change)
                        })
                        .await
                        .map_err(|err| format!("port-forward worker failed: {err}"))
                        .and_then(|res| res);

                        {
                            let mut st = shared.write();
                            if st.active {
                                match spawn_res {
                                    Ok(entry) => {
                                        st.port_forward_error = None;
                                        st.action_feedback = Some(ActionFeedback::info(
                                            localize_fmt(ContainersKey::feedback_forward_started(
                                                entry.effective_local_port(),
                                                entry.remote_port,
                                            )),
                                        ));
                                        st.bump_revision();
                                    }
                                    Err(err) => {
                                        st.port_forward_error = Some(err.clone());
                                        st.action_feedback = Some(ActionFeedback::error(
                                            localize_fmt(ContainersKey::feedback_forward_failed(
                                                err.as_str(),
                                            )),
                                        ));
                                        st.bump_revision();
                                    }
                                }
                            } else if let Ok(entry) = spawn_res {
                                // Plugin was deactivated while starting: terminate immediately so
                                // no orphan tunnel survives deactivation and no stale banner lingers.
                                let _ = pf_mgr.stop(entry.id);
                            }
                        }
                        let _ = tx.send(());
                    });
                    cx.spawn(async move |cx| {
                        let _ = cx.background_executor().spawn(rx).await;
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
                PendingBgOp::OpenBrowserUrl(url) => {
                    let shared = Arc::clone(&self.shared);
                    let handle = shared.read().tokio_handle();
                    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                    handle.spawn_blocking(move || {
                        if let Err(err) = open_url_in_browser(&url) {
                            let mut st = shared.write();
                            if st.active {
                                st.action_feedback = Some(ActionFeedback::error(localize_fmt(
                                    ContainersKey::feedback_browser_failed(err.as_str()),
                                )));
                                st.bump_revision();
                            }
                        }
                        let _ = tx.send(());
                    });
                    cx.spawn(async move |cx| {
                        let _ = cx.background_executor().spawn(rx).await;
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn start_stats_poll_task(
        &mut self,
        session_id: u64,
        target: ManagedTarget,
        source: DiscoverySource,
        window: &Window,
        cx: &mut App,
    ) {
        self.stats_poll_task = None;
        if cx.is_test() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let window_handle = window.window_handle();
        let bg = cx.background_executor().clone();

        self.stats_poll_task = Some(cx.spawn(async move |cx| {
            loop {
                let directive = {
                    let st = shared.read();
                    next_stats_poll_directive(st.active, st.stats_modal.as_ref(), session_id)
                };
                let StatsPollDirective::Poll(delay) = directive else {
                    break;
                };

                let maybe_ctx = {
                    let st = shared.read();
                    st.stats_modal
                        .as_ref()
                        .filter(|m| m.session_id == session_id && !m.is_cancelled())
                        .map(|m| {
                            (
                                st.tokio_handle(),
                                st.config.clone(),
                                st.remote_runner.clone(),
                                Arc::clone(&m.cancel),
                                Arc::clone(&m.cancel_notify),
                            )
                        })
                };
                let Some((handle, config, runner, cancel, cancel_notify)) = maybe_ctx else {
                    break;
                };
                let target_clone = target.clone();
                let source_clone = source.clone();
                let (tx, rx) = tokio::sync::oneshot::channel();
                let join = handle.spawn(async move {
                    if let Some(res) = fetch_stats_once_cancellable(
                        &target_clone,
                        &source_clone,
                        &config,
                        runner.as_deref(),
                        &cancel,
                        &cancel_notify,
                    )
                    .await
                    {
                        let _ = tx.send(res);
                    }
                });
                let _abort_in_flight = AbortHandleGuard(join.abort_handle());

                let Ok(res) = bg.spawn(rx).await else {
                    break;
                };

                let should_continue = {
                    let mut st = shared.write();
                    if next_stats_poll_directive(st.active, st.stats_modal.as_ref(), session_id)
                        == StatsPollDirective::Stop
                    {
                        false
                    } else if let Some(modal) = st.stats_modal.as_mut() {
                        modal.loading = false;
                        match res {
                            Ok(sample) => {
                                modal.sample = Some(sample);
                                modal.error = None;
                            }
                            Err(err) => {
                                modal.error = Some(err);
                            }
                        }
                        st.bump_revision();
                        true
                    } else {
                        false
                    }
                };
                if !should_continue {
                    break;
                }
                if window_handle
                    .update(cx, |_, window, _| {
                        window.refresh();
                    })
                    .is_err()
                {
                    break;
                }

                bg.timer(delay).await;
            }
        }));
    }

    fn ensure_poll_task(&mut self, window: &Window, cx: &mut App) {
        if self.poll_task.is_some() || cx.is_test() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let poll_notify = Arc::clone(&shared.read().poll_notify);
        let window_handle = window.window_handle();
        let bg = cx.background_executor().clone();
        self.poll_task = Some(cx.spawn(async move |cx| {
            loop {
                let mut wake = std::pin::pin!(poll_notify.notified());
                wake.as_mut().enable();

                match next_poll_directive(&shared) {
                    PollDirective::Stop => break,
                    PollDirective::Park => {
                        // Sidebar is closed or auto-refresh is Manual (0): park with zero
                        // periodic timers until woken by sidebar open, interval change,
                        // manual refresh, or deactivation.
                        wake.await;
                        continue;
                    }
                    PollDirective::Sleep(delay) => {
                        if wait_for_timer_or_notify(wake, bg.timer(delay)).await
                            == PollWaitOutcome::Woken
                        {
                            continue;
                        }
                    }
                }

                let should_poll = {
                    let st = shared.read();
                    st.active
                        && st.config.sidebar_open
                        && st.config.auto_refresh_secs > 0
                        && !st.is_active_source_refreshing()
                };
                if !should_poll {
                    continue;
                }

                let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
                spawn_background_discovery_with_mode(
                    Arc::clone(&shared),
                    DiscoveryRefreshMode::Background,
                    Some(Box::new(move |changed| {
                        let _ = tx.send(changed);
                    })),
                );
                let changed = bg.spawn(rx).await.unwrap_or(false);
                if changed
                    && window_handle
                        .update(cx, |_, window, _| {
                            window.refresh();
                        })
                        .is_err()
                {
                    break;
                }
            }
        }));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PollDirective {
    Stop,
    Park,
    Sleep(Duration),
}

fn next_poll_directive(shared: &RwLock<ContainersSharedState>) -> PollDirective {
    let st = shared.read();
    if !st.active {
        return PollDirective::Stop;
    }
    if !st.config.sidebar_open || st.config.auto_refresh_secs == 0 {
        return PollDirective::Park;
    }
    PollDirective::Sleep(Duration::from_secs(st.config.auto_refresh_secs.max(3)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PollWaitOutcome {
    Woken,
    Elapsed,
}

async fn wait_for_timer_or_notify<W, T>(wake: W, timer: T) -> PollWaitOutcome
where
    W: Future<Output = ()>,
    T: Future<Output = ()>,
{
    let mut wake = std::pin::pin!(wake);
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if wake.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(PollWaitOutcome::Woken);
        }
        if timer.as_mut().poll(cx).is_ready() {
            return std::task::Poll::Ready(PollWaitOutcome::Elapsed);
        }
        std::task::Poll::Pending
    })
    .await
}

impl UiPlugin for ContainersUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        containers_capabilities()
    }

    fn priority(&self) -> i32 {
        120
    }

    fn on_activate(
        &mut self,
        _config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_ui_refresh_task(window, cx);
        self.ensure_poll_task(window, cx);
        self.queue_refresh(DiscoveryRefreshMode::Background);
        self.flush_pending_refresh(window, cx);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let had_modal = self.ui_state.remove_confirm.is_some()
            || self.ui_state.port_forward_modal.is_some()
            || self.shared.read().inspect_modal.is_some()
            || self.shared.read().stats_modal.is_some();
        self.poll_task = None;
        self.stats_poll_task = None;
        self.stats_fetch_aborts.clear();
        self.ui_refresh_task = None;
        self.pending_ops.clear();
        self.ui_state.search_focused = false;
        self.ui_state.remove_confirm = None;
        self.ui_state.inspect_search.clear();
        self.ui_state.inspect_search_focused = false;
        self.ui_state.port_forward_modal = None;
        {
            let mut st = self.shared.write();
            st.stop_all_background_work();
            st.wake_poll_loop();
        }
        if had_modal {
            vec![HostAction::CloseOverlay]
        } else {
            Vec::new()
        }
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_STATE_CHANGED
            | HookFlags::ON_TAB_LIFECYCLE
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if Self::is_own_overlay(view.active_overlay) {
            return true;
        }
        self.ui_state.search_focused
            && self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let (actions, refresh_source) = self.process_host_event(event);
        if let Some(source) = refresh_source {
            spawn_background_discovery_for_source_with_mode(
                Arc::clone(&self.shared),
                source,
                DiscoveryRefreshMode::Background,
                None,
            );
            self.ensure_ui_refresh_task(window, cx);
        } else if matches!(
            event,
            HostEvent::SessionStateChanged {
                state: ConnectionState::Connected,
                ..
            }
        ) {
            self.ensure_ui_refresh_task(window, cx);
        }
        actions
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<ContainersUiMsg>() else {
            return Vec::new();
        };
        let actions = self.process_message(*msg);
        self.ensure_ui_refresh_task(window, cx);
        self.ensure_poll_task(window, cx);
        self.flush_pending_refresh(window, cx);
        self.flush_pending_ops(window, cx);
        actions
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let _ = self.sync_view_state(view);
        let actions = match command_id.as_str() {
            CMD_TOGGLE_SIDEBAR => self.process_message(ContainersUiMsg::ToggleSidebar),
            CMD_REFRESH => self.process_message(ContainersUiMsg::RefreshNow),
            _ => Vec::new(),
        };
        self.ensure_ui_refresh_task(window, cx);
        self.ensure_poll_task(window, cx);
        self.flush_pending_refresh(window, cx);
        self.flush_pending_ops(window, cx);
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if let Some(overlay_id) = view.active_overlay {
            match overlay_id.as_str() {
                OVERLAY_REMOVE_CONFIRM => {
                    let msg = self
                        .ui_state
                        .remove_confirm
                        .as_mut()
                        .and_then(|st| handle_remove_confirm_key_down(keystroke, st));
                    let actions = match msg {
                        Some(m) => {
                            let acts = self.process_message(m);
                            self.flush_pending_ops(window, cx);
                            acts
                        }
                        None => vec![HostAction::NotifyPluginUi],
                    };
                    return Some(actions);
                }
                OVERLAY_INSPECT => {
                    if is_escape_key(keystroke) {
                        return Some(self.process_message(ContainersUiMsg::CloseInspect));
                    }
                    if self.ui_state.inspect_search_focused {
                        match self
                            .ui_state
                            .inspect_search
                            .handle_keystroke(keystroke, cx, false)
                        {
                            TextEditOutcome::Ignored => {}
                            TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged => {
                                return Some(vec![HostAction::NotifyPluginUi]);
                            }
                        }
                    }
                    return Some(Vec::new());
                }
                OVERLAY_STATS => {
                    if is_escape_key(keystroke) {
                        return Some(self.process_message(ContainersUiMsg::CloseStats));
                    }
                    return Some(Vec::new());
                }
                OVERLAY_PORT_FORWARD => {
                    if is_escape_key(keystroke) {
                        return Some(self.process_message(ContainersUiMsg::ClosePortForwardModal));
                    }
                    let mods = keystroke.modifiers;
                    let has_shortcut_mod =
                        mods.control || mods.alt || mods.platform || mods.function;
                    if let Some(ref mut modal) = self.ui_state.port_forward_modal
                        && modal.target.is_kube_pod()
                        && !modal.source.is_remote()
                    {
                        if keystroke.key == "tab" && !has_shortcut_mod {
                            modal.focused_field = match modal.focused_field {
                                PortForwardField::LocalPort => PortForwardField::RemotePort,
                                PortForwardField::RemotePort | PortForwardField::None => {
                                    PortForwardField::LocalPort
                                }
                            };
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                        if keystroke.key == "enter" && !has_shortcut_mod && !mods.shift {
                            let acts = self.process_message(ContainersUiMsg::StartKubePortForward);
                            self.flush_pending_ops(window, cx);
                            return Some(acts);
                        }
                        if let Some(edit) = modal.active_edit_mut() {
                            match edit.handle_keystroke_with_filter(keystroke, cx, false, |ch| {
                                ch.is_ascii_digit()
                            }) {
                                TextEditOutcome::Ignored => {}
                                TextEditOutcome::SelectionChanged
                                | TextEditOutcome::TextChanged => {
                                    modal.validation_error = None;
                                    self.shared.write().port_forward_error = None;
                                    return Some(vec![HostAction::NotifyPluginUi]);
                                }
                            }
                        }
                    }
                    return Some(Vec::new());
                }
                _ => {}
            }
        }

        if !self.wants_input(view) {
            return None;
        }
        if is_escape_key(keystroke) {
            if self.ui_state.search.text().is_empty() {
                self.ui_state.search_focused = false;
            } else {
                self.ui_state.search.clear();
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        match self.ui_state.search.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::Ignored => None,
            TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged => {
                Some(vec![HostAction::NotifyPluginUi])
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if let Some(overlay_id) = view.active_overlay {
            match overlay_id.as_str() {
                OVERLAY_INSPECT if self.ui_state.inspect_search_focused => {
                    return Some(FormKeyDispatch::handle_copy(
                        &self.ui_state.inspect_search,
                        false,
                    ));
                }
                OVERLAY_PORT_FORWARD => {
                    if let Some(edit) = self
                        .ui_state
                        .port_forward_modal
                        .as_ref()
                        .and_then(PortForwardModalState::active_edit)
                    {
                        return Some(FormKeyDispatch::handle_copy(edit, false));
                    }
                }
                _ => {}
            }
        }
        if !self.wants_input(view) {
            return None;
        }
        Some(FormKeyDispatch::handle_copy(&self.ui_state.search, false))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if let Some(overlay_id) = view.active_overlay {
            match overlay_id.as_str() {
                OVERLAY_INSPECT if self.ui_state.inspect_search_focused => {
                    FormKeyDispatch::handle_paste(&mut self.ui_state.inspect_search, text);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                OVERLAY_PORT_FORWARD => {
                    if let Some(ref mut modal) = self.ui_state.port_forward_modal
                        && let Some(edit) = modal.active_edit_mut()
                    {
                        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                        if !digits.is_empty() {
                            FormKeyDispatch::handle_paste(edit, &digits);
                            modal.validation_error = None;
                            self.shared.write().port_forward_error = None;
                        }
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
                _ => {}
            }
        }
        if !self.wants_input(view) {
            return None;
        }
        FormKeyDispatch::handle_paste(&mut self.ui_state.search, text);
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.containers.sidebar".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Left,
            label: ContainersKey::SidebarTitle.key().to_string(),
            icon_path: Some(IconName::Container.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Left {
            return Vec::new();
        }
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let open = self.shared.read().config.sidebar_open;
        let btn_box = view.chrome_metrics().titlebar_btn_box;
        let toggle_sink = Rc::clone(sink);

        let button = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("containers-titlebar-toggle", IconName::Container, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(open)
                    .tooltip_with_shortcut(
                        view.msg(ContainersKey::TooltipToggleSidebar),
                        if cfg!(target_os = "macos") {
                            "⌘⌥D"
                        } else {
                            "Ctrl+Alt+D"
                        },
                    )
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(ACTIONS.message(ContainersUiMsg::ToggleSidebar), window, cx);
                    }),
            )
            .into_any_element();

        vec![button]
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        // If another overlay replaced our Stats modal, stop stats polling immediately.
        if (self.stats_poll_task.is_some() || self.shared.read().stats_modal.is_some())
            && view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_STATS)
        {
            self.stop_stats_polling();
        }

        let target_open = self.shared.read().config.sidebar_open;
        self.sidebar_presence.sync_policy(view.motion);
        if self.sidebar_presence.target_open() != target_open {
            self.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.sidebar_presence.is_visible() {
            return None;
        }

        let needs_refresh = self.sync_view_state(view);
        if needs_refresh {
            spawn_background_discovery_with_mode(
                Arc::clone(&self.shared),
                DiscoveryRefreshMode::Background,
                None,
            );
        }

        let (
            config,
            snapshot,
            active_source,
            pinned_source,
            available_remotes,
            kube_selection,
            open_sessions,
            feedback,
            in_flight_actions,
            port_forwards,
        ) = {
            let st = self.shared.read();
            (
                st.config.clone(),
                st.active_snapshot(),
                st.active_source.clone(),
                st.pinned_source.clone(),
                st.available_remote_sessions.clone(),
                st.active_kube_selection(),
                st.open_sessions.clone(),
                st.action_feedback.clone(),
                st.in_flight_actions.clone(),
                st.port_forwards.list(),
            )
        };
        let action_ctx = SidebarActionContext {
            feedback: feedback.as_ref(),
            in_flight_actions: &in_flight_actions,
            port_forwards: &port_forwards,
        };
        let target_width = view
            .viewport_metrics()
            .clamp_drawer_width_rems(config.sidebar_width.clamp(220.0, 420.0), 0.42, 220.0)
            .0
            * BASE_UI_REM_PX;
        let panel = render_containers_sidebar(
            &config,
            &snapshot,
            &active_source,
            pinned_source.as_ref(),
            &available_remotes,
            &kube_selection,
            &open_sessions,
            &action_ctx,
            &self.ui_state,
            view,
            sink,
        );

        let is_animating = self.sidebar_presence.is_animating();
        let progress = self.sidebar_presence.clamped_value();
        let motion = view.effective_motion();
        let mut drawer_theme = view.theme.components;
        drawer_theme.surface = view.theme.sidebar_bg;
        let element = DrawerContainer::new(DrawerDock::Left, target_width, progress, &drawer_theme)
            .motion(motion)
            .child(panel)
            .into_any_element();

        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        match overlay_id.as_str() {
            OVERLAY_REMOVE_CONFIRM => self
                .ui_state
                .remove_confirm
                .as_ref()
                .map(|st| render_remove_confirm_modal(st, view, sink)),
            OVERLAY_INSPECT => self.shared.read().inspect_modal.as_ref().map(|st| {
                render_inspect_modal(
                    st,
                    &self.ui_state.inspect_search,
                    self.ui_state.inspect_search_focused,
                    view,
                    sink,
                )
            }),
            OVERLAY_STATS => self
                .shared
                .read()
                .stats_modal
                .as_ref()
                .map(|st| render_stats_modal(st, view, sink)),
            OVERLAY_PORT_FORWARD => self.ui_state.port_forward_modal.as_ref().map(|st| {
                let (tunnels, async_err) = {
                    let guard = self.shared.read();
                    (guard.port_forwards.list(), guard.port_forward_error.clone())
                };
                if st.validation_error.is_none()
                    && let Some(err) = async_err
                {
                    let mut merged = st.clone();
                    merged.validation_error = Some(err);
                    render_port_forward_modal(&merged, &tunnels, view, sink)
                } else {
                    render_port_forward_modal(st, &tunnels, view, sink)
                }
            }),
            _ => None,
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_CONTAINERS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: ContainersKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Container.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_CONTAINERS, ContainersKey::SettingsSecRuntimes.key())
                .with_keywords([
                    "docker",
                    "podman",
                    "nerdctl",
                    "kubernetes",
                    "kubectl",
                    "lima",
                    "wsl",
                ]),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsDefaultShellTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecExec.key()),
            SettingsSearchItem::new(TAB_CONTAINERS, ContainersKey::SettingsLogTailTitle.key())
                .with_section(ContainersKey::SettingsSecExec.key()),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsLogTimestampsTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecExec.key()),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsAutoRefreshTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecDiscovery.key()),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsShowStoppedTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecDiscovery.key()),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsAllNamespacesTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecDiscovery.key()),
            SettingsSearchItem::new(
                TAB_CONTAINERS,
                ContainersKey::SettingsRemoteDiscoveryTitle.key(),
            )
            .with_section(ContainersKey::SettingsSecDiscovery.key())
            .with_keyword(ContainersKey::SettingsFollowRemoteTitle.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CONTAINERS {
            return None;
        }
        let _ = self.sync_shared_view_state(view);
        let (config, snapshot, active_source) = {
            let st = self.shared.read();
            (
                st.config.clone(),
                st.active_snapshot(),
                st.active_source.clone(),
            )
        };
        Some(render_containers_settings_tab(
            &config,
            &snapshot,
            &active_source,
            view,
            sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_plugin_processes_sidebar_filter_and_config_messages() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));

        assert!(!shared.read().config.sidebar_open);
        let actions = ui.process_message(ContainersUiMsg::ToggleSidebar);
        assert!(shared.read().config.sidebar_open);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        ui.process_message(ContainersUiMsg::SetRuntimeFilter(
            ContainersRuntimeFilter::Kubernetes,
        ));
        assert_eq!(
            ui.ui_state().runtime_filter,
            ContainersRuntimeFilter::Kubernetes
        );

        ui.process_message(ContainersUiMsg::SelectKubeContext("prod-eks".to_string()));
        assert_eq!(
            shared.read().config.selected_kube_context.as_deref(),
            Some("prod-eks")
        );

        ui.process_message(ContainersUiMsg::ToggleAllNamespaces);
        assert!(shared.read().config.all_namespaces);

        ui.process_message(ContainersUiMsg::SelectKubeNamespace(Some(
            "core".to_string(),
        )));
        assert!(!shared.read().config.all_namespaces);
        assert_eq!(
            shared.read().config.selected_kube_namespace.as_deref(),
            Some("core")
        );

        ui.process_message(ContainersUiMsg::SetAutoRefreshSecs(30));
        assert_eq!(shared.read().config.auto_refresh_secs, 30);

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_CONTAINERS);
        assert_eq!(tabs[0].label, "containers.settings.tab_label");
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_TAB_LIFECYCLE
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
        );
    }

    #[tokio::test]
    async fn poll_directive_parks_when_closed_or_manual_and_wakes_immediately() {
        let shared = Arc::new(RwLock::new(ContainersSharedState {
            active: true,
            ..Default::default()
        }));
        let notify = Arc::clone(&shared.read().poll_notify);

        // Closed sidebar parks with zero periodic timer.
        assert_eq!(next_poll_directive(&shared), PollDirective::Park);

        // Opening sidebar enables periodic interval and wakes any parked waiter.
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));
        let mut wake = std::pin::pin!(notify.notified());
        wake.as_mut().enable();
        ui.process_message(ContainersUiMsg::ToggleSidebar);
        assert_eq!(
            next_poll_directive(&shared),
            PollDirective::Sleep(Duration::from_secs(15))
        );
        assert_eq!(
            wait_for_timer_or_notify(wake, tokio::time::sleep(Duration::from_secs(60))).await,
            PollWaitOutcome::Woken
        );

        // Switching to Manual (0) parks again and wakes immediately.
        let mut wake2 = std::pin::pin!(notify.notified());
        wake2.as_mut().enable();
        ui.process_message(ContainersUiMsg::SetAutoRefreshSecs(0));
        assert_eq!(next_poll_directive(&shared), PollDirective::Park);
        assert_eq!(
            wait_for_timer_or_notify(wake2, tokio::time::sleep(Duration::from_secs(60))).await,
            PollWaitOutcome::Woken
        );

        // Deactivation stops the poll loop.
        shared.write().active = false;
        assert_eq!(next_poll_directive(&shared), PollDirective::Stop);
    }

    #[test]
    fn wants_input_is_false_until_sidebar_visible_and_search_focused() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        shared.write().config.sidebar_open = true;
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = MotionPolicy::instant();

        let make_view = |settings_open: bool| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let view = make_view(false);
        // Sidebar visible, search not focused -> false
        assert!(!ui.wants_input(&view));

        // Search focused -> true
        ui.process_message(ContainersUiMsg::FocusSearch(true));
        assert!(ui.wants_input(&view));

        // Settings open -> false
        let settings_view = make_view(true);
        assert!(!ui.wants_input(&settings_view));

        // Closing sidebar unfocuses search -> false
        ui.process_message(ContainersUiMsg::ToggleSidebar);
        assert!(!ui.wants_input(&view));
    }

    #[test]
    fn ui_plugin_isolates_remote_kube_selection_and_source_toggles() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));
        let remote_sid = SessionId::new();
        let remote_src = DiscoverySource::Remote(crate::model::RemoteSessionRef {
            session_id: remote_sid,
            label: "staging".to_string(),
            subtitle: None,
        });

        ui.process_message(ContainersUiMsg::SelectSource(remote_src.clone()));
        assert_eq!(shared.read().active_source, remote_src);
        assert_eq!(shared.read().pinned_source.as_ref(), Some(&remote_src));

        // Remote kube changes stay ephemeral and do NOT overwrite persisted local config.
        let ctx_actions =
            ui.process_message(ContainersUiMsg::SelectKubeContext("stg-ctx".to_string()));
        assert!(
            !ctx_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        let ns_actions = ui.process_message(ContainersUiMsg::SelectKubeNamespace(Some(
            "apps".to_string(),
        )));
        assert!(
            !ns_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        let all_actions = ui.process_message(ContainersUiMsg::ToggleAllNamespaces);
        assert!(
            !all_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(shared.read().config.selected_kube_context.is_none());
        assert_eq!(
            shared.read().active_kube_selection(),
            (Some("stg-ctx".to_string()), Some("apps".to_string()), true)
        );

        ui.process_message(ContainersUiMsg::ToggleRemoteDiscovery);
        assert!(!shared.read().config.remote_discovery_enabled);
        assert_eq!(shared.read().active_source, DiscoverySource::Local);
        assert!(shared.read().pinned_source.is_none());

        ui.process_message(ContainersUiMsg::ToggleFollowActiveRemote);
        assert!(!shared.read().config.follow_active_remote);
        ui.process_message(ContainersUiMsg::ToggleFollowActiveRemote);
        assert!(shared.read().config.follow_active_remote);
        assert!(shared.read().pinned_source.is_none());
    }

    #[test]
    fn open_or_focus_target_reuses_existing_sessions_and_reconnects_when_needed() {
        use crate::model::{ContainerRuntime, ContainerTargetSpec, RemoteSessionRef};
        use pawsh_ui::ActiveSessionSummary;

        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));
        let remote_sid = SessionId::new();
        let remote = RemoteSessionRef {
            session_id: remote_sid,
            label: "vps".to_string(),
            subtitle: None,
        };
        let make_spec = |mode| ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "d65a83cb975200001111".to_string(),
            container_name: "brave_ramanujan".to_string(),
            mode,
            shell: Some("/bin/bash".to_string()),
            fallback_shell: Some("/bin/sh".to_string()),
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: Some(remote.session_id),
            remote_label: Some(remote.label.clone()),
        };

        let exec_spec = make_spec(ContainerSessionMode::Exec);
        let logs_spec = make_spec(ContainerSessionMode::Logs);

        // 1. First click emits OpenTab.
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(exec_spec.clone()));
        assert!(matches!(actions.as_slice(), [HostAction::OpenTab(_)]));

        // 2. Immediately after SessionOpened + TabOpened (before render_sidebar), repeated click
        //    emits SelectTab instead of creating a duplicate tab.
        let exec_tab = TabId::new();
        let exec_sess = SessionId::new();
        let _ = ui.process_host_event(&HostEvent::SessionOpened {
            session_id: exec_sess,
            target: exec_spec.to_session_target(),
        });
        let _ = ui.process_host_event(&HostEvent::TabOpened {
            tab_id: exec_tab,
            session_id: exec_sess,
        });

        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(exec_spec.clone()));
        assert!(matches!(
            actions.as_slice(),
            [HostAction::SelectTab(tid)] if *tid == exec_tab
        ));

        // Logs mode still opens its own separate tab.
        let logs_actions =
            ui.process_message(ContainersUiMsg::OpenOrFocusTarget(logs_spec.clone()));
        assert!(matches!(logs_actions.as_slice(), [HostAction::OpenTab(_)]));

        let logs_tab = TabId::new();
        let logs_sess = SessionId::new();
        let _ = ui.process_host_event(&HostEvent::SessionOpened {
            session_id: logs_sess,
            target: logs_spec.to_session_target(),
        });
        let _ = ui.process_host_event(&HostEvent::TabOpened {
            tab_id: logs_tab,
            session_id: logs_sess,
        });

        // 3. After sync_view_state populates pane_id, clicks emit FocusSession { tab_id, pane_id }.
        let exec_pane = PaneId::new();
        let logs_pane = PaneId::new();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = MotionPolicy::instant();
        let sessions = vec![
            ActiveSessionSummary {
                tab_id: exec_tab,
                pane_id: exec_pane,
                session_id: exec_sess,
                transport_id: "docker".to_string(),
                icon_path: None,
                title: "brave_ramanujan @ vps".to_string(),
                subtitle: String::new(),
                connection_state: ConnectionState::Connected,
                is_active: false,
            },
            ActiveSessionSummary {
                tab_id: logs_tab,
                pane_id: logs_pane,
                session_id: logs_sess,
                transport_id: "docker".to_string(),
                icon_path: None,
                title: "brave_ramanujan (logs) @ vps".to_string(),
                subtitle: String::new(),
                connection_state: ConnectionState::Disconnected { reason: None },
                is_active: false,
            },
        ];
        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: exec_tab,
            active_pane: Some(exec_pane),
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &sessions,
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let _ = ui.sync_view_state(&view);

        // Connected Exec -> FocusSession only.
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(exec_spec.clone()));
        assert!(matches!(
            actions.as_slice(),
            [HostAction::FocusSession { tab_id, pane_id }]
                if *tab_id == exec_tab && *pane_id == exec_pane
        ));

        // Cleanly exited Logs -> FocusSession only (do not re-run logs unexpectedly).
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(logs_spec.clone()));
        assert!(matches!(
            actions.as_slice(),
            [HostAction::FocusSession { tab_id, pane_id }]
                if *tab_id == logs_tab && *pane_id == logs_pane
        ));

        // Disconnected Exec -> FocusSession + ReconnectSession.
        let _ = ui.process_host_event(&HostEvent::SessionStateChanged {
            session_id: exec_sess,
            state: ConnectionState::Disconnected { reason: None },
        });
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(exec_spec.clone()));
        assert!(matches!(
            actions.as_slice(),
            [
                HostAction::FocusSession { tab_id, pane_id },
                HostAction::ReconnectSession(sid)
            ] if *tab_id == exec_tab && *pane_id == exec_pane && *sid == exec_sess
        ));

        // Failed Logs -> FocusSession + ReconnectSession.
        let _ = ui.process_host_event(&HostEvent::SessionStateChanged {
            session_id: logs_sess,
            state: ConnectionState::Failed {
                error: "channel limit".to_string(),
            },
        });
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(logs_spec));
        assert!(matches!(
            actions.as_slice(),
            [
                HostAction::FocusSession { tab_id, pane_id },
                HostAction::ReconnectSession(sid)
            ] if *tab_id == logs_tab && *pane_id == logs_pane && *sid == logs_sess
        ));

        // 4. Closing Exec session allows opening a new tab on next click.
        let _ = ui.process_host_event(&HostEvent::SessionClosed {
            session_id: exec_sess,
        });
        let actions = ui.process_message(ContainersUiMsg::OpenOrFocusTarget(exec_spec));
        assert!(matches!(actions.as_slice(), [HostAction::OpenTab(_)]));
    }

    #[tokio::test]
    async fn background_refresh_on_unchanged_snapshot_does_not_flicker_or_bump_revision() {
        let shared = Arc::new(RwLock::new(ContainersSharedState {
            active: true,
            ..Default::default()
        }));
        {
            let mut st = shared.write();
            st.set_runtime_handle(tokio::runtime::Handle::current());
            st.config.docker_binary = "pawsh-missing-docker-cli-9999".to_string();
            st.config.podman_binary = "pawsh-missing-podman-cli-9999".to_string();
            st.config.nerdctl_binary = "pawsh-missing-nerdctl-cli-9999".to_string();
            st.config.kubectl_binary = "pawsh-missing-kubectl-cli-9999".to_string();
            st.snapshot.last_refreshed_epoch_secs = Some(1);
            st.snapshot.refreshing = false;
        }
        let rev_before = shared.read().revision;
        let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
        spawn_background_discovery_with_mode(
            Arc::clone(&shared),
            DiscoveryRefreshMode::Background,
            Some(Box::new(move |changed| {
                let _ = tx.send(changed);
            })),
        );
        let changed = rx.await.expect("background discovery completed");
        assert!(!changed);
        let st = shared.read();
        assert!(!st.snapshot.refreshing);
        assert!(!st.in_flight_local);
        assert_eq!(st.revision, rev_before);
    }

    #[test]
    fn confirm_before_remove_and_all_management_modals_work_end_to_end() {
        use crate::actions::{ContainerAction, ManagedTarget};
        use crate::inspect::parse_inspect_output;
        use crate::model::{ContainerRuntime, ContainerState, RemoteSessionRef};
        use crate::port_forward::parse_published_ports;

        let shared = Arc::new(RwLock::new(ContainersSharedState {
            active: true,
            ..Default::default()
        }));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));
        assert!(ui.capabilities().contains(PluginCapabilities::OVERLAY_UI));

        let ctr = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "abc123456789".to_string(),
            name: "web-api".to_string(),
            state: ContainerState::Running,
        };

        // 1. Destructive ExecuteAction(Remove) MUST open RemoveConfirm overlay instead of deleting immediately.
        let actions = ui.process_message(ContainersUiMsg::ExecuteAction {
            target: ctr.clone(),
            action: ContainerAction::Remove { force: false },
            source: DiscoverySource::Local,
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_REMOVE_CONFIRM
        ));
        assert!(ui.ui_state().remove_confirm.is_some());
        assert!(shared.read().in_flight_actions.is_empty());

        // Toggle force flag and cancel -> clears confirm state without queueing delete.
        let _ = ui.process_message(ContainersUiMsg::ToggleRemoveForce);
        assert!(!ui.ui_state().remove_confirm.as_ref().unwrap().force);
        let close_acts = ui.process_message(ContainersUiMsg::CloseRemoveConfirm);
        assert!(
            close_acts
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(ui.ui_state().remove_confirm.is_none());

        // PromptRemove -> ConfirmRemove closes overlay and marks action in-flight.
        let _ = ui.process_message(ContainersUiMsg::PromptRemove {
            target: ctr.clone(),
            source: DiscoverySource::Local,
        });
        let confirm_acts = ui.process_message(ContainersUiMsg::ConfirmRemove);
        assert!(
            confirm_acts
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(
            shared
                .read()
                .in_flight_actions
                .contains(&ctr.unique_key(&DiscoverySource::Local))
        );

        // 2. Inspect modal opens overlay, tracks search, copies JSON to clipboard, and closes cleanly.
        let insp_acts = ui.process_message(ContainersUiMsg::OpenInspect {
            target: ctr.clone(),
            source: DiscoverySource::Local,
        });
        assert!(matches!(
            insp_acts.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_INSPECT
        ));
        assert!(shared.read().inspect_modal.is_some());
        {
            let mut st = shared.write();
            if let Some(m) = st.inspect_modal.as_mut() {
                m.loading = false;
                m.document = Some(parse_inspect_output("{\"Id\":\"abc\"}", 1024, false));
            }
        }
        let copy_acts = ui.process_message(ContainersUiMsg::CopyInspectJson);
        assert!(
            copy_acts
                .iter()
                .any(|a| matches!(a, HostAction::WriteClipboard(s) if s.contains("\"Id\"")))
        );
        let _ = ui.process_message(ContainersUiMsg::CloseInspect);
        assert!(shared.read().inspect_modal.is_none());

        // 3. Stats modal opens on-demand polling session and immediately cancels on CloseStats.
        let stats_acts = ui.process_message(ContainersUiMsg::OpenStats {
            target: ctr.clone(),
            source: DiscoverySource::Local,
        });
        assert!(matches!(
            stats_acts.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_STATS
        ));
        let cancel_flag = Arc::clone(&shared.read().stats_modal.as_ref().unwrap().cancel);
        assert!(!cancel_flag.load(std::sync::atomic::Ordering::Acquire));

        let close_stats = ui.process_message(ContainersUiMsg::CloseStats);
        assert!(
            close_stats
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(cancel_flag.load(std::sync::atomic::Ordering::Acquire));
        assert!(shared.read().stats_modal.is_none());

        // 4. Opening another modal while Stats is open also cancels stats polling immediately.
        let _ = ui.process_message(ContainersUiMsg::OpenStats {
            target: ctr.clone(),
            source: DiscoverySource::Local,
        });
        let cancel_flag2 = Arc::clone(&shared.read().stats_modal.as_ref().unwrap().cancel);
        let ports = parse_published_ports(&["0.0.0.0:8080->80/tcp".to_string()]);
        let pf_acts = ui.process_message(ContainersUiMsg::OpenPortsModal {
            target: ctr,
            source: DiscoverySource::Local,
            published_ports: ports,
        });
        assert!(matches!(
            pf_acts.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_PORT_FORWARD
        ));
        assert!(cancel_flag2.load(std::sync::atomic::Ordering::Acquire));
        assert!(shared.read().stats_modal.is_none());

        // 5. Kube port-forward dialog validates ports and rejects remote SSH sessions clearly.
        let pod = ManagedTarget::KubePod {
            context: Some("prod".to_string()),
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
        };
        let remote_src = DiscoverySource::Remote(RemoteSessionRef {
            session_id: SessionId::new(),
            label: "vps".to_string(),
            subtitle: None,
        });
        let _ = ui.process_message(ContainersUiMsg::OpenPortsModal {
            target: pod.clone(),
            source: remote_src,
            published_ports: Vec::new(),
        });
        let _ = ui.process_message(ContainersUiMsg::StartKubePortForward);
        assert!(
            ui.ui_state()
                .port_forward_modal
                .as_ref()
                .unwrap()
                .validation_error
                .is_some()
        );

        let _ = ui.process_message(ContainersUiMsg::OpenPortsModal {
            target: pod,
            source: DiscoverySource::Local,
            published_ports: Vec::new(),
        });
        ui.ui_state
            .port_forward_modal
            .as_mut()
            .unwrap()
            .remote_port
            .set_text("0");
        let _ = ui.process_message(ContainersUiMsg::StartKubePortForward);
        assert!(
            ui.ui_state()
                .port_forward_modal
                .as_ref()
                .unwrap()
                .validation_error
                .is_some()
        );

        // 6. Invalid browser URL surfaces an explicit error banner (never silent).
        let _ = ui.process_message(ContainersUiMsg::OpenExternalUrl(
            "javascript:alert(1)".to_string(),
        ));
        assert_eq!(
            shared.read().action_feedback.as_ref().map(|f| f.tone),
            Some(crate::actions::FeedbackTone::Error)
        );
        let _ = ui.process_message(ContainersUiMsg::DismissFeedback);
        assert!(shared.read().action_feedback.is_none());
    }

    #[test]
    fn confirm_remove_deduplicates_concurrent_in_flight_removes() {
        use crate::actions::ManagedTarget;
        use crate::model::{ContainerRuntime, ContainerState};

        let shared = Arc::new(RwLock::new(ContainersSharedState {
            active: true,
            ..Default::default()
        }));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));
        let ctr = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "dup123".to_string(),
            name: "dup-web".to_string(),
            state: ContainerState::Running,
        };

        // First PromptRemove -> ConfirmRemove queues exactly 1 LifecycleAction op.
        let _ = ui.process_message(ContainersUiMsg::PromptRemove {
            target: ctr.clone(),
            source: DiscoverySource::Local,
        });
        let _ = ui.process_message(ContainersUiMsg::ConfirmRemove);
        assert_eq!(ui.pending_ops.len(), 1);

        // Second PromptRemove -> ConfirmRemove while the first is still in-flight MUST NOT
        // enqueue a duplicate LifecycleAction op!
        let _ = ui.process_message(ContainersUiMsg::PromptRemove {
            target: ctr,
            source: DiscoverySource::Local,
        });
        let acts = ui.process_message(ContainersUiMsg::ConfirmRemove);
        assert!(acts.iter().any(|a| matches!(a, HostAction::CloseOverlay)));
        assert_eq!(
            ui.pending_ops.len(),
            1,
            "duplicate concurrent ConfirmRemove should be suppressed while target is in flight"
        );
    }

    #[test]
    fn zh_cn_ui_feedback_and_port_forward_validation_errors_are_localized() {
        use crate::actions::ManagedTarget;
        use crate::inspect::parse_inspect_output;
        use crate::model::{ContainerRuntime, ContainerState, RemoteSessionRef};

        let _loc = crate::i18n::test_locale::set_blocking(pawsh_core::Locale::ZhCn);
        let shared = Arc::new(RwLock::new(ContainersSharedState {
            active: true,
            ..Default::default()
        }));
        let mut ui = ContainersUiPlugin::new(Arc::clone(&shared));

        let ctr = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "abc".to_string(),
            name: "web".to_string(),
            state: ContainerState::Running,
        };

        // CopyInspectJson localized in zh-CN
        let _ = ui.process_message(ContainersUiMsg::OpenInspect {
            target: ctr,
            source: DiscoverySource::Local,
        });
        {
            let mut st = shared.write();
            if let Some(m) = st.inspect_modal.as_mut() {
                m.document = Some(parse_inspect_output("{\"ok\":true}", 1024, false));
            }
        }
        let _ = ui.process_message(ContainersUiMsg::CopyInspectJson);
        assert_eq!(
            shared
                .read()
                .action_feedback
                .as_ref()
                .map(|f| f.message.as_str()),
            Some("已复制详情 JSON")
        );

        // CopyText localized in zh-CN
        let _ = ui.process_message(ContainersUiMsg::CopyText {
            text: "http://localhost:8080".to_string(),
            label: "http://localhost:8080".to_string(),
        });
        assert_eq!(
            shared
                .read()
                .action_feedback
                .as_ref()
                .map(|f| f.message.as_str()),
            Some("已复制 http://localhost:8080")
        );

        // Invalid browser URL localized in zh-CN
        let _ = ui.process_message(ContainersUiMsg::OpenExternalUrl("http://".to_string()));
        let url_err = shared
            .read()
            .action_feedback
            .as_ref()
            .unwrap()
            .message
            .clone();
        assert!(
            url_err.contains("打开浏览器失败") && url_err.contains("主机"),
            "expected zh-CN browser URL error, got: {url_err}"
        );

        // Port-forward remote-unsupported validation error localized in zh-CN
        let pod = ManagedTarget::KubePod {
            context: Some("prod".to_string()),
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
        };
        let remote_src = DiscoverySource::Remote(RemoteSessionRef {
            session_id: SessionId::new(),
            label: "vps".to_string(),
            subtitle: None,
        });
        let _ = ui.process_message(ContainersUiMsg::OpenPortsModal {
            target: pod.clone(),
            source: remote_src,
            published_ports: Vec::new(),
        });
        let _ = ui.process_message(ContainersUiMsg::StartKubePortForward);
        assert_eq!(
            ui.ui_state()
                .port_forward_modal
                .as_ref()
                .and_then(|m| m.validation_error.as_deref()),
            Some("托管 kubectl 端口转发绑定本地回环端口，仅适用于本地 kubeconfig 会话。")
        );

        // Invalid local port & remote port validation errors localized in zh-CN
        let _ = ui.process_message(ContainersUiMsg::OpenPortsModal {
            target: pod,
            source: DiscoverySource::Local,
            published_ports: Vec::new(),
        });
        ui.ui_state
            .port_forward_modal
            .as_mut()
            .unwrap()
            .local_port
            .set_text("99999");
        let _ = ui.process_message(ContainersUiMsg::StartKubePortForward);
        assert_eq!(
            ui.ui_state()
                .port_forward_modal
                .as_ref()
                .and_then(|m| m.validation_error.as_deref()),
            Some("请输入有效的本地端口（0–65535）。")
        );

        ui.ui_state
            .port_forward_modal
            .as_mut()
            .unwrap()
            .local_port
            .set_text("8080");
        ui.ui_state
            .port_forward_modal
            .as_mut()
            .unwrap()
            .remote_port
            .set_text("0");
        let _ = ui.process_message(ContainersUiMsg::StartKubePortForward);
        assert_eq!(
            ui.ui_state()
                .port_forward_modal
                .as_ref()
                .and_then(|m| m.validation_error.as_deref()),
            Some("请输入有效的 Pod 端口（1–65535）。")
        );
    }

    #[test]
    fn active_pane_and_tab_changes_blur_sidebar_search_focus() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut ui = ContainersUiPlugin::new(shared);
        ui.ui_state.search_focused = true;

        let (actions, _) = ui.process_host_event(&HostEvent::ActivePaneChanged(PaneId::new()));
        assert!(!ui.ui_state.search_focused);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        ui.ui_state.search_focused = true;
        let (actions, _) = ui.process_host_event(&HostEvent::ActiveTabChanged(TabId::new()));
        assert!(!ui.ui_state.search_focused);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
    }
}
