//! Persistent configuration, live traffic/conflict orchestration, SSH profile discovery,
//! `~/.ssh/config` forward importer, and inline tunnel editor draft state.

use crate::i18n::SshTunnelsKey;
use crate::quick_templates::{
    QuickForwardDraft, QuickPortTemplateKind, QuickTunnelEntry, QuickTunnelSnapshot,
    QuickTunnelToast, localize_jump_tunnel_error,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::SessionId;
use pawsh_plugin_api::{
    AsyncRuntimeService, EphemeralTunnelRequest, ServiceRegistry, SshJumpHostSummary,
    SshJumpTunnelError, SshJumpTunnelProvider,
};
use pawsh_ssh::{
    LiveSshSession, PortConflictHint, ProfileId, SshConfigLoader, SshConnectOptions, SshProfile,
    SshSessionRegistry, TunnelConfig, TunnelId, TunnelManager, TunnelSpec, TunnelState,
    TunnelStatsSnapshot, probe_local_port_conflict,
};
use pawsh_ui::{TextEditOutcome, TextEditState};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// Persisted TOML settings stored under `[plugins.settings."pawsh.ssh_tunnels"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunnelsPluginConfig {
    pub tunnels: Vec<TunnelConfig>,
    pub auto_start_on_session_connect: bool,
    pub proactive_conflict_probe: bool,
    pub show_status_segment: bool,
    pub stats_interval_ms: u64,
}

impl Default for TunnelsPluginConfig {
    fn default() -> Self {
        Self {
            tunnels: Vec::new(),
            auto_start_on_session_connect: true,
            proactive_conflict_probe: true,
            show_status_segment: true,
            stats_interval_ms: 1_000,
        }
    }
}

impl TunnelsPluginConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.stats_interval_ms = cfg.stats_interval_ms.clamp(500, 5_000);
        cfg
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Filter tabs displayed on the SSH Tunnels workspace page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TunnelFilter {
    #[default]
    All,
    Local,
    Remote,
    Dynamic,
    Active,
}

impl TunnelFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Local,
        Self::Remote,
        Self::Dynamic,
        Self::Active,
    ];

    pub fn key(self) -> SshTunnelsKey {
        match self {
            Self::All => SshTunnelsKey::FilterAll,
            Self::Local => SshTunnelsKey::FilterLocal,
            Self::Remote => SshTunnelsKey::FilterRemote,
            Self::Dynamic => SshTunnelsKey::FilterDynamic,
            Self::Active => SshTunnelsKey::FilterActive,
        }
    }

    pub fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub fn matches(self, spec: &TunnelSpec, state: &TunnelState) -> bool {
        match self {
            Self::All => true,
            Self::Local => matches!(spec, TunnelSpec::Local { .. }),
            Self::Remote => matches!(spec, TunnelSpec::Remote { .. }),
            Self::Dynamic => matches!(spec, TunnelSpec::Dynamic { .. }),
            Self::Active => state.is_running(),
        }
    }
}

/// Tunnel forwarding mode selector in the Create / Edit Tunnel form.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TunnelModeChoice {
    #[default]
    Local,
    Remote,
    Dynamic,
}

impl TunnelModeChoice {
    pub const ALL: [Self; 3] = [Self::Local, Self::Remote, Self::Dynamic];

    pub fn flag_label(self) -> &'static str {
        match self {
            Self::Local => "-L",
            Self::Remote => "-R",
            Self::Dynamic => "-D",
        }
    }

    pub fn key(self) -> SshTunnelsKey {
        match self {
            Self::Local => SshTunnelsKey::FilterLocal,
            Self::Remote => SshTunnelsKey::FilterRemote,
            Self::Dynamic => SshTunnelsKey::FilterDynamic,
        }
    }

    pub fn i18n_key(self) -> &'static str {
        self.key().key()
    }
}

/// Focusable text fields inside the inline Create / Edit Tunnel form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TunnelDraftField {
    Name,
    BindHost,
    LocalPort,
    TargetHost,
    TargetPort,
    Notes,
}

/// Editable draft state for creating or editing a [`TunnelConfig`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelEditorDraft {
    pub editing_id: Option<TunnelId>,
    pub mode: TunnelModeChoice,
    pub name: TextEditState,
    pub profile_id: Option<ProfileId>,
    pub bind_host: TextEditState,
    pub local_port: TextEditState,
    pub target_host: TextEditState,
    pub target_port: TextEditState,
    pub auto_start: bool,
    pub notes: TextEditState,
    pub focused_field: Option<TunnelDraftField>,
    pub validation_error: Option<String>,
}

impl TunnelEditorDraft {
    pub fn new_for_mode(mode: TunnelModeChoice, default_profile: Option<ProfileId>) -> Self {
        let (local_port, target_port) = match mode {
            TunnelModeChoice::Local => ("5432".to_string(), "5432".to_string()),
            TunnelModeChoice::Remote => ("8080".to_string(), "8080".to_string()),
            TunnelModeChoice::Dynamic => ("1080".to_string(), String::new()),
        };
        Self {
            editing_id: None,
            mode,
            name: TextEditState::default(),
            profile_id: default_profile,
            bind_host: TextEditState::new("127.0.0.1"),
            local_port: TextEditState::new(local_port),
            target_host: TextEditState::new("127.0.0.1"),
            target_port: TextEditState::new(target_port),
            auto_start: false,
            notes: TextEditState::default(),
            focused_field: Some(TunnelDraftField::Name),
            validation_error: None,
        }
    }

    pub fn from_config(cfg: &TunnelConfig) -> Self {
        let (mode, bind_host, local_port, target_host, target_port) = match &cfg.spec {
            TunnelSpec::Local {
                bind_host,
                local_port,
                remote_host,
                remote_port,
            } => (
                TunnelModeChoice::Local,
                bind_host.clone(),
                local_port.to_string(),
                remote_host.clone(),
                remote_port.to_string(),
            ),
            TunnelSpec::Remote {
                remote_bind_host,
                remote_port,
                local_host,
                local_port,
            } => (
                TunnelModeChoice::Remote,
                remote_bind_host.clone(),
                remote_port.to_string(),
                local_host.clone(),
                local_port.to_string(),
            ),
            TunnelSpec::Dynamic {
                bind_host,
                local_port,
            } => (
                TunnelModeChoice::Dynamic,
                bind_host.clone(),
                local_port.to_string(),
                "127.0.0.1".to_string(),
                String::new(),
            ),
        };
        Self {
            editing_id: Some(cfg.id.clone()),
            mode,
            name: TextEditState::new(cfg.name.clone()),
            profile_id: (!cfg.profile_id.as_str().is_empty()).then(|| cfg.profile_id.clone()),
            bind_host: TextEditState::new(bind_host),
            local_port: TextEditState::new(local_port),
            target_host: TextEditState::new(target_host),
            target_port: TextEditState::new(target_port),
            auto_start: cfg.auto_start,
            notes: TextEditState::new(cfg.notes.clone().unwrap_or_default()),
            focused_field: Some(TunnelDraftField::Name),
            validation_error: None,
        }
    }

