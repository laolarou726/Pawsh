//! Zero-UI domain plugin (`ContainersPlugin`) and thread-safe shared state
//! (`ContainersSharedState`) for `pawsh.containers`.

use crate::actions::ActionFeedback;
use crate::discovery::{DiscoverySnapshot, discover_all, discover_remote_all};
use crate::inspect::InspectModalState;
use crate::model::{
    ContainerTargetSpec, ContainersPluginConfig, DiscoverySource, RemoteKubeSelection,
    RemoteSessionRef,
};
use crate::port_forward::PortForwardManager;
use crate::quick_connect::ContainersQuickConnectProvider;
use crate::stats::StatsModalState;
use crate::transport::ContainerTransportProvider;
use crate::{
    CMD_REFRESH, CMD_TOGGLE_SIDEBAR, PLUGIN_ID, SCHEME_DOCKER, SCHEME_K8S, SCHEME_NERDCTL,
    SCHEME_PODMAN,
};
use parking_lot::RwLock;
use pawsh_core::{ConnectionState, PluginId, SessionId, SessionTarget};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, RemoteCommandRunner,
    ServiceRegistry, WorkspaceHub,
};
use pawsh_ui::IconName;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

/// Capability bits declared by both [`ContainersPlugin`] and [`crate::ContainersUiPlugin`].
pub const fn containers_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::TITLEBAR_UI)
        .union(PluginCapabilities::SIDEBAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::SERVICES)
}

/// Lightweight summary of a live workspace session supplied by the UI view when synchronizing
/// available remote hosts and auto-follow selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSessionCandidate {
    pub session_id: SessionId,
    pub is_local: bool,
    pub connected: bool,
    pub label: String,
    pub subtitle: Option<String>,
}

/// Resolves the active [`RemoteCommandRunner`] from [`ServiceRegistry`] (e.g. `pawsh.ssh`) with
/// zero compile-time coupling to `pawsh-ssh`.
#[inline]
pub fn resolve_remote_runner(services: &ServiceRegistry) -> Option<Arc<dyn RemoteCommandRunner>> {
    services
        .get::<Arc<dyn RemoteCommandRunner>>()
        .map(|outer| Arc::clone(&*outer))
}

/// Controls whether a discovery refresh surfaces an explicit refreshing indicator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiscoveryRefreshMode {
    /// User-triggered refresh (Refresh button, kube filter switch): shows refreshing state.
    Interactive,
    /// Periodic poll or silent reopen refresh: avoids flashing/layout jitter when data is unchanged.
    #[default]
    Background,
}

