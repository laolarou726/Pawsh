//! Zero-UI domain plugin (`RdpPlugin`), shared thread-safe state (`RdpSharedState`),
//! and plugin-internal secret/prompt handoff hub for `"pawsh.rdp"`.
//!
//! Security invariant: interactive passwords and TLS TOFU prompts are passed directly through
//! [`RdpSharedState`]'s in-memory `oneshot` channels using zeroized [`SecretString`]s — never
//! serialized to TOML, `workspace.json`, `SessionTarget`, logs, or `HostAction`.

use crate::config::{RdpPluginConfig, RdpProfile};
use crate::quick_connect::RdpQuickConnectProvider;
use crate::rdp::session::{RdpPluginEvent, RdpSessionDiagnostics, RdpSessionProvider};
use crate::rdp::tls::{TlsCertPromptInfo, TlsTrustDecision};
use crate::{CMD_OPEN_CONNECT, CMD_SETTINGS, PLUGIN_ID};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{PluginId, SecretString, SessionId};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, ServiceRegistry, SshJumpTunnelProvider,
};
use pawsh_ui::IconName;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;

/// Complete capability mask declared by both [`RdpPlugin`] and [`crate::RdpUiPlugin`].
pub const fn rdp_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::NETWORK_IO)
}

/// Interactive credential response delivered privately from the Z5 prompt modal to the RDP worker.
#[derive(Clone)]
pub struct RdpCredentialSubmission {
    pub username: String,
    pub domain: Option<String>,
    pub password: SecretString,
}

impl std::fmt::Debug for RdpCredentialSubmission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdpCredentialSubmission")
            .field("username", &self.username)
            .field("domain", &self.domain)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Active interactive prompt awaiting user resolution in the Z5 prompt modal.
pub enum ActiveRdpPrompt {
    Credentials {
        session_id: SessionId,
        endpoint: String,
        initial_username: String,
        initial_domain: Option<String>,
        reply: oneshot::Sender<Option<RdpCredentialSubmission>>,
    },
    TlsCertificate {
        session_id: SessionId,
        info: TlsCertPromptInfo,
        /// Async oneshot channel resolved from the Z5 TOFU modal without blocking Tokio threads.
        reply: oneshot::Sender<TlsTrustDecision>,
    },
}

impl std::fmt::Debug for ActiveRdpPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Credentials {
                session_id,
                endpoint,
                ..
            } => f
                .debug_struct("ActiveRdpPrompt::Credentials")
                .field("session_id", session_id)
                .field("endpoint", endpoint)
                .finish_non_exhaustive(),
            Self::TlsCertificate {
                session_id, info, ..
            } => f
                .debug_struct("ActiveRdpPrompt::TlsCertificate")
                .field("session_id", session_id)
                .field("endpoint", &info.endpoint)
                .field("is_mismatch", &info.is_mismatch)
                .finish_non_exhaustive(),
        }
    }
}

/// One-shot staged transient credentials keyed by `endpoint` when launching directly from the
/// Connect modal (consumed immediately on `RdpSession::start`, never written to `SessionTarget`).
#[derive(Default)]
pub struct PendingLaunchSecretStore {
    entries: HashMap<String, VecDeque<RdpCredentialSubmission>>,
}

impl std::fmt::Debug for PendingLaunchSecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingLaunchSecretStore")
            .field("endpoint_count", &self.entries.len())
            .finish()
    }
}

impl PendingLaunchSecretStore {
    pub fn push(&mut self, endpoint: &str, creds: RdpCredentialSubmission) {
        self.entries
            .entry(endpoint.to_ascii_lowercase())
            .or_default()
            .push_back(creds);
    }

