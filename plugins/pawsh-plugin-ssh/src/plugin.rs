//! Zero-UI domain plugin (`SshPlugin`), shared state (`SshSharedState`),
//! config persistence schema (`SshPluginConfig`), and `TransportProvider("ssh")`.

use crate::folders::{migrate_profile_group, normalize_optional_folder_path};
use crate::key_manager::KeyManagerRuntime;
use crate::latency::{SshLatencySettings, SshLatencyTracker, ensure_ssh_latency_monitor_task};
use crate::quick_connect::SshQuickConnectProvider;
use crate::{
    CLI_NO_SIDEBAR, CLI_OPEN_SIDEBAR, CMD_IMPORT_HOSTS, CMD_KEY_MANAGER, CMD_NEW_HOST,
    CMD_RECONNECT, CMD_SYNC_SSH_CONFIG, CMD_TOGGLE_SIDEBAR, PLUGIN_ID,
};
use async_trait::async_trait;
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId, SessionTarget, SessionTransport, TransportError};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandSpec, HookFlags, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, ProfileAppearanceLookup,
    ProfileAppearanceProvider, RemoteCommandRunner, SshJumpTunnelProvider, TransportProvider,
};
use pawsh_ssh::{
    AgentDiscovery, CredentialPolicy, CredentialStore, DiscoveredAgent, ProfileId,
    ProfileJumpHostResolver, ReconnectPolicy, SSH_TRANSPORT_ID, SshConfigLoader, SshConfigSync,
    SshConfigWatchSnapshot, SshProfile, SshProfileSource, SshSessionRegistry, SshTransport,
    SystemCredentialStore, SystemFido2Provider, VaultStatus,
};
use pawsh_ui::SIDEBAR_DEFAULT_WIDTH;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Returns the complete capability set declared by both [`SshPlugin`] and [`crate::SshUiPlugin`].
pub const fn ssh_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::TITLEBAR_UI)
        .union(PluginCapabilities::SIDEBAR_UI)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::TERMINAL_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::CLI_FLAGS)
        .union(PluginCapabilities::SERVICES)
        .union(PluginCapabilities::NETWORK_IO)
        .union(PluginCapabilities::FILESYSTEM_READ)
}

/// [`ProfileAppearanceProvider`] exposing live saved SSH host appearance overrides so editing
/// a host updates already-open SSH panes immediately without restarting sessions.
struct SshProfileAppearanceProvider {
    shared: Arc<RwLock<SshSharedState>>,
}

impl ProfileAppearanceProvider for SshProfileAppearanceProvider {
    fn appearance_for_profile(
        &self,
        transport_id: &str,
        profile_id: &str,
    ) -> ProfileAppearanceLookup {
        if transport_id != SSH_TRANSPORT_ID {
            return ProfileAppearanceLookup::Unknown;
        }
        let st = self.shared.read();
        if !st.active {
            return ProfileAppearanceLookup::Unknown;
        }
        let Some(profile) = st
            .saved_profiles
            .iter()
            .chain(st.imported_profiles.iter())
            .find(|p| p.id.as_str() == profile_id)
        else {
            return ProfileAppearanceLookup::Unknown;
        };
        match profile
            .appearance
            .as_ref()
            .and_then(pawsh_core::AppearanceOverrides::normalized)
        {
            Some(ov) => ProfileAppearanceLookup::Overrides(ov),
            None => ProfileAppearanceLookup::Inherit,
        }
    }
}

/// [`RemoteCommandRunner`] implementation backed by [`SshSessionRegistry`] so peer plugins
/// (e.g. `pawsh.telemetry`) execute lightweight non-PTY probes over live SSH sessions with
/// zero compile-time coupling to `pawsh-ssh`.
pub struct SshRemoteCommandRunner {
    registry: Arc<SshSessionRegistry>,
}

impl SshRemoteCommandRunner {
    pub fn new(registry: Arc<SshSessionRegistry>) -> Self {
        Self { registry }
    }
}

impl RemoteCommandRunner for SshRemoteCommandRunner {
    fn supports_session(&self, session_id: SessionId) -> bool {
        self.registry
            .get(session_id)
            .is_some_and(|session| session.is_connected())
    }

    fn exec<'a>(
        &'a self,
        session_id: SessionId,
        command: &'a str,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>> {
        let registry = Arc::clone(&self.registry);
        Box::pin(async move {
            let live = registry.get(session_id).ok_or(TransportError::Closed)?;
            let output = live.exec_oneshot(command, timeout).await?;
            let stdout = output.stdout_lossy();
            if output.exit_status.is_some_and(|code| code != 0) && stdout.trim().is_empty() {
                let stderr = output.stderr_lossy();
                let detail = stderr.trim();
                return Err(TransportError::ConnectionFailed(if detail.is_empty() {
                    format!(
                        "remote command exited with status {}",
                        output.exit_status.unwrap_or(1)
                    )
                } else {
                    detail.to_string()
                }));
            }
            Ok(stdout)
        })
    }

    fn create_exec_transport(
        &self,
        new_session_id: SessionId,
        host_session_id: SessionId,
        target: SessionTarget,
        command: String,
        allocate_pty: bool,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let live = self.registry.get(host_session_id).ok_or_else(|| {
            TransportError::ConnectionFailed(
                "parent remote SSH session is no longer active".to_string(),
            )
        })?;
        if !live.is_connected() {
            return Err(TransportError::ConnectionFailed(
                "parent remote SSH session is disconnected".to_string(),
            ));
        }
        Ok(Box::new(pawsh_ssh::SshExecTransport::new(
            new_session_id,
            target,
            live,
            command,
            allocate_pty,
        )))
    }
}

/// Non-secret credential vault preferences stored under
/// `[plugins.settings."pawsh.ssh".credentials]`.
///
/// Plaintext passwords and key passphrases are NEVER stored in TOML.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshCredentialSettings {
    /// Store & retrieve SSH passwords and key passphrases via the OS credential manager.
    pub use_system_store: bool,
    /// Pre-check "Save in <OS Vault>" on interactive SSH password and passphrase prompts.
    pub save_by_default: bool,
    /// Require OS user verification (e.g. Windows Hello) before unlocking stored secrets.
    pub require_os_verification: bool,
}

impl Default for SshCredentialSettings {
    fn default() -> Self {
        Self {
            use_system_store: true,
            save_by_default: true,
            require_os_verification: true,
        }
    }
}

/// Non-secret two-way `~/.ssh/config` sync preferences stored under
/// `[plugins.settings."pawsh.ssh".ssh_config_sync]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshConfigSyncSettings {
    /// Enable bidirectional sync (write edits/deletions back to `~/.ssh/config` and reconcile external edits).
    pub enabled: bool,
    /// Watch `~/.ssh/config` and `Include`d files/directories for external changes.
    pub auto_watch: bool,
    /// Default the "Sync with ~/.ssh/config" toggle to ON when creating new SSH hosts in the UI.
    pub sync_new_hosts: bool,
    /// Optional explicit OpenSSH config file path override (defaults to `~/.ssh/config`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<PathBuf>,
}

impl Default for SshConfigSyncSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_watch: true,
            sync_new_hosts: true,
            config_path: None,
        }
    }
}

/// Live status summary displayed in the SSH sidebar and Preferences tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfigSyncStatus {
    pub config_path: Option<PathBuf>,
    pub watched_file_count: usize,
    pub synced_saved_count: usize,
    pub imported_only_count: usize,
    pub last_error: Option<String>,
}

/// Persisted TOML settings under `[plugins.settings."pawsh.ssh"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshPluginConfig {
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub credentials: SshCredentialSettings,
    pub reconnect: ReconnectPolicy,
    pub latency: SshLatencySettings,
    pub ssh_config_sync: SshConfigSyncSettings,
    pub hosts: Vec<SshProfile>,
}

impl Default for SshPluginConfig {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            credentials: SshCredentialSettings::default(),
            reconnect: ReconnectPolicy::default(),
            latency: SshLatencySettings::default(),
            ssh_config_sync: SshConfigSyncSettings::default(),
            hosts: Vec::new(),
        }
    }
}