/// Thread-safe state shared between [`ContainersPlugin`] (domain, transport & quick-connect)
/// and [`crate::ContainersUiPlugin`] (GPUI foreground thread).
pub struct ContainersSharedState {
    pub active: bool,
    pub config: ContainersPluginConfig,
    /// Local host discovery snapshot.
    pub snapshot: DiscoverySnapshot,
    /// Per-remote-session discovery snapshots keyed by parent SSH `SessionId`.
    pub remote_snapshots: HashMap<SessionId, DiscoverySnapshot>,
    /// Per-remote-session ephemeral Kubernetes context/namespace filters.
    pub remote_kube_selections: HashMap<SessionId, RemoteKubeSelection>,
    /// Open container/pod sessions indexed by `SessionId` for duplicate-tab avoidance.
    pub open_sessions: HashMap<SessionId, ContainerTargetSpec>,
    /// In-flight guard for local discovery (decoupled from visible `snapshot.refreshing`).
    pub in_flight_local: bool,
    /// In-flight guards for remote discovery (decoupled from visible `snapshot.refreshing`).
    pub in_flight_remotes: HashSet<SessionId>,
    /// Currently displayed discovery source (`Local` or a connected remote session).
    pub active_source: DiscoverySource,
    /// Optional manually pinned discovery source (`None` = auto-follow active session).
    pub pinned_source: Option<DiscoverySource>,
    /// Live connected remote sessions currently supporting container discovery.
    pub available_remote_sessions: Vec<RemoteSessionRef>,
    /// Optional cross-plugin remote exec runner (published by `pawsh.ssh`).
    pub remote_runner: Option<Arc<dyn RemoteCommandRunner>>,
    /// Optional Core workspace hub used to discover remote sessions across all windows.
    pub workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    /// Latest user-facing action/copy/forward feedback banner surfaced in the sidebar.
    pub action_feedback: Option<ActionFeedback>,
    /// Target keys (`ManagedTarget::unique_key`) currently running a lifecycle action.
    pub in_flight_actions: HashSet<String>,
    /// Thread-safe manager tracking managed `kubectl port-forward` child processes.
    pub port_forwards: Arc<PortForwardManager>,
    /// Latest asynchronous port-forward startup error surfaced inside the Port Forward modal.
    pub port_forward_error: Option<String>,
    /// Active Inspect JSON modal state (shared so async fetches update it cleanly).
    pub inspect_modal: Option<InspectModalState>,
    /// Active live Stats modal state (shared so on-demand polling updates & stops cleanly).
    pub stats_modal: Option<StatsModalState>,
    /// Monotonic sequence counter for modal async requests (guards against stale responses).
    pub modal_seq: u64,
    /// Event-driven wakeup notifier triggering GPUI refreshes on revision bumps.
    pub ui_notify: Arc<tokio::sync::Notify>,
    /// Event-driven wakeup notifier parking the periodic discovery loop while the sidebar is
    /// closed (or auto-refresh is disabled) and waking it immediately on open/config/refresh.
    pub poll_notify: Arc<tokio::sync::Notify>,
    pub revision: u64,
    pub runtime_handle: Option<tokio::runtime::Handle>,
    pub fallback_runtime: OnceLock<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for ContainersSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainersSharedState")
            .field("active", &self.active)
            .field("revision", &self.revision)
            .field("active_source", &self.active_source)
            .field("remote_sessions", &self.available_remote_sessions.len())
            .field("docker_containers", &self.snapshot.docker_containers.len())
            .field("podman_containers", &self.snapshot.podman_containers.len())
            .field(
                "nerdctl_containers",
                &self.snapshot.nerdctl_containers.len(),
            )
            .field("kube_pods", &self.snapshot.kube_pods.len())
            .field("active_port_forwards", &self.port_forwards.active_count())
            .finish_non_exhaustive()
    }
}

impl Default for ContainersSharedState {
    fn default() -> Self {
        Self {
            active: false,
            config: ContainersPluginConfig::default(),
            snapshot: DiscoverySnapshot::default(),
            remote_snapshots: HashMap::new(),
            remote_kube_selections: HashMap::new(),
            open_sessions: HashMap::new(),
            in_flight_local: false,
            in_flight_remotes: HashSet::new(),
            active_source: DiscoverySource::Local,
            pinned_source: None,
            available_remote_sessions: Vec::new(),
            remote_runner: None,
            workspace_hub: None,
            action_feedback: None,
            in_flight_actions: HashSet::new(),
            port_forwards: Arc::new(PortForwardManager::new()),
            port_forward_error: None,
            inspect_modal: None,
            stats_modal: None,
            modal_seq: 0,
            ui_notify: Arc::new(tokio::sync::Notify::new()),
            poll_notify: Arc::new(tokio::sync::Notify::new()),
            revision: 0,
            runtime_handle: None,
            fallback_runtime: OnceLock::new(),
        }
    }
}

impl ContainersSharedState {
    pub fn set_runtime_handle(&mut self, handle: tokio::runtime::Handle) {
        self.runtime_handle = Some(handle);
    }