    pub fn take(&mut self, endpoint: &str) -> Option<RdpCredentialSubmission> {
        let key = endpoint.to_ascii_lowercase();
        let queue = self.entries.get_mut(&key)?;
        let item = queue.pop_front();
        if queue.is_empty() {
            self.entries.remove(&key);
        }
        item
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Thread-safe state shared between [`RdpPlugin`], [`RdpSessionProvider`],
/// [`RdpQuickConnectProvider`], and [`crate::RdpUiPlugin`].
pub struct RdpSharedState {
    pub active: bool,
    pub config: RdpPluginConfig,
    /// Ephemeral credentials staged by the Connect modal and consumed once by the spawned session.
    pub launch_secrets: Mutex<PendingLaunchSecretStore>,
    /// Ephemeral RD Gateway passwords staged by the Connect modal, keyed by normalized
    /// `(host, port, username)` and zeroized on consume/cancel/deactivate.
    pub gateway_launch_secrets: Mutex<HashMap<(String, u16, String), SecretString>>,
    /// Most recent OS Keychain persistence error when storing an RD Gateway password.
    pub last_gateway_keychain_error: Mutex<Option<String>>,
    /// Monotonic generation counter for off-thread RD Gateway keychain writes so stale
    /// completions cannot overwrite newer errors or repopulate after modal close/deactivate.
    pub gateway_keychain_write_seq: AtomicU64,
    /// Queue of pending interactive prompts (credentials or TOFU certificate verification).
    pub prompt_queue: Mutex<VecDeque<ActiveRdpPrompt>>,
    /// Per-session live diagnostics surfaced inside `render_desktop_session_controls` & status bar.
    pub live_diagnostics: HashMap<SessionId, RdpSessionDiagnostics>,
    /// Decoupled ephemeral SSH `-L` tunnel provider resolved dynamically from `ServiceRegistry`.
    pub ssh_tunnel_provider: Option<Arc<dyn SshJumpTunnelProvider>>,
    /// Monotonic revision bumped whenever UI-visible state changes.
    pub ui_revision: Arc<AtomicU64>,
    /// Event-driven wakeup handle consumed by `pawsh_ui::spawn_notify_refresh_task`.
    pub ui_notify: Arc<tokio::sync::Notify>,
}

impl std::fmt::Debug for RdpSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdpSharedState")
            .field("active", &self.active)
            .field("profiles_len", &self.config.profiles.len())
            .field("known_hosts_len", &self.config.known_hosts.len())
            .field("live_sessions_len", &self.live_diagnostics.len())
            .finish_non_exhaustive()
    }
}

impl Default for RdpSharedState {
    fn default() -> Self {
        Self {
            active: false,
            config: RdpPluginConfig::default(),
            launch_secrets: Mutex::new(PendingLaunchSecretStore::default()),
            gateway_launch_secrets: Mutex::new(HashMap::new()),
            last_gateway_keychain_error: Mutex::new(None),
            gateway_keychain_write_seq: AtomicU64::new(0),
            prompt_queue: Mutex::new(VecDeque::new()),
            live_diagnostics: HashMap::new(),
            ssh_tunnel_provider: None,
            ui_revision: Arc::new(AtomicU64::new(0)),
            ui_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl RdpSharedState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_config(&mut self, config: RdpPluginConfig) {
        self.config = config;
        self.bump_ui_revision();
    }

    /// Synchronizes the optional `SshJumpTunnelProvider` from `ServiceRegistry`.
    pub fn sync_services(&mut self, services: &ServiceRegistry) {
        self.ssh_tunnel_provider = services
            .get::<Arc<dyn SshJumpTunnelProvider>>()
            .map(|svc| Arc::clone(svc.as_ref()))
            .filter(|provider| provider.is_available());
    }

    /// Returns the active `SshJumpTunnelProvider` if `pawsh.ssh` is enabled and available.
    pub fn ssh_tunnel_provider(&self) -> Option<Arc<dyn SshJumpTunnelProvider>> {
        self.ssh_tunnel_provider
            .as_ref()
            .filter(|provider| provider.is_available())
            .cloned()
    }

    pub fn upsert_profile(&mut self, mut profile: RdpProfile) {
        profile.normalize();
        if let Some(existing) = self.config.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.config.profiles.push(profile);
        }
        self.bump_ui_revision();
    }

    pub fn delete_profile(&mut self, id: &str) -> bool {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|p| p.id != id);
        if self.config.profiles.len() == before {
            false
        } else {
            self.bump_ui_revision();
            true
        }
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(p) = self.config.profiles.iter_mut().find(|p| p.id == id) {
            p.favorite = !p.favorite;
            self.bump_ui_revision();
            true
        } else {
            false
        }
    }