impl SshPluginConfig {
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.sidebar_width = cfg.sidebar_width.clamp(210.0, 380.0);
        cfg.latency.normalize();
        for host in &mut cfg.hosts {
            host.source = SshProfileSource::UserSaved;
            let _ = migrate_profile_group(host);
        }
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Decoded TOTP secret payload loaded asynchronously from the OS keychain for the active viewer,
/// tagged with its viewer generation so stale/superseded completions are discarded cleanly.
pub type TotpLoadedSecret = (
    u64,
    ProfileId,
    Result<Option<zeroize::Zeroizing<Vec<u8>>>, crate::totp_ui::TotpLoadError>,
);

/// Thread-safe state shared between [`SshPlugin`] (domain / `QuickConnectProvider`)
/// and [`crate::SshUiPlugin`] (GPUI foreground thread).
pub struct SshSharedState {
    pub active: bool,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub credentials_settings: SshCredentialSettings,
    pub reconnect_policy: ReconnectPolicy,
    pub latency_settings: SshLatencySettings,
    pub latency_tracker: SshLatencyTracker,
    pub latency_wake: Arc<tokio::sync::Notify>,
    pub latency_running: Arc<AtomicBool>,
    pub credential_store: Arc<dyn CredentialStore>,
    pub vault_status: VaultStatus,
    /// Cached SSH agents discovered on this machine (OpenSSH pipe / 1Password / Pageant / Unix sock).
    pub discovered_agents: Vec<DiscoveredAgent>,
    /// In-memory cache of `account_key -> exists` for instant non-blocking UI badges.
    pub saved_credential_hints: HashMap<String, bool>,
    pub saved_profiles: Vec<Arc<SshProfile>>,
    pub imported_profiles: Vec<Arc<SshProfile>>,
    /// Monotonically incremented whenever `saved_profiles` or `imported_profiles` mutates,
    /// enabling O(1) sidebar filter/sort cache invalidation.
    pub profiles_version: u64,
    /// Optional explicit SSH config path override (used by deterministic unit tests).
    pub ssh_config_path_override: Option<PathBuf>,
    /// Persisted two-way `~/.ssh/config` sync preferences.
    pub ssh_config_sync: SshConfigSyncSettings,
    /// Live two-way sync status shown in sidebar and Preferences tab.
    pub ssh_config_sync_status: SshConfigSyncStatus,
    /// Cached snapshot of `~/.ssh/config` and `Include`d files/dirs for cheap external-edit polling.
    pub ssh_watch_snapshot: SshConfigWatchSnapshot,
    pub ssh_watched_files: Vec<PathBuf>,
    pub ssh_watched_dirs: Vec<PathBuf>,
    /// Shared live SSH session registry (defaults to `SshSessionRegistry::global()`).
    pub session_registry: Arc<SshSessionRegistry>,
    /// Shared snapshot of all known SSH profiles (saved + `~/.ssh/config`) published via
    /// `ServiceRegistry` (`Arc<RwLock<Vec<SshProfile>>>`) so peer plugins (`pawsh.sftp`,
    /// `pawsh.ssh_tunnels`) reuse parsed profiles with zero redundant disk I/O.
    pub shared_profiles_snapshot: Arc<RwLock<Vec<SshProfile>>>,
    /// Monotonically incremented whenever UI-visible SSH state changes (profiles, agents, vault,
    /// sync status), paired with [`Self::ui_notify`] for zero-polling event-driven repaints.
    pub ui_revision: Arc<AtomicU64>,
    /// Event-driven wakeup channel consumed by `pawsh_ui::spawn_notify_refresh_task`.
    pub ui_notify: Arc<tokio::sync::Notify>,
    /// Whether lazy SSH agent discovery (`AgentDiscovery::probe_all`) has completed at least once.
    pub agents_probed: Arc<AtomicBool>,
    /// Guards against overlapping background SSH agent discovery probes.
    pub agents_probing: Arc<AtomicBool>,
    /// Wakes the background `~/.ssh/config` watcher when sync/watch settings or active state change.
    pub watcher_wake: Arc<tokio::sync::Notify>,
    /// Ensures at most one background Tokio `~/.ssh/config` watcher task runs per shared state.
    pub watcher_running: Arc<AtomicBool>,
    /// Thread-safe background runtime state for the Built-in SSH Key Manager modal.
    pub key_manager_runtime: Arc<RwLock<KeyManagerRuntime>>,
    /// Transient decoded TOTP secret bytes loaded off the UI thread for the active live TOTP viewer.
    /// Zeroized and cleared immediately when the viewer closes or the plugin deactivates.
    pub totp_loaded_secret: Arc<RwLock<Option<TotpLoadedSecret>>>,
    /// Monotonic generation bumped on every TOTP viewer open/close/deactivate to reject stale async loads.
    pub totp_viewer_generation: Arc<AtomicU64>,
    /// True only while `OVERLAY_TOTP_CODE` is actively open and accepting its matching async keychain load.
    pub totp_viewer_open: Arc<AtomicBool>,
    /// True only while either `OVERLAY_TOTP_CODE` or Host Editor TOTP live preview requires 1s countdown refreshes.
    pub totp_tick_needed: Arc<AtomicBool>,
    /// True while a live 1s countdown refresh task is actively looping (cleared on task exit/drop).
    pub totp_tick_running: Arc<AtomicBool>,
    /// Fallback `TERM` value propagated to SSH PTY requests when no settings bridge is present.
    pub default_term: String,
    /// Optional Core read-only config snapshot bridge for live `terminal.term` propagation.
    pub settings_snapshot: Option<Arc<dyn pawsh_plugin_api::SettingsSnapshotProvider>>,
    /// Core `"pawsh-io"` Tokio runtime handle synced from [`AsyncRuntimeService`].
    pub runtime_handle: Option<tokio::runtime::Handle>,
    /// Lazy fallback Tokio runtime used when running outside the full Core workbench (e.g. tests).
    pub fallback_runtime: OnceLock<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for SshSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshSharedState")
            .field("active", &self.active)
            .field("sidebar_open", &self.sidebar_open)
            .field("sidebar_width", &self.sidebar_width)
            .field("credentials_settings", &self.credentials_settings)
            .field("vault_backend", &self.credential_store.backend_name())
            .field("vault_status", &self.vault_status)
            .field("ssh_config_sync", &self.ssh_config_sync)
            .field("ssh_config_sync_status", &self.ssh_config_sync_status)
            .field("saved_profiles_len", &self.saved_profiles.len())
            .field("imported_profiles_len", &self.imported_profiles.len())
            .field("profiles_version", &self.profiles_version)
            .finish_non_exhaustive()
    }
}

impl Default for SshSharedState {
    fn default() -> Self {
        Self {
            active: false,
            sidebar_open: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            credentials_settings: SshCredentialSettings::default(),
            reconnect_policy: ReconnectPolicy::default(),
            latency_settings: SshLatencySettings::default(),
            latency_tracker: SshLatencyTracker::new(),
            latency_wake: Arc::new(tokio::sync::Notify::new()),
            latency_running: Arc::new(AtomicBool::new(false)),
            credential_store: SystemCredentialStore::default_store(),
            vault_status: VaultStatus::static_default_for_platform(),
            discovered_agents: Vec::new(),
            saved_credential_hints: HashMap::new(),
            saved_profiles: Vec::new(),
            imported_profiles: Vec::new(),
            profiles_version: 0,
            ssh_config_path_override: None,
            ssh_config_sync: SshConfigSyncSettings::default(),
            ssh_config_sync_status: SshConfigSyncStatus::default(),
            ssh_watch_snapshot: SshConfigWatchSnapshot::default(),
            ssh_watched_files: Vec::new(),
            ssh_watched_dirs: Vec::new(),
            session_registry: Arc::clone(SshSessionRegistry::global()),
            shared_profiles_snapshot: Arc::new(RwLock::new(Vec::new())),
            ui_revision: Arc::new(AtomicU64::new(0)),
            ui_notify: Arc::new(tokio::sync::Notify::new()),
            agents_probed: Arc::new(AtomicBool::new(false)),
            agents_probing: Arc::new(AtomicBool::new(false)),
            watcher_wake: Arc::new(tokio::sync::Notify::new()),
            watcher_running: Arc::new(AtomicBool::new(false)),
            key_manager_runtime: Arc::new(RwLock::new(KeyManagerRuntime::default())),
            totp_loaded_secret: Arc::new(RwLock::new(None)),
            totp_viewer_generation: Arc::new(AtomicU64::new(0)),
            totp_viewer_open: Arc::new(AtomicBool::new(false)),
            totp_tick_needed: Arc::new(AtomicBool::new(false)),
            totp_tick_running: Arc::new(AtomicBool::new(false)),
            default_term: pawsh_ssh::types::DEFAULT_SSH_TERM.to_string(),
            settings_snapshot: None,
            runtime_handle: None,
            fallback_runtime: OnceLock::new(),
        }
    }
}