    pub fn ordered_fields(&self) -> Vec<TunnelDraftField> {
        match self.mode {
            TunnelModeChoice::Dynamic => vec![
                TunnelDraftField::Name,
                TunnelDraftField::BindHost,
                TunnelDraftField::LocalPort,
                TunnelDraftField::Notes,
            ],
            TunnelModeChoice::Local | TunnelModeChoice::Remote => vec![
                TunnelDraftField::Name,
                TunnelDraftField::BindHost,
                TunnelDraftField::LocalPort,
                TunnelDraftField::TargetHost,
                TunnelDraftField::TargetPort,
                TunnelDraftField::Notes,
            ],
        }
    }

    pub fn set_mode(&mut self, mode: TunnelModeChoice) {
        self.mode = mode;
        if mode == TunnelModeChoice::Dynamic && self.local_port.text() == "5432" {
            self.local_port.set_text("1080");
        }
        if let Some(f) = self.focused_field
            && !self.ordered_fields().contains(&f)
        {
            self.focused_field = Some(TunnelDraftField::LocalPort);
        }
        self.validation_error = None;
    }

    pub fn field_value(&self, field: TunnelDraftField) -> &str {
        self.field_edit(field).text()
    }

    pub fn field_edit(&self, field: TunnelDraftField) -> &TextEditState {
        match field {
            TunnelDraftField::Name => &self.name,
            TunnelDraftField::BindHost => &self.bind_host,
            TunnelDraftField::LocalPort => &self.local_port,
            TunnelDraftField::TargetHost => &self.target_host,
            TunnelDraftField::TargetPort => &self.target_port,
            TunnelDraftField::Notes => &self.notes,
        }
    }

    pub fn field_edit_mut(&mut self, field: TunnelDraftField) -> &mut TextEditState {
        match field {
            TunnelDraftField::Name => &mut self.name,
            TunnelDraftField::BindHost => &mut self.bind_host,
            TunnelDraftField::LocalPort => &mut self.local_port,
            TunnelDraftField::TargetHost => &mut self.target_host,
            TunnelDraftField::TargetPort => &mut self.target_port,
            TunnelDraftField::Notes => &mut self.notes,
        }
    }

    pub fn set_field_selection(
        &mut self,
        field: TunnelDraftField,
        anchor: Option<usize>,
        cursor: usize,
    ) {
        self.focused_field = Some(field);
        self.field_edit_mut(field).set_selection(anchor, cursor);
    }

    pub fn invalid_field(&self) -> Option<TunnelDraftField> {
        match self.validation_error.as_deref()? {
            "ssh_tunnels.err.name_required" => Some(TunnelDraftField::Name),
            "ssh_tunnels.err.invalid_local_port" => Some(TunnelDraftField::LocalPort),
            "ssh_tunnels.err.invalid_target_host" => Some(TunnelDraftField::TargetHost),
            "ssh_tunnels.err.invalid_target_port" => Some(TunnelDraftField::TargetPort),
            _ => None,
        }
    }

    fn clamp_field_len(field: TunnelDraftField, edit: &mut TextEditState) {
        let is_port = matches!(
            field,
            TunnelDraftField::LocalPort | TunnelDraftField::TargetPort
        );
        if is_port && edit.len() > 5 {
            let trimmed: String = edit.text().chars().take(5).collect();
            edit.sync_text(&trimmed);
        } else if !is_port && edit.len() > 256 {
            let mut end = 256;
            while end > 0 && !edit.text().is_char_boundary(end) {
                end -= 1;
            }
            let trimmed = edit.text()[..end].to_string();
            edit.sync_text(&trimmed);
        }
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let is_port = matches!(
            field,
            TunnelDraftField::LocalPort | TunnelDraftField::TargetPort
        );
        let edit = self.field_edit_mut(field);
        let sel_len = edit.selection_range().map_or(0, |r| r.len());
        let base_len = edit.len().saturating_sub(sel_len);
        let filtered: String = if is_port {
            let take = 5usize.saturating_sub(base_len);
            text.chars()
                .filter(char::is_ascii_digit)
                .take(take)
                .collect()
        } else {
            if base_len >= 256 {
                return false;
            }
            text.chars()
                .filter(|c| *c != '\r' && *c != '\n' && *c != '\0' && !c.is_control())
                .collect()
        };
        if filtered.is_empty() {
            return false;
        }
        let changed = edit.insert_str(&filtered);
        Self::clamp_field_len(field, edit);
        if changed {
            self.validation_error = None;
        }
        changed
    }

    pub fn handle_keystroke(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        cx: &mut gpui_kit::App,
    ) -> TextEditOutcome {
        let Some(field) = self.focused_field else {
            return TextEditOutcome::Ignored;
        };
        let is_port = matches!(
            field,
            TunnelDraftField::LocalPort | TunnelDraftField::TargetPort
        );
        let edit = self.field_edit_mut(field);
        let outcome = if is_port {
            edit.handle_keystroke_with_filter(keystroke, cx, false, |c| c.is_ascii_digit())
        } else {
            edit.handle_keystroke(keystroke, cx, false)
        };
        if outcome.text_changed() {
            Self::clamp_field_len(field, edit);
            self.validation_error = None;
        }
        outcome
    }

    pub fn copy_focused_selection(&self) -> Option<String> {
        let field = self.focused_field?;
        Some(self.field_edit(field).copy_text(false).unwrap_or_default())
    }