    pub fn enqueue_prompt(&self, prompt: ActiveRdpPrompt) {
        self.prompt_queue.lock().push_back(prompt);
        self.bump_ui_revision();
    }

    pub fn cancel_prompts_for_session(&self, session_id: SessionId) -> bool {
        let mut queue = self.prompt_queue.lock();
        let before = queue.len();
        queue.retain(|p| match p {
            ActiveRdpPrompt::Credentials {
                session_id: sid, ..
            }
            | ActiveRdpPrompt::TlsCertificate {
                session_id: sid, ..
            } => *sid != session_id,
        });
        let removed = queue.len() != before;
        if removed {
            drop(queue);
            self.bump_ui_revision();
        }
        removed
    }

    /// Advances the RD Gateway keychain write generation and clears any surfaced error so
    /// older in-flight background writes cannot clobber newer UI state.
    pub fn invalidate_gateway_keychain_writes(&self) {
        self.gateway_keychain_write_seq
            .fetch_add(1, Ordering::AcqRel);
        *self.last_gateway_keychain_error.lock() = None;
    }

    /// Records the outcome of RD Gateway keychain write `seq` only if no newer write, modal
    /// close, or plugin deactivation has superseded it.
    pub fn finish_gateway_keychain_write(&self, seq: u64, error: Option<String>) {
        let mut guard = self.last_gateway_keychain_error.lock();
        if self.gateway_keychain_write_seq.load(Ordering::Acquire) == seq {
            *guard = error;
            drop(guard);
            self.bump_ui_revision();
        }
    }

    pub fn clear_ephemeral(&mut self) {
        self.launch_secrets.lock().clear();
        self.gateway_launch_secrets.lock().clear();
        self.invalidate_gateway_keychain_writes();
        self.prompt_queue.lock().clear();
        self.live_diagnostics.clear();
        self.bump_ui_revision();
    }

    #[inline]
    pub fn bump_ui_revision(&self) {
        self.ui_revision.fetch_add(1, Ordering::AcqRel);
        self.ui_notify.notify_waiters();
    }
}

/// Zero-UI lifecycle plugin implementing [`PawshPlugin`] for `"pawsh.rdp"`.
pub struct RdpPlugin {
    shared: Arc<RwLock<RdpSharedState>>,
}