impl SshSharedState {
    pub fn set_runtime_handle(&mut self, handle: tokio::runtime::Handle) {
        self.runtime_handle = Some(handle);
    }

    /// Resolves the live global `terminal.term` setting from Core (or fallback `default_term`).
    pub fn resolved_default_term(&self) -> String {
        if let Some(ref provider) = self.settings_snapshot {
            let (_, table) = provider.current_config_table();
            if let Some(raw) = table
                .get("terminal")
                .and_then(|t| t.get("term"))
                .and_then(toml::Value::as_str)
                && let Some(clean) = pawsh_ssh::types::sanitize_ssh_term(raw)
            {
                return clean;
            }
        }
        pawsh_ssh::types::sanitize_ssh_term(&self.default_term)
            .unwrap_or_else(|| pawsh_ssh::types::DEFAULT_SSH_TERM.to_string())
    }

    /// Returns a Tokio runtime handle for async `ssh-copy-id` / SFTP operations.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(ref handle) = self.runtime_handle {
            return handle.clone();
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return handle;
        }
        let rt = self.fallback_runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("pawsh-ssh-aux")
                .enable_all()
                .build()
                .expect("failed to build fallback Tokio runtime for pawsh-plugin-ssh")
        });
        rt.handle().clone()
    }

    /// Looks up a saved or imported SSH profile by its [`ProfileId`].
    pub fn find_profile(&self, id: &ProfileId) -> Option<SshProfile> {
        self.saved_profiles
            .iter()
            .chain(self.imported_profiles.iter())
            .find(|p| &p.id == id)
            .map(|p| (**p).clone())
    }
    pub fn apply_config(&mut self, cfg: SshPluginConfig) {
        self.sidebar_open = cfg.sidebar_open;
        self.sidebar_width = cfg.sidebar_width.clamp(210.0, 380.0);
        self.credentials_settings = cfg.credentials;
        self.reconnect_policy = cfg.reconnect;
        self.latency_settings = cfg.latency;
        self.latency_settings.normalize();
        if !self.latency_settings.enabled {
            self.latency_tracker.clear();
        }
        self.latency_wake.notify_waiters();
        self.ssh_config_sync = cfg.ssh_config_sync;
        self.saved_profiles = cfg
            .hosts
            .into_iter()
            .map(|mut p| {
                p.source = SshProfileSource::UserSaved;
                let _ = migrate_profile_group(&mut p);
                Arc::new(p)
            })
            .collect();
        self.bump_version();
    }

    pub fn to_config(&self) -> SshPluginConfig {
        SshPluginConfig {
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            credentials: self.credentials_settings,
            reconnect: self.reconnect_policy,
            latency: self.latency_settings,
            ssh_config_sync: self.ssh_config_sync.clone(),
            hosts: self.saved_profiles.iter().map(|p| (**p).clone()).collect(),
        }
    }

    /// Returns the effective OpenSSH config path (test override -> configured override -> `~/.ssh/config`).
    pub fn effective_ssh_config_path(&self) -> Option<PathBuf> {
        self.ssh_config_path_override
            .clone()
            .or_else(|| self.ssh_config_sync.config_path.clone())
            .or_else(SshConfigLoader::default_path)
    }

    /// Returns `true` when newly created SSH hosts should default to syncing with `~/.ssh/config`.
    pub fn should_sync_new_hosts(&self) -> bool {
        self.ssh_config_sync.enabled && self.ssh_config_sync.sync_new_hosts
    }

    /// Probes local system & 1Password SSH agents into `discovered_agents`.
    pub fn refresh_discovered_agents(&mut self) {
        self.discovered_agents = AgentDiscovery::probe_all();
        self.agents_probed.store(true, Ordering::Release);
        self.bump_ui_revision();
    }

    /// Returns the event-driven UI repaint notify handle.
    #[inline]
    pub fn ui_notify(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.ui_notify)
    }

    /// Returns the atomic UI revision counter handle.
    #[inline]
    pub fn ui_revision_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.ui_revision)
    }

    /// Increments the UI revision and wakes any attached `spawn_notify_refresh_task`.
    #[inline]
    pub fn bump_ui_revision(&self) {
        self.ui_revision.fetch_add(1, Ordering::AcqRel);
        self.ui_notify.notify_waiters();
    }

    /// Wakes the background `~/.ssh/config` watcher (e.g. after toggling `auto_watch` or deactivate).
    #[inline]
    pub fn notify_watcher(&self) {
        self.watcher_wake.notify_waiters();
    }

    /// Returns all known profiles (saved + imported `~/.ssh/config`) for `ProxyJump` alias resolution.
    pub fn all_profiles_for_jump_resolution(&self) -> Vec<SshProfile> {
        let mut all = Vec::with_capacity(self.saved_profiles.len() + self.imported_profiles.len());
        all.extend(self.saved_profiles.iter().map(|p| (**p).clone()));
        all.extend(self.imported_profiles.iter().map(|p| (**p).clone()));
        all
    }

    pub fn credential_policy(&self) -> CredentialPolicy {
        CredentialPolicy {
            enabled: self.credentials_settings.use_system_store,
            require_os_verification: self.credentials_settings.require_os_verification,
        }
    }

    /// Returns `true` if another saved profile (other than `excluded_id`) targets the same
    /// normalized `(host, port, username)` SSH password key.
    pub fn has_other_profile_sharing_password(
        &self,
        excluded_id: &ProfileId,
        host: &str,
        port: u16,
        username: &str,
    ) -> bool {
        let target_key = pawsh_ssh::CredentialKey::password(host, port, username).account_key();
        self.saved_profiles.iter().any(|p| {
            &p.id != excluded_id
                && pawsh_ssh::CredentialKey::password(&p.host, p.port, &p.username).account_key()
                    == target_key
        })
    }

    /// Lazily loads and reconciles `~/.ssh/config` (and `Include`d files) with `saved_profiles`
    /// and `imported_profiles`. Returns `true` when `saved_profiles` changed and should be persisted.
    pub fn reconcile_from_ssh_config(&mut self) -> bool {
        let Some(main_path) = self.effective_ssh_config_path() else {
            self.ssh_config_sync_status.config_path = None;
            return false;
        };

        let loaded = load_ssh_config_snapshot_blocking(main_path);
        self.apply_loaded_ssh_config(loaded)
    }

    /// Applies an already-loaded `~/.ssh/config` snapshot (produced off-UI-thread via
    /// [`load_ssh_config_snapshot_blocking`]) to in-memory state. Returns `true` when
    /// `saved_profiles` changed and should be persisted.
    pub fn apply_loaded_ssh_config(&mut self, data: LoadedSshConfigData) -> bool {
        let LoadedSshConfigData {
            main_path,
            load_result,
        } = data;

        let (result, watch_snapshot) = match load_result {
            Ok(pair) => pair,
            Err(err) => {
                tracing::warn!(%err, "failed to load ~/.ssh/config");
                self.ssh_config_sync_status.config_path = Some(main_path);
                self.ssh_config_sync_status.last_error = Some(err);
                self.bump_ui_revision();
                return false;
            }
        };

        let mut external_by_alias: HashMap<String, SshProfile> = HashMap::new();
        for ext in &result.profiles {
            if let Some(ref alias) = ext.ssh_config_alias {
                external_by_alias
                    .entry(alias.clone())
                    .or_insert_with(|| ext.clone());
            }
        }

        let mut saved_changed = false;
        let mut linked_aliases: HashSet<String> = HashSet::new();
        if self.ssh_config_sync.enabled {
            let mut next_saved = Vec::with_capacity(self.saved_profiles.len());
            for arc_profile in self.saved_profiles.drain(..) {
                if !arc_profile.sync_with_ssh_config {
                    next_saved.push(arc_profile);
                    continue;
                }
                let Some(alias) = arc_profile.ssh_config_alias.as_deref() else {
                    next_saved.push(arc_profile);
                    continue;
                };
                if let Some(ext) = external_by_alias.get(alias) {
                    linked_aliases.insert(alias.to_string());
                    let mut updated = (*arc_profile).clone();
                    if SshConfigSync::merge_external_into_saved(&mut updated, ext) {
                        saved_changed = true;
                        next_saved.push(Arc::new(updated));
                    } else {
                        next_saved.push(arc_profile);
                    }
                } else {
                    // External deletion propagated to synced saved profile.
                    saved_changed = true;
                }
            }
            self.saved_profiles = next_saved;
        } else {
            for p in &self.saved_profiles {
                if p.sync_with_ssh_config
                    && let Some(ref alias) = p.ssh_config_alias
                {
                    linked_aliases.insert(alias.clone());
                }
            }
        }

        // Deduplicate imported_profiles against aliases already owned by synced saved_profiles.
        self.imported_profiles = result
            .profiles
            .into_iter()
            .filter(|ext| {
                ext.ssh_config_alias
                    .as_deref()
                    .is_none_or(|a| !linked_aliases.contains(a))
            })
            .map(Arc::new)
            .collect();

        self.ssh_watched_files = result.watched_files;
        self.ssh_watched_dirs = result.watched_dirs;
        self.ssh_watch_snapshot = watch_snapshot;
        self.ssh_config_sync_status = SshConfigSyncStatus {
            config_path: Some(main_path),
            watched_file_count: self.ssh_watched_files.len(),
            synced_saved_count: self
                .saved_profiles
                .iter()
                .filter(|p| p.sync_with_ssh_config && p.ssh_config_alias.is_some())
                .count(),
            imported_only_count: self.imported_profiles.len(),
            last_error: None,
        };
        self.bump_version();
        saved_changed
    }

    /// Lazily loads `~/.ssh/config` (or `ssh_config_path_override` in tests) into `imported_profiles`.
    pub fn reload_ssh_config(&mut self) {
        let _ = self.reconcile_from_ssh_config();
    }

    /// Upserts a saved profile and, when two-way sync is enabled for both the plugin and this
    /// profile, writes it back to the linked OpenSSH hosts file (or main `~/.ssh/config`).
    pub fn upsert_profile_with_sync(
        &mut self,
        mut profile: SshProfile,
        previous_alias: Option<&str>,
        previous_file: Option<&Path>,
    ) {
        let home_dir = SshConfigLoader::default_path()
            .and_then(|p| p.parent()?.parent().map(Path::to_path_buf));
        if self.ssh_config_sync.enabled && profile.sync_with_ssh_config {
            let target_file = profile
                .ssh_config_file
                .clone()
                .or_else(|| previous_file.map(Path::to_path_buf))
                .or_else(|| self.effective_ssh_config_path());
            if let Some(path) = target_file {
                match SshConfigSync::upsert_profile_to_file(
                    &path,
                    &profile,
                    previous_alias,
                    home_dir.as_deref(),
                ) {
                    Ok(alias) => {
                        profile.ssh_config_alias = Some(alias);
                        profile.ssh_config_file = Some(path);
                        self.ssh_config_sync_status.last_error = None;
                    }
                    Err(err) => {
                        tracing::warn!(?err, "failed to sync SSH host to config file");
                        self.ssh_config_sync_status.last_error = Some(err.to_string());
                    }
                }
            }
        } else if !profile.sync_with_ssh_config {
            // Unlinking from ~/.ssh/config keeps the file entry intact and drops the link.
            profile.ssh_config_alias = None;
            profile.ssh_config_file = None;
        }

        self.upsert_saved_profile(profile);
        let _ = self.reconcile_from_ssh_config();
    }

    /// Deletes a saved or imported SSH profile and removes its `Host` entry from the backing
    /// OpenSSH config file when two-way sync is enabled. Returns `true` when `saved_profiles` changed.
    pub fn delete_profile_with_sync(&mut self, id: &ProfileId) -> bool {
        if let Some(pos) = self.saved_profiles.iter().position(|p| &p.id == id) {
            let removed = self.saved_profiles.remove(pos);
            if self.ssh_config_sync.enabled
                && removed.sync_with_ssh_config
                && let Some(alias) = removed.ssh_config_alias.as_deref()
                && let Some(path) = removed
                    .ssh_config_file
                    .clone()
                    .or_else(|| self.effective_ssh_config_path())
            {
                if let Err(err) = SshConfigSync::delete_alias_from_file(&path, alias) {
                    tracing::warn!(?err, "failed to delete SSH host from config file");
                    self.ssh_config_sync_status.last_error = Some(err.to_string());
                } else {
                    self.ssh_config_sync_status.last_error = None;
                }
            }
            self.bump_version();
            let _ = self.reconcile_from_ssh_config();
            return true;
        }

        if self.ssh_config_sync.enabled
            && let Some(imported) = self.imported_profiles.iter().find(|p| &p.id == id).cloned()
            && let Some(alias) = imported.ssh_config_alias.as_deref()
            && let Some(path) = imported
                .ssh_config_file
                .clone()
                .or_else(|| self.effective_ssh_config_path())
        {
            match SshConfigSync::delete_alias_from_file(&path, alias) {
                Ok(_) => {
                    self.ssh_config_sync_status.last_error = None;
                    let _ = self.reconcile_from_ssh_config();
                }
                Err(err) => {
                    tracing::warn!(?err, "failed to delete imported SSH host from config file");
                    self.ssh_config_sync_status.last_error = Some(err.to_string());
                }
            }
        }
        false
    }

    /// Writes every saved profile to the effective `~/.ssh/config` file and reconciles.
    /// Returns `true` if `saved_profiles` changed.
    pub fn push_all_saved_to_ssh_config(&mut self) -> bool {
        if !self.ssh_config_sync.enabled {
            return false;
        }
        let Some(main_path) = self.effective_ssh_config_path() else {
            return false;
        };
        let home_dir = SshConfigLoader::default_path()
            .and_then(|p| p.parent()?.parent().map(Path::to_path_buf));
        let mut any_changed = false;
        let mut first_error: Option<String> = None;

        for slot in &mut self.saved_profiles {
            let mut updated = (**slot).clone();
            let target_path = updated
                .ssh_config_file
                .clone()
                .unwrap_or_else(|| main_path.clone());
            let prev_alias = updated.ssh_config_alias.clone();
            match SshConfigSync::upsert_profile_to_file(
                &target_path,
                &updated,
                prev_alias.as_deref(),
                home_dir.as_deref(),
            ) {
                Ok(alias) => {
                    updated.sync_with_ssh_config = true;
                    updated.ssh_config_alias = Some(alias);
                    updated.ssh_config_file = Some(target_path);
                    *slot = Arc::new(updated);
                    any_changed = true;
                }
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err.to_string());
                    }
                }
            }
        }

        let reconciled_saved_change = self.reconcile_from_ssh_config();
        if let Some(err) = first_error {
            self.ssh_config_sync_status.last_error = Some(err);
        }
        any_changed || reconciled_saved_change
    }

    /// Checks whether `~/.ssh/config` or any watched `Include` file/dir changed since the last
    /// reconciliation. Returns `None` when unchanged, or `Some(saved_changed)` after reconciling.
    pub fn poll_ssh_config_changes(&mut self) -> Option<bool> {
        if !self.ssh_config_sync.enabled || !self.ssh_config_sync.auto_watch {
            return None;
        }
        let main_path = self.effective_ssh_config_path()?;
        let current = SshConfigWatchSnapshot::capture(
            &main_path,
            &self.ssh_watched_files,
            &self.ssh_watched_dirs,
        );
        if current == self.ssh_watch_snapshot {
            return None;
        }
        Some(self.reconcile_from_ssh_config())
    }

    /// Drops cached `~/.ssh/config` entries and credential hints when deactivated so disabled SSH uses zero memory.
    pub fn clear_ephemeral(&mut self) {
        self.imported_profiles.clear();
        self.imported_profiles.shrink_to_fit();
        self.saved_credential_hints.clear();
        self.saved_credential_hints.shrink_to_fit();
        self.discovered_agents.clear();
        self.discovered_agents.shrink_to_fit();
        self.agents_probed.store(false, Ordering::Release);
        self.agents_probing.store(false, Ordering::Release);
        self.ssh_watched_files.clear();
        self.ssh_watched_dirs.clear();
        self.ssh_watch_snapshot = SshConfigWatchSnapshot::default();
        self.ssh_config_sync_status = SshConfigSyncStatus::default();
        self.key_manager_runtime.write().clear_ephemeral();
        self.latency_tracker.clear();
        self.latency_wake.notify_waiters();
        self.watcher_wake.notify_waiters();
        self.bump_version();
    }

    pub fn upsert_saved_profile(&mut self, mut profile: SshProfile) {
        profile.source = SshProfileSource::UserSaved;
        let _ = migrate_profile_group(&mut profile);
        let wrapped = Arc::new(profile);
        if let Some(existing) = self.saved_profiles.iter_mut().find(|p| p.id == wrapped.id) {
            *existing = wrapped;
        } else {
            self.saved_profiles.push(wrapped);
        }
        self.bump_version();
    }

    /// Moves a saved SSH host profile into a normalized nested folder path (`None` = Root).
    /// Returns `true` if the profile existed and its folder changed.
    pub fn move_profile_to_folder(&mut self, id: &ProfileId, folder: Option<&str>) -> bool {
        let normalized = normalize_optional_folder_path(folder);
        if let Some(slot) = self.saved_profiles.iter_mut().find(|p| &p.id == id) {
            if slot.group == normalized {
                return false;
            }
            let mut updated = (**slot).clone();
            updated.group = normalized;
            *slot = Arc::new(updated);
            self.bump_version();
            true
        } else {
            false
        }
    }

    pub fn delete_saved_profile(&mut self, id: &ProfileId) -> bool {
        let before = self.saved_profiles.len();
        self.saved_profiles.retain(|p| &p.id != id);
        if self.saved_profiles.len() == before {
            false
        } else {
            self.bump_version();
            true
        }
    }

    pub fn toggle_favorite(&mut self, id: &ProfileId) -> bool {
        if let Some(slot) = self.saved_profiles.iter_mut().find(|p| &p.id == id) {
            let mut updated = (**slot).clone();
            updated.favorite = !updated.favorite;
            *slot = Arc::new(updated);
            self.bump_version();
            true
        } else {
            false
        }
    }

    #[inline]
    fn bump_version(&mut self) {
        self.profiles_version = self.profiles_version.wrapping_add(1);
        *self.shared_profiles_snapshot.write() = self.all_profiles_for_jump_resolution();
        self.bump_ui_revision();
    }
}