    pub fn backspace(&mut self) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let removed = self.field_edit_mut(field).backspace();
        if removed {
            self.validation_error = None;
        }
        removed
    }

    pub fn clear_focused(&mut self) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let target = self.field_edit_mut(field);
        if target.is_empty() {
            return false;
        }
        target.clear();
        self.validation_error = None;
        true
    }

    pub fn cycle_focus(&mut self, backwards: bool) {
        let fields = self.ordered_fields();
        let next = match self
            .focused_field
            .and_then(|f| fields.iter().position(|x| *x == f))
        {
            Some(idx) => {
                if backwards {
                    fields[(idx + fields.len() - 1) % fields.len()]
                } else {
                    fields[(idx + 1) % fields.len()]
                }
            }
            None => fields[0],
        };
        self.focused_field = Some(next);
    }

    /// Validates draft fields and returns a [`TunnelConfig`] (or an i18n error key on failure).
    pub fn build_config(&self) -> Result<TunnelConfig, &'static str> {
        let name = self.name.text().trim();
        if name.is_empty() {
            return Err("ssh_tunnels.err.name_required");
        }
        let Some(profile_id) = self.profile_id.clone() else {
            return Err("ssh_tunnels.err.host_required");
        };
        let bind_host = {
            let trimmed = self.bind_host.text().trim();
            if trimmed.is_empty() {
                "127.0.0.1".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let local_port = self
            .local_port
            .text()
            .trim()
            .parse::<u16>()
            .map_err(|_| "ssh_tunnels.err.invalid_local_port")?;

        let spec = match self.mode {
            TunnelModeChoice::Local => {
                let target_host = self.target_host.text().trim();
                if target_host.is_empty() {
                    return Err("ssh_tunnels.err.invalid_target_host");
                }
                let target_port = self
                    .target_port
                    .text()
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or("ssh_tunnels.err.invalid_target_port")?;
                TunnelSpec::Local {
                    bind_host,
                    local_port,
                    remote_host: target_host.to_string(),
                    remote_port: target_port,
                }
            }
            TunnelModeChoice::Remote => {
                let target_host = self.target_host.text().trim();
                if target_host.is_empty() {
                    return Err("ssh_tunnels.err.invalid_target_host");
                }
                let target_port = self
                    .target_port
                    .text()
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or("ssh_tunnels.err.invalid_target_port")?;
                TunnelSpec::Remote {
                    remote_bind_host: bind_host,
                    remote_port: local_port,
                    local_host: target_host.to_string(),
                    local_port: target_port,
                }
            }
            TunnelModeChoice::Dynamic => TunnelSpec::Dynamic {
                bind_host,
                local_port,
            },
        };

        let notes = {
            let trimmed = self.notes.text().trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };

        Ok(TunnelConfig {
            id: self.editing_id.clone().unwrap_or_default(),
            name: name.to_string(),
            profile_id,
            spec,
            auto_start: self.auto_start,
            notes,
        })
    }
}

/// Point-in-time per-tunnel runtime status, traffic counters, and port conflict hint.
#[derive(Clone, Debug)]
pub struct TunnelTrafficView {
    pub state: TunnelState,
    pub stats: TunnelStatsSnapshot,
    pub conflict: Option<PortConflictHint>,
    pub bound_session_id: Option<SessionId>,
    pub is_standalone: bool,
}

impl Default for TunnelTrafficView {
    fn default() -> Self {
        Self {
            state: TunnelState::Stopped,
            stats: TunnelStatsSnapshot::default(),
            conflict: None,
            bound_session_id: None,
            is_standalone: false,
        }
    }
}

/// Summary KPIs across all configured SSH tunnels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TunnelAggregateStats {
    pub active_count: usize,
    pub total_count: usize,
    pub total_tx_bps: u64,
    pub total_rx_bps: u64,
    pub total_tx_bytes: u64,
    pub total_rx_bytes: u64,
    pub active_connections: u32,
    pub conflict_count: usize,
}

/// Transient feedback banner shown at the top of the SSH Tunnels page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageNoticeBanner {
    pub message: String,
    pub is_error: bool,
}

/// Local UI state owned by [`crate::SshTunnelsUiPlugin`] on the GPUI thread.
#[derive(Default)]
pub struct TunnelsUiState {
    pub filter: TunnelFilter,
    pub draft: Option<TunnelEditorDraft>,
    /// Retained snapshot of the most recently dismissed draft so the editor drawer can animate
    /// closed smoothly without blanking form fields mid-exit.
    pub closing_draft: Option<TunnelEditorDraft>,
    pub banner: Option<PageNoticeBanner>,
    pub quick: QuickForwardDraft,
}

/// Thread-safe orchestration state shared between [`crate::SshTunnelsPlugin`] (zero-UI lifecycle),
/// [`crate::SshTunnelsUiPlugin`] (GPUI foreground thread), and the background 1s traffic sampler.
pub struct TunnelsSharedState {
    manager: Arc<TunnelManager>,
    session_registry: Arc<SshSessionRegistry>,
    runtime: RwLock<Option<tokio::runtime::Handle>>,
    shared_ssh_profiles: RwLock<Option<Arc<RwLock<Vec<SshProfile>>>>>,
    ssh_jump_provider: RwLock<Option<Arc<dyn SshJumpTunnelProvider>>>,
    quick_tunnels: RwLock<Vec<QuickTunnelEntry>>,
    quick_seq: AtomicU64,
    quick_epoch: AtomicU64,
    pending_clipboard: Mutex<Option<String>>,
    quick_toast: RwLock<Option<QuickTunnelToast>>,
    fallback_runtime: Mutex<Option<tokio::runtime::Runtime>>,
    config: RwLock<TunnelsPluginConfig>,
    config_root: RwLock<Option<PathBuf>>,
    ssh_config_path_override: RwLock<Option<PathBuf>>,
    known_profiles: RwLock<Vec<SshProfile>>,
    traffic: RwLock<HashMap<TunnelId, TunnelTrafficView>>,
    bindings: RwLock<HashMap<TunnelId, (Option<SessionId>, bool)>>,
    pending_ops: RwLock<HashSet<TunnelId>>,
    aggregate: RwLock<TunnelAggregateStats>,
    ui_revision: AtomicU64,
    ui_notify: Arc<Notify>,
    sampler_wake: Arc<Notify>,
    page_open: AtomicBool,
    running: AtomicBool,
    sampler_stop: Mutex<Option<watch::Sender<bool>>>,
}

impl Default for TunnelsSharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TunnelsSharedState {
    fn drop(&mut self) {
        if let Some(rt) = self.fallback_runtime.get_mut().take() {
            // If the last `Arc<TunnelsSharedState>` is released by a task running on the
            // fallback Tokio runtime itself, blocking `Runtime::drop` panics; shut down
            // in the background instead.
            if tokio::runtime::Handle::try_current().is_ok() {
                rt.shutdown_background();
            } else {
                drop(rt);
            }
        }
    }
}

impl TunnelsSharedState {
    pub fn new() -> Self {
        Self::with_dependencies(
            Arc::new(TunnelManager::new()),
            Arc::clone(SshSessionRegistry::global()),
        )
    }

    pub fn with_dependencies(
        manager: Arc<TunnelManager>,
        session_registry: Arc<SshSessionRegistry>,
    ) -> Self {
        Self {
            manager,
            session_registry,
            runtime: RwLock::new(None),
            shared_ssh_profiles: RwLock::new(None),
            ssh_jump_provider: RwLock::new(None),
            quick_tunnels: RwLock::new(Vec::new()),
            quick_seq: AtomicU64::new(1),
            quick_epoch: AtomicU64::new(0),
            pending_clipboard: Mutex::new(None),
            quick_toast: RwLock::new(None),
            fallback_runtime: Mutex::new(None),
            config: RwLock::new(TunnelsPluginConfig::default()),
            config_root: RwLock::new(None),
            ssh_config_path_override: RwLock::new(None),
            known_profiles: RwLock::new(Vec::new()),
            traffic: RwLock::new(HashMap::new()),
            bindings: RwLock::new(HashMap::new()),
            pending_ops: RwLock::new(HashSet::new()),
            aggregate: RwLock::new(TunnelAggregateStats::default()),
            ui_revision: AtomicU64::new(1),
            ui_notify: Arc::new(Notify::new()),
            sampler_wake: Arc::new(Notify::new()),
            page_open: AtomicBool::new(false),
            running: AtomicBool::new(false),
            sampler_stop: Mutex::new(None),
        }
    }