    /// Syncs Core `AsyncRuntimeService`, `WorkspaceHub`, and peer `RemoteCommandRunner` from
    /// [`ServiceRegistry`]. Performs fast pointer-equality checks to avoid unnecessary churn.
    pub fn sync_services(&mut self, services: &ServiceRegistry) -> bool {
        let mut changed = false;
        if self.runtime_handle.is_none()
            && let Some(rt) = services.get::<AsyncRuntimeService>()
        {
            self.runtime_handle = Some(rt.handle().clone());
            changed = true;
        }
        let next_runner = resolve_remote_runner(services);
        let runner_changed = match (&self.remote_runner, &next_runner) {
            (None, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            _ => true,
        };
        if runner_changed {
            self.remote_runner = next_runner;
            changed = true;
        }
        let next_hub = services
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|outer| Arc::clone(&*outer));
        let hub_changed = match (&self.workspace_hub, &next_hub) {
            (None, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            _ => true,
        };
        if hub_changed {
            self.workspace_hub = next_hub;
            changed = true;
        }
        changed
    }

    /// Returns a Tokio handle for non-blocking background CLI discovery.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(ref handle) = self.runtime_handle {
            return handle.clone();
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return handle;
        }
        let rt = self.fallback_runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("pawsh-containers-io")
                .enable_all()
                .build()
                .expect("failed to build fallback Tokio runtime for pawsh-plugin-containers")
        });
        rt.handle().clone()
    }

    pub fn apply_config(&mut self, config: ContainersPluginConfig) {
        let remote_disabled = !config.remote_discovery_enabled;
        self.config = config;
        if remote_disabled {
            if self.active_source.is_remote() {
                self.active_source = DiscoverySource::Local;
            }
            if self
                .pinned_source
                .as_ref()
                .is_some_and(DiscoverySource::is_remote)
            {
                self.pinned_source = None;
            }
        }
        self.bump_revision();
        self.wake_poll_loop();
    }

    pub fn next_modal_seq(&mut self) -> u64 {
        self.modal_seq = self.modal_seq.wrapping_add(1).max(1);
        self.modal_seq
    }

    /// Cancels any active stats polling session and clears modal state.
    pub fn close_stats_modal(&mut self) -> bool {
        if let Some(st) = self.stats_modal.take() {
            st.cancel_polling();
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Deterministically terminates all managed `kubectl port-forward` processes, cancels any
    /// open stats polling session, and clears ephemeral modal/feedback state.
    pub fn stop_all_background_work(&mut self) {
        let _ = self.port_forwards.stop_all();
        self.port_forward_error = None;
        if let Some(st) = self.stats_modal.take() {
            st.cancel_polling();
        }
        self.inspect_modal = None;
        self.in_flight_actions.clear();
        self.action_feedback = None;
    }

    pub fn clear_ephemeral(&mut self) {
        self.stop_all_background_work();
        self.snapshot = DiscoverySnapshot::default();
        self.remote_snapshots.clear();
        self.remote_kube_selections.clear();
        self.open_sessions.clear();
        self.in_flight_local = false;
        self.in_flight_remotes.clear();
        self.available_remote_sessions.clear();
        self.pinned_source = None;
        self.active_source = DiscoverySource::Local;
        self.bump_revision();
        self.wake_poll_loop();
    }

    /// Returns a snapshot clone for the currently active discovery source.
    pub fn active_snapshot(&self) -> DiscoverySnapshot {
        match &self.active_source {
            DiscoverySource::Local => self.snapshot.clone(),
            DiscoverySource::Remote(r) => self
                .remote_snapshots
                .get(&r.session_id)
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// Returns `true` when the active source currently has a background discovery probe running.
    pub fn is_active_source_refreshing(&self) -> bool {
        match &self.active_source {
            DiscoverySource::Local => self.in_flight_local || self.snapshot.refreshing,
            DiscoverySource::Remote(r) => {
                self.in_flight_remotes.contains(&r.session_id)
                    || self
                        .remote_snapshots
                        .get(&r.session_id)
                        .is_some_and(|s| s.refreshing)
            }
        }
    }

    /// Returns `(selected_context, selected_namespace, all_namespaces)` for the active source.
    pub fn active_kube_selection(&self) -> (Option<String>, Option<String>, bool) {
        match &self.active_source {
            DiscoverySource::Local => (
                self.config.selected_kube_context.clone(),
                self.config.selected_kube_namespace.clone(),
                self.config.all_namespaces,
            ),
            DiscoverySource::Remote(r) => {
                self.remote_kube_selections
                    .get(&r.session_id)
                    .map_or((None, None, false), |sel| {
                        (
                            sel.selected_context.clone(),
                            sel.selected_namespace.clone(),
                            sel.all_namespaces,
                        )
                    })
            }
        }
    }

    /// Records a parsed container target specification for an open `session_id`.
    /// Returns `true` when the entry was newly inserted or changed.
    pub fn record_open_spec(&mut self, session_id: SessionId, spec: ContainerTargetSpec) -> bool {
        match self.open_sessions.get(&session_id) {
            Some(existing) if existing == &spec => false,
            _ => {
                self.open_sessions.insert(session_id, spec);
                true
            }
        }
    }

    /// Parses and records `target` when it belongs to one of the container transport schemes.
    pub fn record_open_session(&mut self, session_id: SessionId, target: &SessionTarget) -> bool {
        if !matches!(
            target.transport_id.as_str(),
            SCHEME_DOCKER | SCHEME_PODMAN | SCHEME_NERDCTL | SCHEME_K8S
        ) {
            return false;
        }
        let Ok(spec) = ContainerTargetSpec::from_session_target(target) else {
            return false;
        };
        self.record_open_spec(session_id, spec)
    }

    /// Removes cached remote discovery state associated with a disconnected/closed parent session
    /// without evicting `open_sessions` (so disconnected container/log tabs remain reusable).
    pub fn remove_remote_session(&mut self, session_id: SessionId) -> bool {
        let mut changed = false;
        if self.remote_snapshots.remove(&session_id).is_some() {
            changed = true;
        }
        if self.remote_kube_selections.remove(&session_id).is_some() {
            changed = true;
        }
        self.in_flight_remotes.remove(&session_id);
        let before = self.available_remote_sessions.len();
        self.available_remote_sessions
            .retain(|r| r.session_id != session_id);
        if self.available_remote_sessions.len() != before {
            changed = true;
        }
        if self
            .pinned_source
            .as_ref()
            .and_then(DiscoverySource::remote_session_id)
            == Some(session_id)
        {
            self.pinned_source = None;
            changed = true;
        }
        if self.active_source.remote_session_id() == Some(session_id) {
            self.active_source = DiscoverySource::Local;
            changed = true;
        }
        if changed {
            self.bump_revision();
        }
        changed
    }

    /// Removes all cached remote state and tracked container session metadata for a closed session.
    pub fn remove_session(&mut self, session_id: SessionId) -> bool {
        let removed_open = self.open_sessions.remove(&session_id).is_some();
        let removed_remote = self.remove_remote_session(session_id);
        if removed_open && !removed_remote {
            self.bump_revision();
        }
        removed_open || removed_remote
    }

    /// Synchronizes live remote session candidates and active-source auto-follow state.
    ///
    /// Returns `true` when `active_source` needs an initial background discovery pass.
    pub fn sync_from_workspace_sessions(
        &mut self,
        active: Option<(SessionId, &SessionTarget, bool, &str)>,
        candidates: &[RemoteSessionCandidate],
    ) -> bool {
        let mut seen: HashSet<SessionId> = HashSet::new();
        let mut next_remotes: Vec<RemoteSessionRef> = Vec::new();

        if self.config.remote_discovery_enabled
            && let Some(ref runner) = self.remote_runner
        {
            for cand in candidates {
                if !cand.is_local
                    && cand.connected
                    && runner.supports_session(cand.session_id)
                    && seen.insert(cand.session_id)
                {
                    next_remotes.push(RemoteSessionRef {
                        session_id: cand.session_id,
                        label: cand.label.clone(),
                        subtitle: cand.subtitle.clone(),
                    });
                }
            }
            if let Some(ref hub) = self.workspace_hub {
                for info in hub.list_targets() {
                    let is_local = info.transport_id == pawsh_core::LOCAL_TRANSPORT_ID;
                    if !is_local
                        && info.connected
                        && runner.supports_session(info.session_id)
                        && seen.insert(info.session_id)
                    {
                        next_remotes.push(RemoteSessionRef {
                            session_id: info.session_id,
                            label: info.label,
                            subtitle: Some(info.tab_title),
                        });
                    }
                }
            }
        }

        let mut changed = false;
        if self.available_remote_sessions != next_remotes {
            self.available_remote_sessions = next_remotes;
            changed = true;
        }

        // Unpin if the pinned remote session disconnected or remote discovery was disabled.
        if let Some(DiscoverySource::Remote(ref pinned)) = self.pinned_source
            && !self
                .available_remote_sessions
                .iter()
                .any(|r| r.session_id == pinned.session_id)
        {
            self.pinned_source = None;
            changed = true;
        }

        let next_source = if let Some(ref pinned) = self.pinned_source {
            pinned.clone()
        } else if self.config.remote_discovery_enabled && self.config.follow_active_remote {
            let mut matched: Option<RemoteSessionRef> = None;
            if let Some((active_sid, active_target, active_connected, _label)) = active {
                if active_connected {
                    matched = self
                        .available_remote_sessions
                        .iter()
                        .find(|r| r.session_id == active_sid)
                        .cloned();
                }
                // Keep showing the remote host when focusing a remote container tab spawned from it.
                if matched.is_none()
                    && let Ok(spec) = ContainerTargetSpec::from_session_target(active_target)
                    && let Some(host_sid) = spec.remote_session_id()
                {
                    matched = self
                        .available_remote_sessions
                        .iter()
                        .find(|r| r.session_id == host_sid)
                        .cloned();
                }
            }
            match matched {
                Some(r) => DiscoverySource::Remote(r),
                None => DiscoverySource::Local,
            }
        } else if let DiscoverySource::Remote(ref cur) = self.active_source {
            // Stay on the currently shown remote host if still alive when auto-follow is off.
            if self
                .available_remote_sessions
                .iter()
                .any(|r| r.session_id == cur.session_id)
            {
                self.active_source.clone()
            } else {
                DiscoverySource::Local
            }
        } else {
            DiscoverySource::Local
        };

        let source_changed = self.active_source != next_source;
        if source_changed {
            self.active_source = next_source;
            changed = true;
        }

        if changed {
            self.bump_revision();
        }

        let needs_initial_refresh = match &self.active_source {
            DiscoverySource::Local => {
                self.snapshot.last_refreshed_epoch_secs.is_none()
                    && !self.in_flight_local
                    && !self.snapshot.refreshing
            }
            DiscoverySource::Remote(r) => {
                !self.in_flight_remotes.contains(&r.session_id)
                    && self
                        .remote_snapshots
                        .get(&r.session_id)
                        .is_none_or(|s| s.last_refreshed_epoch_secs.is_none() && !s.refreshing)
            }
        };
        source_changed && needs_initial_refresh
    }

    #[inline]
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.ui_notify.notify_one();
    }

    /// Wakes the background auto-refresh polling loop (e.g. sidebar toggled, interval changed,
    /// manual refresh triggered, or plugin deactivated).
    #[inline]
    pub fn wake_poll_loop(&self) {
        self.poll_notify.notify_waiters();
    }
}

/// Spawns a non-blocking discovery task for the currently active source updating `shared`.
pub fn spawn_background_discovery(
    shared: Arc<RwLock<ContainersSharedState>>,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    spawn_background_discovery_with_mode(
        shared,
        DiscoveryRefreshMode::Background,
        on_complete.map(|cb| Box::new(move |_| cb()) as Box<dyn FnOnce(bool) + Send>),
    );
}

/// Spawns a non-blocking discovery task for the currently active source with an explicit
/// [`DiscoveryRefreshMode`]. The callback receives `true` only when visible snapshot state changed.
pub fn spawn_background_discovery_with_mode(
    shared: Arc<RwLock<ContainersSharedState>>,
    mode: DiscoveryRefreshMode,
    on_complete: Option<Box<dyn FnOnce(bool) + Send>>,
) {
    let source = shared.read().active_source.clone();
    spawn_background_discovery_for_source_with_mode(shared, source, mode, on_complete);
}

/// Spawns a non-blocking discovery task targeting an explicit [`DiscoverySource`].
pub fn spawn_background_discovery_for_source(
    shared: Arc<RwLock<ContainersSharedState>>,
    source: DiscoverySource,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    spawn_background_discovery_for_source_with_mode(
        shared,
        source,
        DiscoveryRefreshMode::Background,
        on_complete.map(|cb| Box::new(move |_| cb()) as Box<dyn FnOnce(bool) + Send>),
    );
}

/// Spawns a non-blocking discovery task targeting an explicit [`DiscoverySource`] and
/// [`DiscoveryRefreshMode`]. The callback receives `true` only when visible snapshot state changed.
pub fn spawn_background_discovery_for_source_with_mode(
    shared: Arc<RwLock<ContainersSharedState>>,
    source: DiscoverySource,
    mode: DiscoveryRefreshMode,
    on_complete: Option<Box<dyn FnOnce(bool) + Send>>,
) {
    match source {
        DiscoverySource::Local => {
            let (handle, config) = {
                let mut st = shared.write();
                if !st.active || st.in_flight_local {
                    return;
                }
                st.in_flight_local = true;
                let show_refreshing = mode == DiscoveryRefreshMode::Interactive
                    || st.snapshot.last_refreshed_epoch_secs.is_none();
                if show_refreshing {
                    st.snapshot.refreshing = true;
                    st.bump_revision();
                }
                (st.tokio_handle(), st.config.clone())
            };

            handle.spawn(async move {
                let discovered = discover_all(&config).await;
                let changed = {
                    let mut st = shared.write();
                    st.in_flight_local = false;
                    if st.active {
                        let changed = st.snapshot.apply_refresh(discovered);
                        if changed {
                            st.bump_revision();
                        }
                        changed
                    } else {
                        st.snapshot.refreshing = false;
                        false
                    }
                };
                if let Some(cb) = on_complete {
                    cb(changed);
                }
            });
        }
        DiscoverySource::Remote(remote) => {
            let sid = remote.session_id;
            let (handle, config, runner, kube_sel) = {
                let mut st = shared.write();
                if !st.active
                    || !st.config.remote_discovery_enabled
                    || st.in_flight_remotes.contains(&sid)
                {
                    return;
                }
                let Some(runner) = st.remote_runner.clone() else {
                    return;
                };
                st.in_flight_remotes.insert(sid);
                let is_initial = st
                    .remote_snapshots
                    .get(&sid)
                    .is_none_or(|s| s.last_refreshed_epoch_secs.is_none());
                if mode == DiscoveryRefreshMode::Interactive || is_initial {
                    st.remote_snapshots.entry(sid).or_default().refreshing = true;
                    st.bump_revision();
                }
                let kube_sel = st
                    .remote_kube_selections
                    .get(&sid)
                    .cloned()
                    .unwrap_or_default();
                (st.tokio_handle(), st.config.clone(), runner, kube_sel)
            };

            handle.spawn(async move {
                let discovered =
                    discover_remote_all(sid, runner.as_ref(), &config, &kube_sel).await;
                let changed = {
                    let mut st = shared.write();
                    st.in_flight_remotes.remove(&sid);
                    let still_valid = st.active
                        && st
                            .remote_runner
                            .as_ref()
                            .is_some_and(|r| r.supports_session(sid));
                    if still_valid {
                        let changed = st
                            .remote_snapshots
                            .entry(sid)
                            .or_default()
                            .apply_refresh(discovered);
                        if changed {
                            st.bump_revision();
                        }
                        changed
                    } else {
                        st.remote_snapshots.remove(&sid);
                        st.bump_revision();
                        true
                    }
                };
                if let Some(cb) = on_complete {
                    cb(changed);
                }
            });
        }
    }
}

/// Zero-UI domain plugin implementing [`PawshPlugin`] for `"pawsh.containers"`.
pub struct ContainersPlugin {
    shared: Arc<RwLock<ContainersSharedState>>,
    /// Skips spawning background discovery on `activate()` in deterministic unit tests.
    skip_auto_discovery_on_activate: bool,
}

impl ContainersPlugin {
    pub fn new(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self {
            shared,
            skip_auto_discovery_on_activate: false,
        }
    }

    /// Creates a plugin instance with automatic activation-time probing disabled (useful for tests).
    pub fn with_auto_discovery_disabled(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self {
            shared,
            skip_auto_discovery_on_activate: true,
        }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<ContainersSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for ContainersPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Containers & Kubernetes",
            version: env!("CARGO_PKG_VERSION"),
            description: "Docker, Podman, and Kubernetes container browser, shell, and logs",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: containers_capabilities(),
            optional_dependencies: &["pawsh.ssh"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = ContainersPluginConfig::from_toml(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.sync_services(ctx.services());
            st.apply_config(cfg);
            st.active = true;
        }

        // Register all container & Kubernetes transport schemes cleanly.
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_DOCKER,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_PODMAN,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_NERDCTL,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_K8S,
            Arc::clone(&self.shared),
        )))?;

        ctx.register_quick_connect(Arc::new(ContainersQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SIDEBAR, PLUGIN_ID, "Toggle Containers Sidebar")
                .with_description("Show or hide the Docker, Podman & Kubernetes containers sidebar")
                .with_category("Containers")
                .with_icon(IconName::Container.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-d", "ctrl-alt-d"))
                .with_shortcut_hints("⌘⌥D", "Ctrl+Alt+D"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_REFRESH, PLUGIN_ID, "Refresh Containers & Pods")
                .with_description("Re-scan Docker, Podman, and Kubernetes contexts and pods")
                .with_category("Containers")
                .with_icon(IconName::RefreshCw.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_LOCALE_CHANGED
                | HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
                | HookFlags::ON_ACTIVE_PANE_CHANGED,
        )?;

        if !self.skip_auto_discovery_on_activate {
            spawn_background_discovery(Arc::clone(&self.shared), None);
        }

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_ephemeral();
        st.wake_poll_loop();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = ContainersPluginConfig::from_toml(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => {
                self.shared.write().bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionOpened { session_id, target } => {
                let mut st = self.shared.write();
                if st.record_open_session(*session_id, target) && st.config.sidebar_open {
                    st.bump_revision();
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionClosed { session_id } => {
                if self.shared.write().remove_session(*session_id) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                match state {
                    ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. } => {
                        if self.shared.write().remove_remote_session(*session_id) {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    ConnectionState::Connected if self.shared.read().config.sidebar_open => {
                        return vec![HostAction::NotifyPluginUi];
                    }
                    _ => {}
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::Path;

    #[test]
    fn containers_plugin_registers_three_transports_quick_connect_and_commands() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(ContainersPlugin::with_auto_discovery_disabled(
                Arc::clone(&shared),
            )))
            .unwrap();

        assert!(host.transport_provider(SCHEME_DOCKER).is_none());
        assert!(host.transport_provider(SCHEME_PODMAN).is_none());
        assert!(host.transport_provider(SCHEME_K8S).is_none());

        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();

        assert!(host.is_active(&id));
        assert!(containers_capabilities().contains(PluginCapabilities::OVERLAY_UI));
        assert!(host.transport_provider(SCHEME_DOCKER).is_some());
        assert!(host.transport_provider(SCHEME_PODMAN).is_some());
        assert!(host.transport_provider(SCHEME_NERDCTL).is_some());
        assert!(host.transport_provider(SCHEME_K8S).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        let toggle_cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
            .expect("toggle_sidebar registered");
        assert_eq!(toggle_cmd.keybindings[0].macos, Some("cmd-alt-d"));
        assert_eq!(toggle_cmd.keybindings[0].other, Some("ctrl-alt-d"));
        assert!(host.commands().get(&CommandId::from(CMD_REFRESH)).is_some());

        // Deactivation purges 100% of transports, commands, and quick-connect providers.
        host.deactivate_plugin(&id).unwrap();
        assert!(host.transport_provider(SCHEME_DOCKER).is_none());
        assert!(host.transport_provider(SCHEME_PODMAN).is_none());
        assert!(host.transport_provider(SCHEME_NERDCTL).is_none());
        assert!(host.transport_provider(SCHEME_K8S).is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_none()
        );
    }

    #[tokio::test]
    async fn deactivate_deterministically_stops_port_forwards_and_stats_polling() {
        use crate::actions::ManagedTarget;
        use crate::argv::ContainerCommandSpec;
        use crate::model::{ContainerRuntime, ContainerState};
        use crate::port_forward::PortForwardRequest;

        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(ContainersPlugin::with_auto_discovery_disabled(
                Arc::clone(&shared),
            )))
            .unwrap();
        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();

        #[cfg(not(target_os = "windows"))]
        let spec = ContainerCommandSpec {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 30".to_string()],
            display_command: "sleep 30".to_string(),
        };
        #[cfg(target_os = "windows")]
        let spec = ContainerCommandSpec {
            program: "cmd.exe".to_string(),
            args: vec!["/C".to_string(), "ping -n 30 127.0.0.1 >nul".to_string()],
            display_command: "ping".to_string(),
        };

        let pf_mgr = Arc::clone(&shared.read().port_forwards);
        let noop: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let _ = pf_mgr
            .start_with_command(
                &tokio::runtime::Handle::current(),
                &spec,
                PortForwardRequest {
                    context: None,
                    namespace: "default".to_string(),
                    pod: "api-0".to_string(),
                    local_port: 19090,
                    remote_port: 80,
                    local_address: "127.0.0.1".to_string(),
                },
                &noop,
            )
            .expect("spawn child");
        assert_eq!(pf_mgr.active_count(), 1);

        let stats_cancel = {
            let mut st = shared.write();
            let modal = StatsModalState::open(
                1,
                ManagedTarget::Oci {
                    runtime: ContainerRuntime::Docker,
                    id: "c1".to_string(),
                    name: "web".to_string(),
                    state: ContainerState::Running,
                },
                DiscoverySource::Local,
            );
            let flag = Arc::clone(&modal.cancel);
            st.stats_modal = Some(modal);
            flag
        };

        host.deactivate_plugin(&id).unwrap();
        assert_eq!(pf_mgr.active_count(), 0);
        assert_eq!(pf_mgr.list(), Vec::new());
        assert!(stats_cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(shared.read().stats_modal.is_none());
    }

    struct MockPluginRunner {
        supported: HashSet<SessionId>,
    }

    impl RemoteCommandRunner for MockPluginRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            self.supported.contains(&session_id)
        }

        fn exec<'a>(
            &'a self,
            _session_id: SessionId,
            command: &'a str,
            _timeout: std::time::Duration,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<String, pawsh_core::TransportError>> + Send + 'a>,
        > {
            let out = if command.contains("===PAWSH_CTR_DOCKER_OK===") {
                "===PAWSH_CTR_DOCKER_OK===\n{\"ID\":\"deadbeef\",\"Names\":\"remote-app\",\"Image\":\"alpine\",\"Status\":\"Up 1m\",\"State\":\"running\",\"Ports\":\"\",\"Labels\":\"\"}\n===PAWSH_CTR_PODMAN_MISSING===\n"
            } else {
                "===PAWSH_CTR_K8S_MISSING===\n"
            }
            .to_string();
            Box::pin(async move { Ok(out) })
        }
    }

    #[test]
    fn sync_from_workspace_sessions_auto_follows_pins_stays_on_container_tab_and_cleans_up() {
        let remote_a = SessionId::new();
        let remote_b = SessionId::new();
        let container_tab_sid = SessionId::new();

        let mut st = ContainersSharedState {
            active: true,
            remote_runner: Some(Arc::new(MockPluginRunner {
                supported: HashSet::from([remote_a, remote_b]),
            })),
            ..Default::default()
        };
        st.snapshot.last_refreshed_epoch_secs = Some(1);

        let ssh_target = SessionTarget::custom("ssh", "prod-a", &serde_json::json!({})).unwrap();
        let candidates = vec![
            RemoteSessionCandidate {
                session_id: remote_a,
                is_local: false,
                connected: true,
                label: "prod-a".to_string(),
                subtitle: Some("ops@10.0.0.1".to_string()),
            },
            RemoteSessionCandidate {
                session_id: remote_b,
                is_local: false,
                connected: true,
                label: "prod-b".to_string(),
                subtitle: None,
            },
        ];

        // 1. Focusing remote_a auto-switches and requests initial discovery.
        assert!(st.sync_from_workspace_sessions(
            Some((remote_a, &ssh_target, true, "prod-a")),
            &candidates,
        ));
        assert_eq!(st.active_source.remote_session_id(), Some(remote_a));
        assert_eq!(st.available_remote_sessions.len(), 2);

        // 2. Focusing a remote container tab spawned from remote_a keeps active_source on remote_a.
        let ctr_target = ContainerTargetSpec::Container {
            runtime: crate::model::ContainerRuntime::Docker,
            container_id: "c1".to_string(),
            container_name: "api".to_string(),
            mode: crate::model::ContainerSessionMode::Exec,
            shell: None,
            fallback_shell: None,
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: Some(remote_a),
            remote_label: Some("prod-a".to_string()),
        }
        .to_session_target();
        assert!(!st.sync_from_workspace_sessions(
            Some((container_tab_sid, &ctr_target, true, "api @ prod-a")),
            &candidates,
        ));
        assert_eq!(st.active_source.remote_session_id(), Some(remote_a));

        // 3. Pinning to remote_b overrides auto-follow even when remote_a is active.
        let pinned_b = DiscoverySource::Remote(RemoteSessionRef {
            session_id: remote_b,
            label: "prod-b".to_string(),
            subtitle: None,
        });
        st.pinned_source = Some(pinned_b);
        assert!(st.sync_from_workspace_sessions(
            Some((remote_a, &ssh_target, true, "prod-a")),
            &candidates,
        ));
        assert_eq!(st.active_source.remote_session_id(), Some(remote_b));

        // 4. Closing remote_b unpins and falls back to Local.
        assert!(st.remove_session(remote_b));
        assert!(st.pinned_source.is_none());
        assert_eq!(st.active_source, DiscoverySource::Local);
    }

    #[tokio::test]
    async fn spawn_background_discovery_for_remote_populates_remote_snapshot() {
        let remote_sid = SessionId::new();
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            st.runtime_handle = Some(tokio::runtime::Handle::current());
            st.remote_runner = Some(Arc::new(MockPluginRunner {
                supported: HashSet::from([remote_sid]),
            }));
        }

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        spawn_background_discovery_for_source(
            Arc::clone(&shared),
            DiscoverySource::Remote(RemoteSessionRef {
                session_id: remote_sid,
                label: "prod-a".to_string(),
                subtitle: None,
            }),
            Some(Box::new(move || {
                let _ = tx.send(());
            })),
        );
        rx.await.expect("discovery completed");

        let st = shared.read();
        let snap = st
            .remote_snapshots
            .get(&remote_sid)
            .expect("remote snapshot populated");
        assert!(snap.docker_available);
        assert_eq!(snap.docker_containers.len(), 1);
        assert_eq!(snap.docker_containers[0].name, "remote-app");
        assert!(!snap.refreshing);
    }
}