/// Off-thread `~/.ssh/config` load payload applied via [`SshSharedState::apply_loaded_ssh_config`].
pub struct LoadedSshConfigData {
    pub main_path: PathBuf,
    pub load_result: Result<(pawsh_ssh::SshConfigLoadResult, SshConfigWatchSnapshot), String>,
}

/// Performs `~/.ssh/config` + `Include` parsing and watch-snapshot capture without holding any
/// `SshSharedState` lock (safe for `tokio::task::spawn_blocking`).
pub fn load_ssh_config_snapshot_blocking(main_path: PathBuf) -> LoadedSshConfigData {
    let load_result = match SshConfigLoader::load_with_metadata_if_exists(&main_path) {
        Ok(res) => {
            let snap =
                SshConfigWatchSnapshot::capture(&main_path, &res.watched_files, &res.watched_dirs);
            Ok((res, snap))
        }
        Err(err) => Err(err.to_string()),
    };
    LoadedSshConfigData {
        main_path,
        load_result,
    }
}

/// Lazily triggers off-UI-thread SSH agent discovery (`AgentDiscovery::probe_all`) on first
/// settings tab render, first SSH connect, or explicit user refresh.
pub fn ensure_agents_probed_async(
    shared: &Arc<RwLock<SshSharedState>>,
    handle_override: Option<tokio::runtime::Handle>,
    force: bool,
) {
    let (agents_probed, agents_probing, handle) = {
        let st = shared.read();
        if !force && st.agents_probed.load(Ordering::Acquire) {
            return;
        }
        (
            Arc::clone(&st.agents_probed),
            Arc::clone(&st.agents_probing),
            handle_override
                .or_else(|| st.runtime_handle.clone())
                .or_else(|| tokio::runtime::Handle::try_current().ok()),
        )
    };

    if agents_probing
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    if let Some(handle) = handle {
        let shared_bg = Arc::clone(shared);
        handle.spawn(async move {
            struct ProbingGuard(Arc<AtomicBool>);
            impl Drop for ProbingGuard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _guard = ProbingGuard(agents_probing);
            let agents = tokio::task::spawn_blocking(AgentDiscovery::probe_all)
                .await
                .unwrap_or_default();
            let mut st = shared_bg.write();
            if st.active || force {
                st.discovered_agents = agents;
                agents_probed.store(true, Ordering::Release);
                st.bump_ui_revision();
            }
        });
    } else {
        agents_probing.store(false, Ordering::Release);
        if force {
            shared.write().refresh_discovered_agents();
        }
    }
}