    #[inline]
    pub fn manager(&self) -> &Arc<TunnelManager> {
        &self.manager
    }

    #[inline]
    pub fn session_registry(&self) -> &Arc<SshSessionRegistry> {
        &self.session_registry
    }

    #[inline]
    pub fn ui_revision(&self) -> u64 {
        self.ui_revision.load(Ordering::Acquire)
    }

    #[inline]
    pub fn ui_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.ui_notify)
    }

    #[inline]
    pub fn bump_revision(&self) {
        self.ui_revision.fetch_add(1, Ordering::Release);
        self.ui_notify.notify_waiters();
    }

    #[inline]
    pub fn is_page_open(&self) -> bool {
        self.page_open.load(Ordering::Acquire)
    }

    /// Updates whether the SSH Tunnels workspace tab is currently visible.
    ///
    /// Proactive local TCP port conflict probing for stopped tunnels only runs while the page
    /// is visible; opening the page wakes the background sampler immediately.
    pub fn set_page_open(&self, open: bool) {
        let prev = self.page_open.swap(open, Ordering::AcqRel);
        if open && !prev {
            self.sampler_wake.notify_one();
        }
    }

    #[inline]
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn config(&self) -> TunnelsPluginConfig {
        self.config.read().clone()
    }

    pub fn set_config(&self, cfg: TunnelsPluginConfig) {
        let has_tunnels = !cfg.tunnels.is_empty();
        *self.config.write() = cfg;
        if has_tunnels {
            self.sampler_wake.notify_one();
        }
        self.bump_revision();
    }

    pub fn update_config(&self, f: impl FnOnce(&mut TunnelsPluginConfig)) -> TunnelsPluginConfig {
        let mut guard = self.config.write();
        f(&mut guard);
        guard.stats_interval_ms = guard.stats_interval_ms.clamp(500, 5_000);
        let next = guard.clone();
        drop(guard);
        self.sampler_wake.notify_one();
        self.bump_revision();
        next
    }

    pub fn set_config_root(&self, root: PathBuf) {
        *self.config_root.write() = Some(root);
    }

    pub fn set_ssh_config_path_override(&self, path: Option<PathBuf>) {
        *self.ssh_config_path_override.write() = path;
    }

    pub fn set_known_profiles(&self, profiles: Vec<SshProfile>) {
        *self.known_profiles.write() = profiles;
        self.bump_revision();
    }

    pub fn known_profiles(&self) -> Vec<SshProfile> {
        self.known_profiles.read().clone()
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if self.runtime.read().is_none()
            && let Some(rt) = services.get::<AsyncRuntimeService>()
        {
            *self.runtime.write() = Some(rt.handle().clone());
        }
        if self.shared_ssh_profiles.read().is_none()
            && let Some(profiles) = services.get::<RwLock<Vec<SshProfile>>>()
        {
            *self.shared_ssh_profiles.write() = Some(profiles);
        }
        let live_jump = services
            .get::<Arc<dyn SshJumpTunnelProvider>>()
            .map(|svc| Arc::clone(svc.as_ref()))
            .filter(|provider| provider.is_available());
        let needs_jump_update = {
            let cur = self.ssh_jump_provider.read();
            match (cur.as_ref(), live_jump.as_ref()) {
                (None, None) => false,
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                _ => true,
            }
        };
        if needs_jump_update {
            *self.ssh_jump_provider.write() = live_jump;
        }
    }

    /// Returns `true` when `pawsh.ssh`'s `SshJumpTunnelProvider` is active and ready.
    pub fn is_ssh_jump_available(&self) -> bool {
        self.ssh_jump_provider
            .read()
            .as_ref()
            .is_some_and(|provider| provider.is_available())
    }

    /// Returns saved/imported SSH hosts exposed by `SshJumpTunnelProvider`.
    pub fn jump_hosts(&self) -> Vec<SshJumpHostSummary> {
        self.ssh_jump_provider
            .read()
            .as_ref()
            .filter(|provider| provider.is_available())
            .map_or_else(Vec::new, |provider| provider.list_hosts())
    }

    /// Snapshots currently active/starting ephemeral quick-template tunnels.
    pub fn quick_tunnels_snapshot(&self) -> Vec<QuickTunnelSnapshot> {
        self.quick_tunnels
            .read()
            .iter()
            .filter(|entry| entry.is_alive())
            .map(QuickTunnelEntry::snapshot)
            .collect()
    }

    pub fn quick_toast(&self) -> Option<QuickTunnelToast> {
        self.quick_toast.read().clone()
    }

    pub fn set_quick_toast(&self, toast: Option<QuickTunnelToast>) {
        *self.quick_toast.write() = toast;
        self.bump_revision();
    }

    pub fn take_pending_clipboard(&self) -> Option<String> {
        self.pending_clipboard.lock().take()
    }

    /// Launches a one-click ephemeral `-L` forward via `SshJumpTunnelProvider`, copies the bound
    /// `127.0.0.1:<port>` endpoint to the clipboard, and surfaces a bilingual confirmation toast.
    pub fn launch_quick_template_async(
        self: &Arc<Self>,
        kind: QuickPortTemplateKind,
        preferred_ssh_host_id: Option<&str>,
        remote_host: &str,
        remote_port: u16,
    ) {
        let locale = pawsh_core::current_locale();
        let Some(provider) = self
            .ssh_jump_provider
            .read()
            .as_ref()
            .filter(|p| p.is_available())
            .cloned()
        else {
            self.set_quick_toast(Some(QuickTunnelToast {
                title: SshTunnelsKey::QuickToastErrorTitle
                    .resolve(locale)
                    .to_string(),
                message: SshTunnelsKey::QuickErrSshDisabled
                    .resolve(locale)
                    .to_string(),
                copy_endpoint: None,
                is_error: true,
            }));
            return;
        };

        let hosts = provider.list_hosts();
        let chosen = preferred_ssh_host_id
            .and_then(|id| hosts.iter().find(|h| h.id == id))
            .or_else(|| hosts.first())
            .cloned();

        let Some(host_summary) = chosen else {
            self.set_quick_toast(Some(QuickTunnelToast {
                title: SshTunnelsKey::QuickToastErrorTitle
                    .resolve(locale)
                    .to_string(),
                message: SshTunnelsKey::QuickErrNoHost.resolve(locale).to_string(),
                copy_endpoint: None,
                is_error: true,
            }));
            return;
        };

        let clean_host = remote_host.trim().to_string();
        if clean_host.is_empty()
            || clean_host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || remote_port == 0
        {
            self.set_quick_toast(Some(QuickTunnelToast {
                title: SshTunnelsKey::QuickToastErrorTitle
                    .resolve(locale)
                    .to_string(),
                message: SshTunnelsKey::QuickErrInvalidTarget
                    .resolve(locale)
                    .to_string(),
                copy_endpoint: None,
                is_error: true,
            }));
            return;
        }

        let seq = self.quick_seq.fetch_add(1, Ordering::AcqRel);
        let entry_id = format!("quick-{}-{seq}", kind.purpose_tag());
        let launch_epoch = self.quick_epoch.load(Ordering::Acquire);
        let was_running = self.is_running();
        let cancel = Arc::new(Notify::new());
        self.quick_tunnels.write().push(QuickTunnelEntry {
            id: entry_id.clone(),
            kind,
            ssh_host_id: host_summary.id.clone(),
            ssh_host_label: host_summary.name.clone(),
            remote_host: clean_host.clone(),
            remote_port,
            local_port: None,
            starting: true,
            reused_live_session: false,
            cancel: Arc::clone(&cancel),
            handle: None,
        });
        self.sample_with_conflict_probe_inner(false, false);
        self.bump_revision();

        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            let req = EphemeralTunnelRequest::new(host_summary.id, clean_host, remote_port)
                .with_timeout(Duration::from_secs(15))
                .with_purpose(kind.purpose_tag());
            let open_res = provider.open_tunnel(req, Some(cancel)).await;
            let still_active = shared.quick_epoch.load(Ordering::Acquire) == launch_epoch
                && (!was_running || shared.is_running());

            match open_res {
                Ok(tunnel_handle) => {
                    let local_port = tunnel_handle.local_addr.port();
                    let endpoint = QuickPortTemplateKind::format_clipboard_endpoint(local_port);
                    let host_label = tunnel_handle.ssh_host_label.clone();
                    let reused = tunnel_handle.reused_live_session;
                    let mut installed = false;
                    if still_active {
                        let mut guard = shared.quick_tunnels.write();
                        if let Some(slot) = guard.iter_mut().find(|e| e.id == entry_id) {
                            slot.local_port = Some(local_port);
                            slot.starting = false;
                            slot.reused_live_session = reused;
                            slot.ssh_host_label.clone_from(&host_label);
                            slot.handle = Some(tunnel_handle);
                            installed = true;
                        }
                    }
                    // Commit aggregate stats and confirmation toast BEFORE publishing
                    // `pending_clipboard` and bumping `ui_revision`, so any observer that
                    // consumes the clipboard endpoint or wakes on `ui_notify` always sees
                    // consistent active tunnel counts, toast state, and clipboard payload.
                    shared.sample_with_conflict_probe_inner(false, false);
                    if installed {
                        let loc = pawsh_core::current_locale();
                        let tpl_name = kind.key().resolve(loc);
                        let toast = QuickTunnelToast {
                            title: SshTunnelsKey::quick_toast_ready_title(tpl_name)
                                .format_static(loc),
                            message: SshTunnelsKey::quick_toast_ready_body(&endpoint, &host_label)
                                .format_static(loc),
                            copy_endpoint: Some(endpoint.clone()),
                            is_error: false,
                        };
                        if shared.quick_epoch.load(Ordering::Acquire) == launch_epoch
                            && (!was_running || shared.is_running())
                        {
                            *shared.quick_toast.write() = Some(toast);
                            *shared.pending_clipboard.lock() = Some(endpoint);
                        }
                    }
                }
                Err(err) => {
                    let was_present = {
                        let mut guard = shared.quick_tunnels.write();
                        let before = guard.len();
                        guard.retain(|e| e.id != entry_id);
                        guard.len() < before
                    };
                    shared.sample_with_conflict_probe_inner(false, false);
                    if was_present
                        && still_active
                        && !matches!(err, SshJumpTunnelError::Cancelled)
                        && shared.quick_epoch.load(Ordering::Acquire) == launch_epoch
                        && (!was_running || shared.is_running())
                    {
                        let loc = pawsh_core::current_locale();
                        *shared.quick_toast.write() = Some(QuickTunnelToast {
                            title: SshTunnelsKey::QuickToastErrorTitle.resolve(loc).to_string(),
                            message: localize_jump_tunnel_error(&err, loc),
                            copy_endpoint: None,
                            is_error: true,
                        });
                    }
                }
            }
            shared.bump_revision();
        });
    }

    /// Deterministically stops a single ephemeral quick tunnel by ID (dropping its RAII handle).
    pub fn stop_quick_tunnel(&self, id: &str) -> bool {
        let removed: Option<QuickTunnelEntry> = {
            let mut guard = self.quick_tunnels.write();
            guard
                .iter()
                .position(|e| e.id == id)
                .map(|idx| guard.remove(idx))
        };
        if let Some(entry) = removed {
            drop(entry);
            self.sample_with_conflict_probe_inner(false, false);
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Deterministically stops every active ephemeral quick tunnel (dropping all RAII handles).
    pub fn stop_all_quick_tunnels(&self) {
        let drained: Vec<QuickTunnelEntry> = self.quick_tunnels.write().drain(..).collect();
        drop(drained);
        self.sample_with_conflict_probe_inner(false, false);
        self.bump_revision();
    }

    pub fn set_runtime_handle(&self, handle: tokio::runtime::Handle) {
        *self.runtime.write() = Some(handle);
    }

    /// Resolves Core's shared Tokio handle or lazily creates a tiny single-threaded fallback runtime.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        let handle = self.runtime.read().clone();
        if let Some(handle) = handle {
            return handle;
        }
        if let Ok(current) = tokio::runtime::Handle::try_current() {
            return current;
        }
        let mut fallback = self.fallback_runtime.lock();
        if let Some(ref rt) = *fallback {
            return rt.handle().clone();
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pawsh-ssh-tunnels")
            .enable_all()
            .build()
            .expect("create fallback tokio runtime for pawsh-plugin-ssh-tunnels");
        let handle = rt.handle().clone();
        *fallback = Some(rt);
        handle
    }

    /// Starts the on-demand background traffic & conflict sampler loop (idempotent).
    ///
    /// Performs zero synchronous disk I/O on the UI thread, parks completely idle on a `Notify`
    /// when `config.tunnels` is empty, and only probes stopped-tunnel local port conflicts when
    /// the SSH Tunnels page is open.
    pub fn start_sampler(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }

        let (stop_tx, mut stop_rx) = watch::channel(false);
        *self.sampler_stop.lock() = Some(stop_tx);

        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            // Hydrate known profiles off the UI thread once on startup (zero disk I/O when
            // `pawsh.ssh`'s shared profile snapshot service is available).
            let init_shared = Arc::clone(&shared);
            let _ = tokio::task::spawn_blocking(move || {
                init_shared.refresh_known_profiles_from_shared_or_disk();
            })
            .await;

            loop {
                if !shared.is_running() {
                    break;
                }
                let has_tunnels = !shared.config.read().tunnels.is_empty()
                    || !shared.quick_tunnels.read().is_empty();
                if !has_tunnels {
                    // Park with 0 wakeups/sec until tunnels are added or plugin shuts down.
                    let woken = shared.sampler_wake.notified();
                    tokio::select! {
                        biased;
                        () = wait_watch_true(&mut stop_rx) => break,
                        () = woken => {}
                    }
                    continue;
                }

                let probe_conflicts = shared.is_page_open();
                shared.sample_with_conflict_probe(probe_conflicts);

                let interval = Duration::from_millis(shared.config.read().stats_interval_ms);
                let woken = shared.sampler_wake.notified();
                tokio::select! {
                    biased;
                    () = wait_watch_true(&mut stop_rx) => break,
                    () = woken => {}
                    () = tokio::time::sleep(interval) => {}
                }
            }
        });
    }

    /// Stops the background sampler and shuts down all active tunnels cleanly.
    pub fn stop_all_and_shutdown(&self) {
        self.running.store(false, Ordering::Release);
        self.quick_epoch.fetch_add(1, Ordering::AcqRel);
        self.sampler_wake.notify_waiters();
        let stop_tx = self.sampler_stop.lock().take();
        if let Some(stop_tx) = stop_tx {
            let _ = stop_tx.send(true);
        }
        let manager = Arc::clone(&self.manager);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            manager.stop_all().await;
        });
        self.bindings.write().clear();
        self.pending_ops.write().clear();
        self.stop_all_quick_tunnels();
        *self.quick_toast.write() = None;
        *self.pending_clipboard.lock() = None;
        *self.ssh_jump_provider.write() = None;
        self.bump_revision();
    }

    /// Refreshes known SSH profiles without blocking the caller's thread when possible:
    /// reads immediately in-memory if `pawsh.ssh` registered a shared profile snapshot service,
    /// otherwise offloads `config.toml` + `~/.ssh/config` reading onto Tokio's blocking pool.
    pub fn refresh_known_profiles_async(self: &Arc<Self>) {
        if self.try_refresh_from_shared_service() {
            return;
        }
        let shared = Arc::clone(self);
        self.tokio_handle().spawn_blocking(move || {
            shared.refresh_known_profiles();
        });
    }

    fn try_refresh_from_shared_service(&self) -> bool {
        if self.ssh_config_path_override.read().is_some() {
            return false;
        }
        let Some(shared_profiles) = self.shared_ssh_profiles.read().clone() else {
            return false;
        };
        let mut merged: Vec<SshProfile> = Vec::new();
        let mut seen_ids: HashSet<ProfileId> = HashSet::new();
        for live in self.session_registry.list() {
            let p = live.profile().clone();
            if seen_ids.insert(p.id.clone()) {
                merged.push(p);
            }
        }
        for p in shared_profiles.read().iter() {
            if seen_ids.insert(p.id.clone()) {
                merged.push(p.clone());
            }
        }
        if *self.known_profiles.read() != merged {
            *self.known_profiles.write() = merged;
            self.bump_revision();
        }
        true
    }

    fn refresh_known_profiles_from_shared_or_disk(&self) {
        if self.try_refresh_from_shared_service() {
            return;
        }
        self.refresh_known_profiles();
    }

    /// Merges SSH profiles from:
    /// 1. Live sessions in `SshSessionRegistry`
    /// 2. Shared in-memory profiles from `pawsh.ssh` (when registered in `ServiceRegistry`),
    ///    otherwise saved hosts in `<config_root>/config.toml` + `~/.ssh/config`.
    pub fn refresh_known_profiles(&self) {
        if self.try_refresh_from_shared_service() {
            return;
        }

        let mut merged: Vec<SshProfile> = Vec::new();
        let mut seen_ids: HashSet<ProfileId> = HashSet::new();

        // 1. Live connected sessions first.
        for live in self.session_registry.list() {
            let p = live.profile().clone();
            if seen_ids.insert(p.id.clone()) {
                merged.push(p);
            }
        }

        // 2. Saved Pawsh SSH hosts from `config.toml` (read-only fallback when `pawsh.ssh` service unavailable).
        let config_root = self.config_root.read().clone();
        if let Some(root) = config_root {
            for p in load_saved_ssh_profiles_from_config_root(&root) {
                if seen_ids.insert(p.id.clone()) {
                    merged.push(p);
                }
            }
        }

        // 3. `~/.ssh/config` (or test override).
        let ssh_cfg_override = self.ssh_config_path_override.read().clone();
        let imported = match ssh_cfg_override {
            Some(path) => SshConfigLoader::load_from_path(&path).unwrap_or_default(),
            None => SshConfigLoader::load_default().unwrap_or_default(),
        };
        for p in imported {
            if seen_ids.insert(p.id.clone()) {
                merged.push(p);
            }
        }

        *self.known_profiles.write() = merged;
        self.bump_revision();
    }

    /// Imports `LocalForward`, `RemoteForward`, and `DynamicForward` rules from `~/.ssh/config`
    /// and saved `SshProfile.tunnels`, skipping duplicates that match an existing `(profile_id, spec)`.
    ///
    /// Returns `(imported_count, updated_config)`.
    pub fn import_tunnels_from_ssh_sources(&self) -> (usize, TunnelsPluginConfig) {
        self.refresh_known_profiles();
        let profiles = self.known_profiles();
        let mut imported = 0usize;
        let updated = self.update_config(|cfg| {
            for profile in &profiles {
                for raw_tunnel in &profile.tunnels {
                    let already_exists = cfg.tunnels.iter().any(|existing| {
                        existing.profile_id == profile.id && existing.spec == raw_tunnel.spec
                    });
                    if already_exists {
                        continue;
                    }
                    let mut entry = raw_tunnel.clone();
                    entry.profile_id = profile.id.clone();
                    if entry.name.trim().is_empty() {
                        entry.name =
                            format!("{} ({})", profile.display_name(), entry.spec.flag_label());
                    }
                    cfg.tunnels.push(entry);
                    imported += 1;
                }
            }
        });
        self.sample_once();
        (imported, updated)
    }

    /// Finds the display name of an SSH profile by `profile_id` (falling back to slug).
    pub fn profile_display_label(&self, profile_id: &ProfileId) -> Option<(String, bool)> {
        let is_live = !self.session_registry.find_by_profile(profile_id).is_empty();
        if let Some(p) = self
            .known_profiles
            .read()
            .iter()
            .find(|p| &p.id == profile_id)
        {
            return Some((
                format!("{} ({})", p.display_name(), p.display_address()),
                is_live,
            ));
        }
        if let Some(live) = self
            .session_registry
            .find_by_profile(profile_id)
            .into_iter()
            .next()
        {
            let p = live.profile();
            return Some((
                format!("{} ({})", p.display_name(), p.display_address()),
                true,
            ));
        }
        None
    }

    /// Returns whether a live connected SSH session exists for `profile_id`.
    pub fn has_live_session_for_profile(&self, profile_id: &ProfileId) -> bool {
        !self.session_registry.find_by_profile(profile_id).is_empty()
    }

    /// Snapshots traffic counters & rates from [`TunnelManager`] and proactively probes local ports
    /// for `-L` and `-D` conflicts when `proactive_conflict_probe` is enabled.
    pub fn sample_once(&self) {
        self.sample_with_conflict_probe(true);
    }

    /// Snapshots traffic counters & rates from [`TunnelManager`], probing stopped local ports only
    /// when `allow_stopped_conflict_probe` AND `cfg.proactive_conflict_probe` are both true.
    pub fn sample_with_conflict_probe(&self, allow_stopped_conflict_probe: bool) {
        self.sample_with_conflict_probe_inner(allow_stopped_conflict_probe, true);
    }

    fn sample_with_conflict_probe_inner(
        &self,
        allow_stopped_conflict_probe: bool,
        notify_on_change: bool,
    ) {
        let cfg = self.config.read().clone();
        let bindings = self.bindings.read().clone();
        let pending = self.pending_ops.read().clone();

        // Collect all currently running local binds so stopped tunnels see Pawsh-owned conflicts too.
        let active_local_binds: Vec<(String, String, u16)> =
            if allow_stopped_conflict_probe && cfg.proactive_conflict_probe {
                cfg.tunnels
                    .iter()
                    .filter_map(|t| {
                        let TunnelState::Active { bound_port } = self.manager.state(&t.id) else {
                            return None;
                        };
                        let (bh, _) = t.spec.local_bind()?;
                        Some((t.name.clone(), bh.to_string(), bound_port))
                    })
                    .collect()
            } else {
                Vec::new()
            };

        // Prune any ephemeral quick tunnels closed externally (e.g. pawsh.ssh hot-disabled).
        let (quick_total, quick_active) = {
            let mut q = self.quick_tunnels.write();
            q.retain(QuickTunnelEntry::is_alive);
            let total = q.len();
            let active = q
                .iter()
                .filter(|e| !e.starting && e.local_port.is_some())
                .count();
            (total, active)
        };

        let mut next_traffic: HashMap<TunnelId, TunnelTrafficView> =
            HashMap::with_capacity(cfg.tunnels.len());
        let mut agg = TunnelAggregateStats {
            active_count: quick_active,
            total_count: cfg.tunnels.len() + quick_total,
            ..Default::default()
        };

        for tunnel in &cfg.tunnels {
            let state = if pending.contains(&tunnel.id) {
                TunnelState::Starting
            } else {
                self.manager.state(&tunnel.id)
            };

            let stats = self.manager.snapshot_stats(&tunnel.id).unwrap_or_default();

            let conflict = match &state {
                TunnelState::Error { conflict, .. } => conflict.clone(),
                TunnelState::Stopped
                    if allow_stopped_conflict_probe && cfg.proactive_conflict_probe =>
                {
                    if let Some((bh, lp)) = tunnel.spec.local_bind() {
                        probe_local_port_conflict(bh, lp, Some(&active_local_binds))
                    } else {
                        None
                    }
                }
                _ => None,
            };

            if state.is_running() {
                agg.active_count += 1;
                agg.total_tx_bps = agg.total_tx_bps.saturating_add(stats.tx_bytes_per_sec);
                agg.total_rx_bps = agg.total_rx_bps.saturating_add(stats.rx_bytes_per_sec);
                agg.total_tx_bytes = agg.total_tx_bytes.saturating_add(stats.bytes_tx);
                agg.total_rx_bytes = agg.total_rx_bytes.saturating_add(stats.bytes_rx);
                agg.active_connections = agg
                    .active_connections
                    .saturating_add(stats.active_connections);
            }
            if conflict.is_some() {
                agg.conflict_count += 1;
            }

            let (bound_session_id, is_standalone) =
                bindings.get(&tunnel.id).copied().unwrap_or((None, false));

            next_traffic.insert(
                tunnel.id.clone(),
                TunnelTrafficView {
                    state,
                    stats,
                    conflict,
                    bound_session_id,
                    is_standalone,
                },
            );
        }

        let prev_agg = *self.aggregate.read();
        let changed = prev_agg != agg
            || prev_agg.active_count > 0
            || self.traffic.read().len() != next_traffic.len();

        *self.traffic.write() = next_traffic;
        *self.aggregate.write() = agg;
        if notify_on_change && changed {
            self.bump_revision();
        }
    }

    pub fn traffic_for(&self, id: &TunnelId) -> TunnelTrafficView {
        self.traffic.read().get(id).cloned().unwrap_or_default()
    }

    pub fn aggregate_stats(&self) -> TunnelAggregateStats {
        *self.aggregate.read()
    }

    /// Resolves the best connected [`LiveSshSession`] for `profile_id` (preferring `bound_session`
    /// if it matches `profile_id`).
    pub fn resolve_live_session(
        &self,
        profile_id: &ProfileId,
        preferred_session: Option<SessionId>,
    ) -> Option<LiveSshSession> {
        if let Some(sid) = preferred_session
            && let Some(live) = self.session_registry.get(sid)
            && live.is_connected()
            && (profile_id.as_str().is_empty() || &live.profile().id == profile_id)
        {
            return Some(live);
        }
        self.session_registry
            .find_by_profile(profile_id)
            .into_iter()
            .next()
    }

    /// One-click toggle for `id` executed asynchronously on the Tokio runtime:
    /// - Stops if running
    /// - Otherwise binds to a matching live [`LiveSshSession`], or connects standalone via `SshClient::connect`.
    pub fn toggle_tunnel_async(
        self: &Arc<Self>,
        id: TunnelId,
        preferred_session: Option<SessionId>,
    ) {
        let Some(tunnel_cfg) = self
            .config
            .read()
            .tunnels
            .iter()
            .find(|t| t.id == id)
            .cloned()
        else {
            return;
        };

        if !self.pending_ops.write().insert(id.clone()) {
            return;
        }
        self.sample_once();

        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            if shared.manager.is_running(&id) {
                shared.manager.stop_tunnel(&id).await;
                shared.bindings.write().remove(&id);
            } else if let Some(live) =
                shared.resolve_live_session(&tunnel_cfg.profile_id, preferred_session)
            {
                let sid = live.session_id();
                match shared.manager.start_tunnel(tunnel_cfg, live).await {
                    Ok(_) => {
                        shared
                            .bindings
                            .write()
                            .insert(id.clone(), (Some(sid), false));
                    }
                    Err(err) => {
                        tracing::warn!(%id, %err, "failed to start SSH tunnel on live session");
                    }
                }
            } else {
                // Standalone fallback via `SshClient::connect`.
                let profile = shared
                    .known_profiles
                    .read()
                    .iter()
                    .find(|p| p.id == tunnel_cfg.profile_id)
                    .cloned();
                if let Some(profile) = profile {
                    match shared
                        .manager
                        .start_standalone_tunnel(tunnel_cfg, profile, SshConnectOptions::default())
                        .await
                    {
                        Ok(_) => {
                            shared.bindings.write().insert(id.clone(), (None, true));
                        }
                        Err(err) => {
                            tracing::warn!(%id, %err, "failed to start standalone SSH tunnel");
                        }
                    }
                } else {
                    shared.traffic.write().insert(
                        id.clone(),
                        TunnelTrafficView {
                            state: TunnelState::Error {
                                message: pawsh_core::global_i18n()
                                    .msg(SshTunnelsKey::ErrProfileMissing)
                                    .into_owned(),
                                conflict: None,
                            },
                            ..Default::default()
                        },
                    );
                }
            }

            shared.pending_ops.write().remove(&id);
            shared.sample_once();
            shared.bump_revision();
        });
    }

    /// Stops a single tunnel asynchronously (e.g. before deleting or editing its config).
    pub fn stop_tunnel_async(self: &Arc<Self>, id: TunnelId) {
        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            shared.manager.stop_tunnel(&id).await;
            shared.bindings.write().remove(&id);
            shared.sample_once();
            shared.bump_revision();
        });
    }

    /// Stops every active tunnel asynchronously.
    pub fn stop_all_async(self: &Arc<Self>) {
        self.stop_all_quick_tunnels();
        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            shared.manager.stop_all().await;
            shared.bindings.write().clear();
            shared.sample_once();
            shared.bump_revision();
        });
    }

    /// Auto-starts any `auto_start == true` tunnels matching `session_id`'s SSH profile.
    pub fn handle_session_connected(self: &Arc<Self>, session_id: SessionId) {
        self.refresh_known_profiles_async();
        if !self.config.read().auto_start_on_session_connect {
            return;
        }
        let Some(live) = self.session_registry.get(session_id) else {
            return;
        };
        let profile_id = live.profile().id.clone();
        let to_start: Vec<TunnelConfig> = self
            .config
            .read()
            .tunnels
            .iter()
            .filter(|t| {
                t.auto_start && t.profile_id == profile_id && !self.manager.is_running(&t.id)
            })
            .cloned()
            .collect();

        if to_start.is_empty() {
            return;
        }
        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            for cfg in to_start {
                let id = cfg.id.clone();
                if shared.manager.start_tunnel(cfg, live.clone()).await.is_ok() {
                    shared
                        .bindings
                        .write()
                        .insert(id, (Some(session_id), false));
                }
            }
            shared.sample_once();
            shared.bump_revision();
        });
    }

    /// Stops all tunnels bound to a closed SSH session.
    pub fn handle_session_closed(self: &Arc<Self>, session_id: SessionId) {
        let shared = Arc::clone(self);
        let handle = self.tokio_handle();
        handle.spawn(async move {
            shared.manager.stop_all_for_session(session_id).await;
            shared
                .bindings
                .write()
                .retain(|_, (sid, _)| *sid != Some(session_id));
            shared.sample_once();
            shared.bump_revision();
        });
    }

    /// One-click port conflict quick-fix: updates the local bind port of a Local `-L` or
    /// Dynamic `-D` tunnel to `new_port`, clears any prior error, and re-runs conflict probing.
    pub fn apply_suggested_port(
        &self,
        id: &TunnelId,
        new_port: u16,
    ) -> Option<TunnelsPluginConfig> {
        let mut updated_any = false;
        let next = self.update_config(|cfg| {
            if let Some(t) = cfg.tunnels.iter_mut().find(|t| &t.id == id) {
                match &mut t.spec {
                    TunnelSpec::Local { local_port, .. }
                    | TunnelSpec::Dynamic { local_port, .. } => {
                        *local_port = new_port;
                        updated_any = true;
                    }
                    TunnelSpec::Remote { .. } => {}
                }
            }
        });
        if !updated_any {
            return None;
        }
        self.manager.clear_error(id);
        self.sample_once();
        Some(next)
    }

    /// Upserts a tunnel config (preserving ID if editing) and returns the updated plugin config.
    pub fn upsert_tunnel(&self, tunnel: TunnelConfig) -> TunnelsPluginConfig {
        let tunnel_id = tunnel.id.clone();
        let next = self.update_config(|cfg| {
            if let Some(slot) = cfg.tunnels.iter_mut().find(|t| t.id == tunnel.id) {
                *slot = tunnel;
            } else {
                cfg.tunnels.push(tunnel);
            }
        });
        self.manager.clear_error(&tunnel_id);
        self.sample_once();
        next
    }

    /// Removes a tunnel from config and returns `(removed, updated_config)`.
    pub fn delete_tunnel(&self, id: &TunnelId) -> (bool, TunnelsPluginConfig) {
        let mut removed = false;
        let next = self.update_config(|cfg| {
            let before = cfg.tunnels.len();
            cfg.tunnels.retain(|t| &t.id != id);
            removed = cfg.tunnels.len() != before;
        });
        self.manager.clear_error(id);
        self.traffic.write().remove(id);
        self.sample_once();
        (removed, next)
    }
}