impl RdpPlugin {
    pub fn new(shared: Arc<RwLock<RdpSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<RdpSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for RdpPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "RDP Remote Desktop",
            version: env!("CARGO_PKG_VERSION"),
            description: "RDP remote desktop sessions",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: rdp_capabilities(),
            optional_dependencies: &["pawsh.ssh", "pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = RdpPluginConfig::from_toml_value(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.sync_services(ctx.services());
            st.active = true;
        }

        ctx.register_desktop_provider(Arc::new(RdpSessionProvider::new(Arc::clone(&self.shared))))?;
        ctx.register_quick_connect(Arc::new(RdpQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_CONNECT,
                PLUGIN_ID,
                "RDP: New Connection / Profiles",
            )
            .with_description("Open the RDP remote desktop quick-connect and profile manager modal")
            .with_category("RDP")
            .with_icon(IconName::Monitor.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-y", "ctrl-alt-y"))
            .with_shortcut_hints("⌘⌥Y", "Ctrl+Alt+Y"),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_SETTINGS,
                PLUGIN_ID,
                "RDP: Preferences & Trusted Certificates",
            )
            .with_description(
                "Configure default RDP security, display, codec, experience flags, and TOFU certificates",
            )
            .with_category("RDP")
            .with_icon(IconName::Sliders.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_LOCALE_CHANGED,
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.ssh_tunnel_provider = None;
        st.clear_ephemeral();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = RdpPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(ev) => {
                let Some(rdp_ev) = RdpPluginEvent::from_plugin_event(ev) else {
                    return Vec::new();
                };
                match rdp_ev {
                    RdpPluginEvent::DiagnosticsUpdated(diag) => {
                        self.shared
                            .write()
                            .live_diagnostics
                            .insert(ev.session_id, diag);
                        return vec![HostAction::NotifyPluginUi];
                    }
                    RdpPluginEvent::PromptQueued => {
                        return vec![
                            HostAction::OpenOverlay(pawsh_plugin_api::OverlayId::new(
                                crate::OVERLAY_RDP_PROMPT,
                            )),
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    RdpPluginEvent::PromptDismissed => {
                        let empty = self.shared.read().prompt_queue.lock().is_empty();
                        return if empty {
                            vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
                        } else {
                            vec![HostAction::NotifyPluginUi]
                        };
                    }
                    RdpPluginEvent::SaveKnownHost {
                        endpoint,
                        sha256_fingerprint,
                    } => {
                        let cfg = {
                            let mut st = self.shared.write();
                            st.config.upsert_known_host(endpoint, sha256_fingerprint);
                            st.bump_ui_revision();
                            st.config.to_toml_value()
                        };
                        return vec![
                            HostAction::SavePluginConfig {
                                plugin_id: PluginId::from(PLUGIN_ID),
                                config: cfg,
                            },
                            HostAction::NotifyPluginUi,
                        ];
                    }
                }
            }
            HostEvent::SessionClosed { session_id } => {
                let mut st = self.shared.write();
                st.cancel_prompts_for_session(*session_id);
                if st.live_diagnostics.remove(session_id).is_some() {
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::LocaleChanged(_) => {
                self.shared.write().bump_ui_revision();
                return vec![HostAction::NotifyPluginUi];
            }
            _ => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SCHEME_RDP;
    use crate::i18n::RdpKey;
    use pawsh_config::PluginsConfig;
    use pawsh_core::Locale;
    use pawsh_plugin_api::{CommandId, PluginHost};
    use std::path::Path;

    #[test]
    fn plugin_host_activate_and_deactivate_purges_all_rdp_contributions() {
        let mut host = PluginHost::new();
        let (plugin, _ui) = crate::create_plugin();
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let (plugin2, _ui2) = crate::create_plugin_with_state(Arc::clone(&shared));
        drop(plugin);

        let id = host
            .register(Box::new(plugin2))
            .expect("register rdp plugin");
        assert_eq!(id.as_str(), PLUGIN_ID);

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, Path::new("."))
            .expect("activate rdp plugin");

        assert!(shared.read().active);
        assert!(host.desktop_provider(SCHEME_RDP).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        let open_cmd = host
            .commands()
            .get(&CommandId::new(CMD_OPEN_CONNECT))
            .expect("open_connect registered");
        assert_eq!(
            open_cmd.keybindings.first().map(|k| (k.macos, k.other)),
            Some((Some("cmd-alt-y"), Some("ctrl-alt-y")))
        );
        assert!(host.commands().get(&CommandId::new(CMD_SETTINGS)).is_some());
        assert!(
            host.hook_mask()
                .is_active(HookFlags::ON_TRANSPORT_INTERACTION)
        );
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));

        // Bilingual EN + zh-CN translations registered and resolvable.
        host.i18n().set_locale(Locale::En);
        assert_ne!(
            host.i18n().snapshot().msg(RdpKey::DialogTitle).as_ref(),
            RdpKey::DialogTitle.key()
        );
        host.i18n().set_locale(Locale::ZhCn);
        assert_ne!(
            host.i18n().snapshot().msg(RdpKey::DialogTitle).as_ref(),
            RdpKey::DialogTitle.key()
        );

        // Stage an ephemeral launch secret and verify deactivation purges 100% of contributions.
        shared.read().launch_secrets.lock().push(
            "10.0.0.5:3389",
            RdpCredentialSubmission {
                username: "alice".to_string(),
                domain: None,
                password: SecretString::new("ephemeral".to_string()),
            },
        );
        host.deactivate_plugin(&id).expect("deactivate rdp plugin");

        assert!(!shared.read().active);
        assert!(host.desktop_provider(SCHEME_RDP).is_none());
        assert_eq!(host.quick_connect_providers().len(), 0);
        assert!(
            host.commands()
                .get(&CommandId::new(CMD_OPEN_CONNECT))
                .is_none()
        );
        assert!(host.commands().get(&CommandId::new(CMD_SETTINGS)).is_none());
        assert!(
            !host
                .hook_mask()
                .is_active(HookFlags::ON_TRANSPORT_INTERACTION)
        );
        assert!(!host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(
            shared
                .read()
                .launch_secrets
                .lock()
                .take("10.0.0.5:3389")
                .is_none()
        );
    }

    #[test]
    fn host_events_update_diagnostics_pin_tofu_cert_and_clean_on_session_close() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut plugin = RdpPlugin::new(Arc::clone(&shared));
        let sid = SessionId::new();

        // 1. Diagnostics update populates live_diagnostics.
        let diag = RdpSessionDiagnostics {
            endpoint: "win.lan:3389".to_string(),
            security_label: "NLA/CredSSP · TLSv1_3".to_string(),
            tls_cipher: Some("TLS13_AES_256_GCM_SHA384".to_string()),
            active_codec: "EGFX ClearCodec".to_string(),
            disp_ready: true,
            cliprdr_ready: true,
            egfx_active: true,
            width: 1920,
            height: 1080,
            color_depth_bits: 32,
            ..RdpSessionDiagnostics::default()
        };
        let actions = plugin.on_host_event(&HostEvent::SessionTransportEvent(
            RdpPluginEvent::DiagnosticsUpdated(diag.clone()).into_plugin_event(sid),
        ));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(shared.read().live_diagnostics.get(&sid), Some(&diag));

        // 2. PromptQueued emits OpenOverlay(OVERLAY_RDP_PROMPT).
        let prompt_actions = plugin.on_host_event(&HostEvent::SessionTransportEvent(
            RdpPluginEvent::PromptQueued.into_plugin_event(sid),
        ));
        assert!(prompt_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == crate::OVERLAY_RDP_PROMPT
        )));

        // 3. SaveKnownHost pins fingerprint and emits SavePluginConfig.
        let fp = "ab".repeat(32);
        let save_actions = plugin.on_host_event(&HostEvent::SessionTransportEvent(
            RdpPluginEvent::SaveKnownHost {
                endpoint: "win.lan:3389".to_string(),
                sha256_fingerprint: fp.clone(),
            }
            .into_plugin_event(sid),
        ));
        assert!(save_actions.iter().any(|a| matches!(
            a,
            HostAction::SavePluginConfig { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID
        )));
        assert_eq!(
            shared.read().config.lookup_known_host("win.lan:3389"),
            Some(fp.as_str())
        );

        // 4. SessionClosed clears diagnostics and cancels any queued prompt for that session.
        let (tx, mut rx) = oneshot::channel();
        shared
            .read()
            .enqueue_prompt(ActiveRdpPrompt::TlsCertificate {
                session_id: sid,
                info: TlsCertPromptInfo {
                    endpoint: "win.lan:3389".to_string(),
                    fingerprint_sha256: fp,
                    fingerprint_display: "AB:AB".to_string(),
                    previous_fingerprint_display: None,
                    is_mismatch: false,
                    validation_error: "self-signed".to_string(),
                },
                reply: tx,
            });
        let close_actions = plugin.on_host_event(&HostEvent::SessionClosed { session_id: sid });
        assert!(
            close_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert!(!shared.read().live_diagnostics.contains_key(&sid));
        assert_eq!(shared.read().prompt_queue.lock().len(), 0);
        assert_eq!(
            rx.try_recv().err(),
            Some(oneshot::error::TryRecvError::Closed)
        );
    }
}