/// Starts or wakes the background Tokio `~/.ssh/config` watcher.
///
/// Runs completely off the GPUI executor with zero `shared.write()` locks while files are
/// unchanged, and parks idle on `Notify` when two-way sync or auto-watch is disabled.
pub fn ensure_ssh_config_watcher_task(shared: &Arc<RwLock<SshSharedState>>) {
    let (handle, wake, running, active, watch_on) = {
        let st = shared.read();
        (
            st.runtime_handle.clone(),
            Arc::clone(&st.watcher_wake),
            Arc::clone(&st.watcher_running),
            st.active,
            st.ssh_config_sync.enabled && st.ssh_config_sync.auto_watch,
        )
    };

    wake.notify_waiters();

    if !active || !watch_on {
        return;
    }
    let Some(handle) = handle else {
        return;
    };
    if running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    let shared_bg = Arc::clone(shared);
    handle.spawn(async move {
        struct RunningGuard(Arc<AtomicBool>);
        impl Drop for RunningGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = RunningGuard(running);

        loop {
            let (active, watch_on, inputs) = {
                let st = shared_bg.read();
                let watch_on = st.ssh_config_sync.enabled && st.ssh_config_sync.auto_watch;
                let inputs = if st.active && watch_on {
                    st.effective_ssh_config_path().map(|main_path| {
                        (
                            main_path,
                            st.ssh_watched_files.clone(),
                            st.ssh_watched_dirs.clone(),
                            st.ssh_watch_snapshot.clone(),
                        )
                    })
                } else {
                    None
                };
                (st.active, watch_on, inputs)
            };

            if !active {
                break;
            }
            if !watch_on {
                let notified = wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let still_paused = {
                    let st = shared_bg.read();
                    st.active && !(st.ssh_config_sync.enabled && st.ssh_config_sync.auto_watch)
                };
                if still_paused {
                    notified.await;
                }
                continue;
            }

            if let Some((main_path, watched_files, watched_dirs, prev_snapshot)) = inputs {
                let changed_data = tokio::task::spawn_blocking(move || {
                    let current =
                        SshConfigWatchSnapshot::capture(&main_path, &watched_files, &watched_dirs);
                    if current == prev_snapshot {
                        None
                    } else {
                        Some(load_ssh_config_snapshot_blocking(main_path))
                    }
                })
                .await
                .ok()
                .flatten();

                if let Some(loaded) = changed_data {
                    let mut st = shared_bg.write();
                    if st.active && st.ssh_config_sync.enabled && st.ssh_config_sync.auto_watch {
                        let _ = st.apply_loaded_ssh_config(loaded);
                    }
                }
            }

            let notified = wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !shared_bg.read().active {
                break;
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(2)) => {}
                () = notified => {}
            }
        }
    });
}