/// Reads saved `SshProfile` entries from `<config_root>/config.toml` -> `[plugins.settings."pawsh.ssh"].hosts`
/// without creating a compile-time dependency on `pawsh-plugin-ssh`.
pub fn load_saved_ssh_profiles_from_config_root(config_root: &Path) -> Vec<SshProfile> {
    let path = config_root.join("config.toml");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(parsed) = toml::from_str::<toml::Value>(&raw) else {
        return Vec::new();
    };
    let Some(hosts_val) = parsed
        .get("plugins")
        .and_then(|v| v.get("settings"))
        .and_then(|v| v.get("pawsh.ssh"))
        .and_then(|v| v.get("hosts"))
    else {
        return Vec::new();
    };
    hosts_val
        .clone()
        .try_into::<Vec<SshProfile>>()
        .unwrap_or_default()
}

/// Formats an endpoint topology diagram for a tunnel card.
pub fn format_endpoint_diagram(spec: &TunnelSpec, bound_port: Option<u16>) -> String {
    match spec {
        TunnelSpec::Local {
            bind_host,
            local_port,
            remote_host,
            remote_port,
        } => {
            let effective_port = bound_port.unwrap_or(*local_port);
            format!("{bind_host}:{effective_port} → {remote_host}:{remote_port}")
        }
        TunnelSpec::Remote {
            remote_bind_host,
            remote_port,
            local_host,
            local_port,
        } => {
            let bind = if remote_bind_host.trim().is_empty() {
                "*"
            } else {
                remote_bind_host.trim()
            };
            let effective_port = bound_port.unwrap_or(*remote_port);
            format!("{bind}:{effective_port} ← {local_host}:{local_port}")
        }
        TunnelSpec::Dynamic {
            bind_host,
            local_port,
        } => {
            let effective_port = bound_port.unwrap_or(*local_port);
            format!("SOCKS5 {bind_host}:{effective_port}")
        }
    }
}

async fn wait_watch_true(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}