/// [`TransportProvider`] constructing pure-Rust [`SshTransport`] instances for scheme `"ssh"`.
pub struct SshTransportProvider {
    shared: Arc<RwLock<SshSharedState>>,
}

impl SshTransportProvider {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        Self { shared }
    }
}

#[async_trait]
impl TransportProvider for SshTransportProvider {
    fn scheme(&self) -> &'static str {
        SSH_TRANSPORT_ID
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        ensure_agents_probed_async(&self.shared, None, false);
        let (store, policy, default_reconnect, jump_profiles, session_registry, default_term) = {
            let st = self.shared.read();
            (
                Arc::clone(&st.credential_store),
                st.credential_policy(),
                st.reconnect_policy,
                st.all_profiles_for_jump_resolution(),
                Arc::clone(&st.session_registry),
                st.resolved_default_term(),
            )
        };
        let profile = SshProfile::from_session_target(target)?;
        let effective_reconnect = profile.reconnect.unwrap_or(default_reconnect);
        let transport = SshTransport::new(session_id, profile)
            .with_default_term(default_term)
            .with_credential_store(store)
            .with_credential_policy(policy)
            .with_session_registry(session_registry)
            .with_jump_resolver(Arc::new(ProfileJumpHostResolver::new(jump_profiles)))
            .with_fido2_provider(SystemFido2Provider::default_provider())
            .with_reconnect_policy(effective_reconnect);
        Ok(Box::new(transport))
    }
}

/// Zero-UI domain plugin implementing [`PawshPlugin`] for `"pawsh.ssh"`.
pub struct SshPlugin {
    shared: Arc<RwLock<SshSharedState>>,
    ephemeral_tunnels: Option<Arc<crate::ephemeral_tunnel::SshEphemeralTunnelProvider>>,
}

impl SshPlugin {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        Self {
            shared,
            ephemeral_tunnels: None,
        }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<SshSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for SshPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "SSH Client",
            version: env!("CARGO_PKG_VERSION"),
            description: "SSH transport, ~/.ssh/config sync, saved hosts sidebar, host editor, and host-key prompts",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: ssh_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        ctx.register_cli_flag(
            CLI_OPEN_SIDEBAR,
            false,
            "Force SSH & Sessions sidebar visible on launch",
        )?;
        ctx.register_cli_flag(
            CLI_NO_SIDEBAR,
            false,
            "Hide SSH & Sessions sidebar on launch",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = SshPluginConfig::from_toml_value(ctx.raw_config());
        let async_handle = ctx
            .services()
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());
        let settings_snapshot = ctx
            .services()
            .get::<Arc<dyn pawsh_plugin_api::SettingsSnapshotProvider>>()
            .map(|svc| Arc::clone(&*svc));
        let (registry, shared_profiles, async_config_path) = {
            let mut st = self.shared.write();
            if let Some(ref handle) = async_handle {
                st.set_runtime_handle(handle.clone());
            }
            st.settings_snapshot = settings_snapshot;
            st.apply_config(cfg);
            st.active = true;
            let async_path = if async_handle.is_some() {
                st.effective_ssh_config_path()
            } else {
                // Headless sync fallback when no Tokio AsyncRuntimeService is registered.
                st.reload_ssh_config();
                None
            };
            (
                Arc::clone(&st.session_registry),
                Arc::clone(&st.shared_profiles_snapshot),
                async_path,
            )
        };

        // Offload initial ~/.ssh/config + Include parsing off the UI thread when Tokio is active,
        // then start the background lock-free watcher once the initial snapshot is populated.
        if let Some(handle) = async_handle {
            let shared = Arc::clone(&self.shared);
            if let Some(main_path) = async_config_path {
                handle.spawn(async move {
                    let loaded = tokio::task::spawn_blocking(move || {
                        load_ssh_config_snapshot_blocking(main_path)
                    })
                    .await;
                    if let Ok(data) = loaded {
                        let mut st = shared.write();
                        if st.active {
                            let _ = st.apply_loaded_ssh_config(data);
                        }
                    }
                    ensure_ssh_config_watcher_task(&shared);
                });
            } else {
                ensure_ssh_config_watcher_task(&shared);
            }
            ensure_ssh_latency_monitor_task(&self.shared);
        }

        // Publish cross-plugin SSH services (consumed by telemetry, SFTP, SCP, Tunnels).
        let runner: Arc<dyn RemoteCommandRunner> =
            Arc::new(SshRemoteCommandRunner::new(Arc::clone(&registry)));
        ctx.register_service::<Arc<dyn RemoteCommandRunner>>(Arc::new(runner))?;
        let appearance_svc: Arc<dyn ProfileAppearanceProvider> =
            Arc::new(SshProfileAppearanceProvider {
                shared: Arc::clone(&self.shared),
            });
        ctx.register_service::<Arc<dyn ProfileAppearanceProvider>>(Arc::new(appearance_svc))?;
        let tunnel_provider = Arc::new(crate::ephemeral_tunnel::SshEphemeralTunnelProvider::new(
            Arc::clone(&self.shared),
        ));
        self.ephemeral_tunnels = Some(Arc::clone(&tunnel_provider));
        let tunnel_svc: Arc<dyn SshJumpTunnelProvider> = tunnel_provider;
        ctx.register_service::<Arc<dyn SshJumpTunnelProvider>>(Arc::new(tunnel_svc))?;
        ctx.register_service::<SshSessionRegistry>(registry)?;
        ctx.register_service::<RwLock<Vec<SshProfile>>>(shared_profiles)?;

        ctx.register_transport(Arc::new(SshTransportProvider::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.register_quick_connect(Arc::new(SshQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SIDEBAR, PLUGIN_ID, "Toggle SSH Sidebar")
                .with_description("Show or hide the SSH & Sessions sidebar")
                .with_category("SSH")
                .with_icon("icons/sidebar.svg")
                .with_keybinding(KeybindingSpec::new("cmd-b", "ctrl-shift-b"))
                .with_shortcut_hints("⌘B", "^⇧B"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_NEW_HOST, PLUGIN_ID, "Add New SSH Host")
                .with_description("Create a new saved SSH host profile")
                .with_category("SSH")
                .with_icon("icons/plus.svg")
                .with_keybinding(KeybindingSpec::new("cmd-shift-h", "ctrl-shift-h"))
                .with_shortcut_hints("⌘⇧H", "^⇧H"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RECONNECT, PLUGIN_ID, "Reconnect SSH Session")
                .with_description("Reconnect the active disconnected or failed SSH session")
                .with_category("SSH")
                .with_icon("icons/refresh-cw.svg")
                .with_keybinding(KeybindingSpec::new("cmd-shift-r", "ctrl-shift-r"))
                .with_shortcut_hints("⌘⇧R", "^⇧R"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SYNC_SSH_CONFIG, PLUGIN_ID, "Sync ~/.ssh/config")
                .with_description("Reconcile saved SSH hosts and ~/.ssh/config now")
                .with_category("SSH")
                .with_icon("icons/refresh-cw.svg"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_KEY_MANAGER, PLUGIN_ID, "SSH Key Manager")
                .with_description(
                    "List, generate, inspect, copy, and deploy SSH keys (ssh-copy-id)",
                )
                .with_category("SSH")
                .with_icon("icons/key.svg"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_IMPORT_HOSTS, PLUGIN_ID, "Import SSH Hosts")
                .with_description(
                    "Import SSH host profiles from Termius, Tabby, MobaXterm, Xshell, PuTTY, or FinalShell",
                )
                .with_category("SSH")
                .with_icon("icons/file-input.svg"),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_LOCALE_CHANGED,
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        {
            let mut st = self.shared.write();
            st.active = false;
            st.clear_ephemeral();
        }
        if let Some(tunnels) = self.ephemeral_tunnels.take() {
            tunnels.close_all();
        }
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = SshPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
        ensure_ssh_latency_monitor_task(&self.shared);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{CommandId, PluginHost};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-plugin-ssh-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ssh_plugin_activate_deactivate_lifecycle_and_lazy_config_load() {
        let dir = unique_temp_dir("lifecycle");
        let ssh_cfg_path = dir.join("config");
        fs::write(
            &ssh_cfg_path,
            "Host demo-box\n    HostName 10.10.0.5\n    User dev\n    Port 2222\n",
        )
        .unwrap();

        let shared = Arc::new(RwLock::new(SshSharedState {
            ssh_config_path_override: Some(ssh_cfg_path),
            ..Default::default()
        }));

        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(SshPlugin::new(Arc::clone(&shared))))
            .unwrap();

        // Before activation: CLI flags registered, but zero ~/.ssh/config I/O happened!
        assert!(host.cli_flags().iter().any(|f| f.flag == CLI_OPEN_SIDEBAR));
        assert!(host.cli_flags().iter().any(|f| f.flag == CLI_NO_SIDEBAR));
        assert_eq!(shared.read().imported_profiles, []);
        assert!(host.transport_provider("ssh").is_none());

        // Activate plugin via host (triggers lazy ~/.ssh/config load + transport/command/QC registration)
        host.activate_plugin(&id, &pawsh_plugin_api::PluginsConfig::default(), &dir)
            .unwrap();
        assert!(host.is_active(&id));
        assert!(host.transport_provider("ssh").is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_NEW_HOST))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_RECONNECT))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_KEY_MANAGER))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_IMPORT_HOSTS))
                .is_some()
        );
        let sidebar_cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
            .expect("sidebar toggle command");
        assert_eq!(
            sidebar_cmd.keybindings.first().map(|k| (k.macos, k.other)),
            Some((Some("cmd-b"), Some("ctrl-shift-b")))
        );
        assert!(
            host.hook_mask()
                .is_active(HookFlags::ON_TRANSPORT_INTERACTION)
        );

        // Config persistence roundtrip via on_config_changed
        let mut saved_cfg = SshPluginConfig {
            sidebar_open: false,
            sidebar_width: 280.0,
            credentials: SshCredentialSettings::default(),
            reconnect: ReconnectPolicy::default(),
            latency: SshLatencySettings::default(),
            ssh_config_sync: SshConfigSyncSettings::default(),
            hosts: vec![SshProfile::new("prod-web", "10.0.0.1", "ubuntu")],
        };
        saved_cfg.hosts[0].favorite = true;
        let raw_toml = saved_cfg.to_toml_value();
        host.notify_config_changed(&id, &raw_toml);

        {
            let st = shared.read();
            assert!(st.active);
            assert!(!st.sidebar_open);
            assert_eq!(st.sidebar_width, 280.0);
            assert_eq!(st.saved_profiles.len(), 1);
            assert!(st.saved_profiles[0].favorite);
            assert_eq!(st.imported_profiles.len(), 1);
            assert_eq!(st.imported_profiles[0].name, "demo-box");
        }

        // Transport provider builds an SshTransport for an ssh SessionTarget
        let target = shared.read().saved_profiles[0].to_session_target();
        let transport = host
            .transport_provider("ssh")
            .unwrap()
            .create_transport(SessionId::new(), &target)
            .expect("create ssh transport");
        assert_eq!(transport.target().transport_id, "ssh");

        // Deactivate purges all registrations and clears cached ~/.ssh/config profiles
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.transport_provider("ssh").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_none()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_KEY_MANAGER))
                .is_none()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_IMPORT_HOSTS))
                .is_none()
        );
        assert!(host.hook_mask().is_empty());
        {
            let st = shared.read();
            assert!(!st.active);
            assert_eq!(st.imported_profiles, []);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_plugin_config_roundtrips_toml_and_clamps_width() {
        let raw = r#"
sidebar_open = false
sidebar_width = 999.0

[[hosts]]
id = "prod-1"
name = "Prod API"
host = "10.0.1.50"
username = "deploy"
port = 2222
favorite = true
"#;
        let val: toml::Value = toml::from_str(raw).unwrap();
        let parsed = SshPluginConfig::from_toml_value(Some(&val));
        assert!(!parsed.sidebar_open);
        assert_eq!(parsed.sidebar_width, 380.0);
        assert_eq!(parsed.hosts.len(), 1);
        assert_eq!(parsed.hosts[0].id, ProfileId::from_slug("prod-1"));
        assert_eq!(parsed.hosts[0].port, 2222);
        assert!(parsed.hosts[0].favorite);

        let reencoded = parsed.to_toml_value();
        let roundtripped = SshPluginConfig::from_toml_value(Some(&reencoded));
        assert_eq!(roundtripped, parsed);
        assert!(parsed.credentials.use_system_store);
        assert!(parsed.credentials.save_by_default);
        assert!(parsed.credentials.require_os_verification);
    }

    #[test]
    fn ssh_plugin_config_roundtrips_custom_credential_settings_without_secrets() {
        let raw = r#"
sidebar_open = true
sidebar_width = 264.0

[credentials]
use_system_store = true
save_by_default = false
require_os_verification = false

[[hosts]]
id = "app-1"
name = "App Server"
host = "app.internal"
username = "ops"
auth = { type = "password" }
"#;
        let val: toml::Value = toml::from_str(raw).unwrap();
        let parsed = SshPluginConfig::from_toml_value(Some(&val));
        assert!(parsed.credentials.use_system_store);
        assert!(!parsed.credentials.save_by_default);
        assert!(!parsed.credentials.require_os_verification);

        let reencoded = parsed.to_toml_value();
        let roundtripped = SshPluginConfig::from_toml_value(Some(&reencoded));
        assert_eq!(roundtripped, parsed);
    }

    #[test]
    fn activate_registers_remote_command_runner_and_session_registry_and_purges_on_deactivate() {
        let dir = unique_temp_dir("services");
        let shared = Arc::new(RwLock::new(SshSharedState {
            ssh_config_path_override: Some(dir.join("missing_config")),
            ..Default::default()
        }));

        let mut host = PluginHost::new();
        let id = host.register(Box::new(SshPlugin::new(shared))).unwrap();
        assert!(
            host.services()
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_none()
        );
        assert!(host.services().get::<SshSessionRegistry>().is_none());
        assert!(host.services().get::<RwLock<Vec<SshProfile>>>().is_none());

        host.activate_plugin(&id, &pawsh_plugin_api::PluginsConfig::default(), &dir)
            .unwrap();
        let runner = host
            .services()
            .get::<Arc<dyn RemoteCommandRunner>>()
            .expect("RemoteCommandRunner must be registered");
        assert!(!runner.supports_session(SessionId::new()));
        assert!(host.services().get::<SshSessionRegistry>().is_some());
        let shared_profiles = host
            .services()
            .get::<RwLock<Vec<SshProfile>>>()
            .expect("shared SSH profiles service must be registered");
        assert!(shared_profiles.read().is_empty());

        // Missing or detached/disconnected parent session fails cleanly with ConnectionFailed.
        let dummy_target = SessionTarget::local_default();
        assert!(matches!(
            runner.create_exec_transport(
                SessionId::new(),
                SessionId::new(),
                dummy_target.clone(),
                "echo hi".to_string(),
                true,
            ),
            Err(TransportError::ConnectionFailed(_))
        ));
        let ssh_reg = host.services().get::<SshSessionRegistry>().unwrap();
        let detached_sid = SessionId::new();
        ssh_reg.register(pawsh_ssh::LiveSshSession::new_detached(
            detached_sid,
            Arc::new(SshProfile::new("detached", "127.0.0.1", "ops")),
        ));
        assert!(matches!(
            runner.create_exec_transport(
                SessionId::new(),
                detached_sid,
                dummy_target,
                "echo hi".to_string(),
                true,
            ),
            Err(TransportError::ConnectionFailed(_))
        ));
        ssh_reg.unregister(detached_sid);

        host.deactivate_plugin(&id).unwrap();
        assert!(
            host.services()
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_none()
        );
        assert!(host.services().get::<SshSessionRegistry>().is_none());
        assert!(host.services().get::<RwLock<Vec<SshProfile>>>().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_way_sync_create_dedup_external_edit_rename_include_and_delete() {
        let dir = unique_temp_dir("two-way");
        let conf_d = dir.join("config.d");
        fs::create_dir_all(&conf_d).unwrap();
        let main_cfg = dir.join("config");
        let work_cfg = conf_d.join("work.conf");

        fs::write(
            &main_cfg,
            "Include config.d/*.conf\n\nHost * \n    ServerAliveInterval 60\n",
        )
        .unwrap();
        fs::write(
            &work_cfg,
            "Host corp-api\n    HostName 10.5.0.1\n    User corp\n    SetEnv TEAM=core\n",
        )
        .unwrap();

        let mut st = SshSharedState {
            ssh_config_path_override: Some(main_cfg.clone()),
            ..Default::default()
        };
        assert!(!st.reconcile_from_ssh_config());
        assert_eq!(st.imported_profiles.len(), 1);
        assert_eq!(st.imported_profiles[0].name, "corp-api");

        // 1. Create a synced saved host -> written to main_cfg before `Host *`, deduplicated from imported.
        let mut web = SshProfile::new("prod web", "10.0.1.20", "deploy");
        web.port = 2222;
        web.favorite = true;
        web.group = Some("Prod".to_string());
        web.notes = Some("Keep me".to_string());
        web.sync_with_ssh_config = true;
        let web_id = web.id.clone();
        st.upsert_profile_with_sync(web, None, None);

        assert_eq!(st.saved_profiles.len(), 1);
        assert_eq!(
            st.saved_profiles[0].ssh_config_alias.as_deref(),
            Some("prod-web")
        );
        assert!(
            !st.imported_profiles
                .iter()
                .any(|p| p.ssh_config_alias.as_deref() == Some("prod-web"))
        );
        let main_text = fs::read_to_string(&main_cfg).unwrap();
        assert!(main_text.find("Host prod-web").unwrap() < main_text.find("Host *").unwrap());

        // 2. External edit on main_cfg preserves Pawsh-only fields (`favorite`, `group`, `notes`).
        let updated_main = main_text
            .replace("10.0.1.20", "10.0.1.99")
            .replace("2222", "2200");
        fs::write(&main_cfg, updated_main).unwrap();
        assert_eq!(st.poll_ssh_config_changes(), Some(true));
        let synced_web = st.saved_profiles.iter().find(|p| p.id == web_id).unwrap();
        assert_eq!(synced_web.host, "10.0.1.99");
        assert_eq!(synced_web.port, 2200);
        assert!(synced_web.favorite);
        assert_eq!(synced_web.group.as_deref(), Some("Prod"));
        assert_eq!(synced_web.notes.as_deref(), Some("Keep me"));

        // 3. Editing an Include-d imported host edits only `work.conf` and preserves `SetEnv`.
        let corp = st
            .imported_profiles
            .iter()
            .find(|p| p.ssh_config_alias.as_deref() == Some("corp-api"))
            .unwrap()
            .as_ref()
            .clone();
        let mut corp_edited = corp.clone();
        corp_edited.name = "corp-gateway".to_string();
        corp_edited.host = "10.5.0.50".to_string();
        corp_edited.ssh_config_alias = Some("corp-gateway".to_string());
        corp_edited.sync_with_ssh_config = true;
        st.upsert_profile_with_sync(
            corp_edited,
            corp.ssh_config_alias.as_deref(),
            corp.ssh_config_file.as_deref(),
        );
        let work_text = fs::read_to_string(&work_cfg).unwrap();
        assert!(work_text.contains("Host corp-gateway"));
        assert!(work_text.contains("10.5.0.50"));
        assert!(work_text.contains("SetEnv TEAM=core"));
        assert!(
            !fs::read_to_string(&main_cfg)
                .unwrap()
                .contains("corp-gateway")
        );

        // 4. Delete saved synced host removes it from `main_cfg`.
        assert!(st.delete_profile_with_sync(&web_id));
        assert!(
            !fs::read_to_string(&main_cfg)
                .unwrap()
                .contains("Host prod-web")
        );

        // 5. External deletion of `corp-gateway` removes synced saved profile on poll.
        fs::write(&work_cfg, "").unwrap();
        assert_eq!(st.poll_ssh_config_changes(), Some(true));
        assert_eq!(st.saved_profiles, []);

        // 6. Read-only mode when sync disabled: upsert/delete never touch `main_cfg`.
        fs::write(
            &main_cfg,
            "Host ro-box\n    HostName 10.9.0.1\n    User ro\n",
        )
        .unwrap();
        st.ssh_config_sync.enabled = false;
        st.reconcile_from_ssh_config();
        assert_eq!(st.imported_profiles.len(), 1);
        let ro_id = st.imported_profiles[0].id.clone();
        let _ = st.delete_profile_with_sync(&ro_id);
        assert!(
            fs::read_to_string(&main_cfg)
                .unwrap()
                .contains("Host ro-box")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_plugin_config_roundtrips_sync_settings_and_defaults_legacy() {
        let legacy_toml = "
sidebar_open = true
sidebar_width = 264.0
";
        let legacy: toml::Value = toml::from_str(legacy_toml).unwrap();
        let parsed_legacy = SshPluginConfig::from_toml_value(Some(&legacy));
        assert!(parsed_legacy.ssh_config_sync.enabled);
        assert!(parsed_legacy.ssh_config_sync.auto_watch);
        assert!(parsed_legacy.ssh_config_sync.sync_new_hosts);
        assert!(parsed_legacy.ssh_config_sync.config_path.is_none());

        let mut cfg = parsed_legacy;
        cfg.ssh_config_sync.enabled = false;
        cfg.ssh_config_sync.auto_watch = false;
        cfg.ssh_config_sync.sync_new_hosts = false;
        cfg.ssh_config_sync.config_path = Some(PathBuf::from("/tmp/custom_ssh_config"));
        let encoded = cfg.to_toml_value();
        let roundtripped = SshPluginConfig::from_toml_value(Some(&encoded));
        assert_eq!(roundtripped.ssh_config_sync, cfg.ssh_config_sync);
    }

    #[tokio::test]
    async fn activate_defers_agent_probe_offloads_ssh_config_and_publishes_shared_profiles() {
        let dir = unique_temp_dir("async-activate");
        let ssh_cfg_path = dir.join("config");
        fs::write(
            &ssh_cfg_path,
            "Host async-node\n    HostName 10.77.0.2\n    User ops\n",
        )
        .unwrap();

        let shared = Arc::new(RwLock::new(SshSharedState {
            ssh_config_path_override: Some(ssh_cfg_path),
            ..Default::default()
        }));

        let mut host = PluginHost::new();
        host.services().register(
            PluginId::from("pawsh.core"),
            Arc::new(AsyncRuntimeService(tokio::runtime::Handle::current())),
        );
        let id = host
            .register(Box::new(SshPlugin::new(Arc::clone(&shared))))
            .unwrap();
        host.activate_plugin(&id, &pawsh_plugin_api::PluginsConfig::default(), &dir)
            .unwrap();

        // Agent discovery must NOT run eagerly during activate().
        assert!(!shared.read().agents_probed.load(Ordering::Acquire));

        let published = host
            .services()
            .get::<RwLock<Vec<SshProfile>>>()
            .expect("shared SSH profiles service must be registered");

        // Background spawn_blocking task parses ~/.ssh/config and populates shared_profiles_snapshot.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if published.read().iter().any(|p| p.name == "async-node") {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for async ~/.ssh/config load"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(shared.read().imported_profiles.len(), 1);
        assert!(!shared.read().agents_probed.load(Ordering::Acquire));

        host.deactivate_plugin(&id).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
