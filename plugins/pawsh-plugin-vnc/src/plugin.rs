//! Zero-UI domain plugin (`VncPlugin`), `DesktopSessionProvider` (`"vnc"` + `"vncs"`),
//! shared state (`VncSharedState`), and zeroized in-memory prompt broker (`VncPromptBroker`).
//!
//! Security guarantee: passwords stay strictly inside [`VncPromptBroker`] wrapped in
//! [`pawsh_core::SecretString`] (`Zeroizing<String>`) and are handed directly to the active
//! session worker via a oneshot channel—never serialized into `config.toml`, `SessionTarget`,
//! `HostAction`, or logs.

use crate::config::{
    VNC_TRANSPORT_ID, VNCS_TRANSPORT_ID, VncPluginConfig, VncProfile, VncSecurityMode,
};
use crate::quick_connect::VncQuickConnectProvider;
use crate::rfb::auth::{InsecureAuthDecision, TlsTrustDecision, VncCredentials};
use crate::rfb::session::VncDesktopSession;
use crate::{CMD_OPEN_CONNECT, CMD_SETTINGS, PLUGIN_ID};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    DesktopSession, PluginId, SecretString, SessionId, SessionTarget, TransportError,
    TransportPluginEvent,
};
use pawsh_plugin_api::{
    CommandSpec, DesktopSessionProvider, HookFlags, HostAction, HostEvent, KeybindingSpec,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, ServiceRegistry,
    SshJumpTunnelProvider,
};
use pawsh_ui::IconName;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;

/// Transport plugin event kind emitted when a VNC session requires interactive credentials.
pub const VNC_EVENT_AUTH_PROMPT: &str = "vnc.auth_prompt";

/// Transport plugin event kind emitted when a VNC TLS TOFU handshake needs fingerprint approval.
pub const VNC_EVENT_TLS_CERT_PROMPT: &str = "vnc.tls_cert_prompt";

/// Transport plugin event kind emitted when a VNC server only offers unencrypted authentication
/// (`VncAuth` / `VeNCrypt Plain`) and the profile's `allow_insecure_auth` is `false`.
pub const VNC_EVENT_INSECURE_AUTH_PROMPT: &str = "vnc.insecure_auth_prompt";

/// Transport plugin event kind emitted when a pending cleartext-auth confirmation prompt expires
/// or is cancelled by the background session worker so the UI closes any stale modal.
pub const VNC_EVENT_INSECURE_AUTH_DISMISSED: &str = "vnc.insecure_auth_dismissed";

/// Complete capability mask declared by both [`VncPlugin`] and [`crate::VncUiPlugin`].
pub const fn vnc_capabilities() -> PluginCapabilities {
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

/// Non-secret metadata describing an active VNC interactive auth prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VncAuthPromptRequest {
    pub prompt_id: u64,
    pub session_id: SessionId,
    pub endpoint: String,
    pub scheme_label: String,
    pub requires_username: bool,
    pub default_username: Option<String>,
}

/// Non-secret metadata describing an active VNC TLS TOFU verification prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VncTlsCertPromptRequest {
    pub prompt_id: u64,
    pub session_id: SessionId,
    pub endpoint: String,
    pub fingerprint: String,
    pub expected_fingerprint: Option<String>,
    pub cert_der_len: usize,
}

/// Non-secret metadata describing an active unencrypted VNC authentication warning prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VncInsecureAuthPromptRequest {
    pub prompt_id: u64,
    pub session_id: SessionId,
    pub profile: VncProfile,
    pub endpoint: String,
    pub scheme_label: String,
    pub timeout_secs: u64,
}

/// Notification that a previously opened unencrypted-auth confirmation prompt was cancelled
/// or timed out in the session worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VncInsecureAuthDismissedEvent {
    pub prompt_id: u64,
    pub session_id: SessionId,
}

/// Lightweight live protocol status published by each active VNC session for toolbar/drawer/status pills.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VncLiveSessionInfo {
    pub rfb_version: &'static str,
    pub security_label: &'static str,
    pub encrypted: bool,
    pub continuous_updates_supported: bool,
    pub continuous_updates_active: bool,
    pub extended_desktop_size_supported: bool,
    pub qemu_extended_keys_supported: bool,
    pub extended_clipboard_supported: bool,
    pub fence_supported: bool,
    /// Active SSH jump-tunnel status badge (`"via <ssh-host> -> 127.0.0.1:<port>"`), if tunneled.
    pub via_ssh_badge: Option<String>,
}

/// Thread-safe in-memory secret & prompt broker connecting `VncUiPlugin` modals directly to
/// active `VncDesktopSession` background workers (zero secrets in `HostAction` / `config.toml`).
#[derive(Default)]
pub struct VncPromptBroker {
    next_prompt_id: AtomicU64,
    /// Optional one-shot pre-supplied password keyed by `endpoint` (`"host:port"`), consumed once
    /// when a session opened from the Connect modal authenticates and wiped immediately.
    transient_passwords: Mutex<HashMap<String, SecretString>>,
    /// Pending interactive credential prompts awaiting user submission or cancellation.
    pending_auth: Mutex<
        HashMap<
            u64,
            (
                VncAuthPromptRequest,
                oneshot::Sender<Option<VncCredentials>>,
            ),
        >,
    >,
    /// Pending TLS TOFU verification prompts awaiting user trust decision.
    pending_certs:
        Mutex<HashMap<u64, (VncTlsCertPromptRequest, oneshot::Sender<TlsTrustDecision>)>>,
    /// Pending unencrypted-auth confirmation prompts awaiting user decision or timeout.
    pending_insecure_auth: Mutex<
        HashMap<
            u64,
            (
                VncInsecureAuthPromptRequest,
                oneshot::Sender<InsecureAuthDecision>,
            ),
        >,
    >,
}

impl std::fmt::Debug for VncPromptBroker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VncPromptBroker")
            .field(
                "transient_passwords_count",
                &self.transient_passwords.lock().len(),
            )
            .field("pending_auth_count", &self.pending_auth.lock().len())
            .field("pending_certs_count", &self.pending_certs.lock().len())
            .field(
                "pending_insecure_auth_count",
                &self.pending_insecure_auth.lock().len(),
            )
            .finish_non_exhaustive()
    }
}

impl VncPromptBroker {
    /// Stashes a transient one-time password for `endpoint` right before opening a tab.
    pub fn stash_transient_password(&self, endpoint: impl Into<String>, password: SecretString) {
        if password.is_empty() {
            return;
        }
        self.transient_passwords
            .lock()
            .insert(endpoint.into(), password);
    }

    /// Consumes and removes any transient pre-supplied password for `endpoint`.
    pub fn take_transient_password(&self, endpoint: &str) -> Option<SecretString> {
        self.transient_passwords.lock().remove(endpoint)
    }

    /// Drops and zeroizes any unused transient password stashed for `endpoint`.
    pub fn clear_transient_password(&self, endpoint: &str) -> bool {
        self.transient_passwords.lock().remove(endpoint).is_some()
    }

    /// Registers an interactive auth prompt and returns `(request, receiver)`.
    pub fn open_auth_prompt(
        &self,
        session_id: SessionId,
        endpoint: String,
        scheme_label: String,
        requires_username: bool,
        default_username: Option<String>,
    ) -> (
        VncAuthPromptRequest,
        oneshot::Receiver<Option<VncCredentials>>,
    ) {
        let prompt_id = self.next_prompt_id.fetch_add(1, Ordering::AcqRel) + 1;
        let req = VncAuthPromptRequest {
            prompt_id,
            session_id,
            endpoint,
            scheme_label,
            requires_username,
            default_username,
        };
        let (tx, rx) = oneshot::channel();
        self.pending_auth
            .lock()
            .insert(prompt_id, (req.clone(), tx));
        (req, rx)
    }

    /// Resolves a pending auth prompt directly from `VncUiPlugin` with zeroized credentials
    /// (or `None` on cancel).
    pub fn resolve_auth_prompt(&self, prompt_id: u64, creds: Option<VncCredentials>) -> bool {
        let removed = self.pending_auth.lock().remove(&prompt_id);
        if let Some((_, tx)) = removed {
            let _ = tx.send(creds);
            true
        } else {
            false
        }
    }

    /// Registers an interactive TLS TOFU verification prompt and returns `(request, receiver)`.
    pub fn open_tls_cert_prompt(
        &self,
        session_id: SessionId,
        endpoint: String,
        fingerprint: String,
        expected_fingerprint: Option<String>,
        cert_der_len: usize,
    ) -> (VncTlsCertPromptRequest, oneshot::Receiver<TlsTrustDecision>) {
        let prompt_id = self.next_prompt_id.fetch_add(1, Ordering::AcqRel) + 1;
        let req = VncTlsCertPromptRequest {
            prompt_id,
            session_id,
            endpoint,
            fingerprint,
            expected_fingerprint,
            cert_der_len,
        };
        let (tx, rx) = oneshot::channel();
        self.pending_certs
            .lock()
            .insert(prompt_id, (req.clone(), tx));
        (req, rx)
    }

    /// Resolves a pending TLS TOFU prompt directly from `VncUiPlugin`.
    pub fn resolve_tls_cert_prompt(&self, prompt_id: u64, decision: TlsTrustDecision) -> bool {
        let removed = self.pending_certs.lock().remove(&prompt_id);
        if let Some((_, tx)) = removed {
            let _ = tx.send(decision);
            true
        } else {
            false
        }
    }

    /// Registers an interactive unencrypted-auth confirmation prompt and returns
    /// `(request, receiver)`.
    pub fn open_insecure_auth_prompt(
        &self,
        session_id: SessionId,
        profile: VncProfile,
        endpoint: String,
        scheme_label: String,
        timeout_secs: u64,
    ) -> (
        VncInsecureAuthPromptRequest,
        oneshot::Receiver<InsecureAuthDecision>,
    ) {
        let prompt_id = self.next_prompt_id.fetch_add(1, Ordering::AcqRel) + 1;
        let req = VncInsecureAuthPromptRequest {
            prompt_id,
            session_id,
            profile,
            endpoint,
            scheme_label,
            timeout_secs,
        };
        let (tx, rx) = oneshot::channel();
        self.pending_insecure_auth
            .lock()
            .insert(prompt_id, (req.clone(), tx));
        (req, rx)
    }

    /// Resolves a pending unencrypted-auth warning prompt directly from `VncUiPlugin`.
    pub fn resolve_insecure_auth_prompt(
        &self,
        prompt_id: u64,
        decision: InsecureAuthDecision,
    ) -> bool {
        let removed = self.pending_insecure_auth.lock().remove(&prompt_id);
        if let Some((_, tx)) = removed {
            tx.send(decision).is_ok()
        } else {
            false
        }
    }

    /// Removes a pending unencrypted-auth warning prompt (e.g. on timeout) without sending.
    pub fn cancel_insecure_auth_prompt(&self, prompt_id: u64) -> bool {
        self.pending_insecure_auth
            .lock()
            .remove(&prompt_id)
            .is_some()
    }

    /// Cancels all pending prompts owned by `session_id` (called on session close).
    pub fn cancel_session_prompts(&self, session_id: SessionId) {
        self.pending_auth
            .lock()
            .retain(|_, (req, _)| req.session_id != session_id);
        self.pending_certs
            .lock()
            .retain(|_, (req, _)| req.session_id != session_id);
        self.pending_insecure_auth
            .lock()
            .retain(|_, (req, _)| req.session_id != session_id);
    }

    /// Drops and zeroizes all transient passwords and pending prompts (called on deactivate).
    pub fn clear_all(&self) {
        self.transient_passwords.lock().clear();
        self.pending_auth.lock().clear();
        self.pending_certs.lock().clear();
        self.pending_insecure_auth.lock().clear();
    }
}

/// Thread-safe state shared across [`VncPlugin`], [`VncDesktopSessionProvider`],
/// [`VncQuickConnectProvider`], and [`crate::VncUiPlugin`].
pub struct VncSharedState {
    pub active: bool,
    pub config: VncPluginConfig,
    pub broker: Arc<VncPromptBroker>,
    pub live_sessions: HashMap<SessionId, VncLiveSessionInfo>,
    /// Decoupled ephemeral SSH `-L` tunnel provider resolved dynamically from `ServiceRegistry`.
    pub ssh_tunnel_provider: Option<Arc<dyn SshJumpTunnelProvider>>,
    pub ui_revision: Arc<AtomicU64>,
    pub ui_notify: Arc<tokio::sync::Notify>,
}

impl Default for VncSharedState {
    fn default() -> Self {
        Self {
            active: false,
            config: VncPluginConfig::default(),
            broker: Arc::new(VncPromptBroker::default()),
            live_sessions: HashMap::new(),
            ssh_tunnel_provider: None,
            ui_revision: Arc::new(AtomicU64::new(0)),
            ui_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl std::fmt::Debug for VncSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VncSharedState")
            .field("active", &self.active)
            .field("hosts_count", &self.config.hosts.len())
            .field("known_certs_count", &self.config.known_certs.len())
            .field("live_sessions_count", &self.live_sessions.len())
            .finish_non_exhaustive()
    }
}

impl VncSharedState {
    pub fn apply_config(&mut self, cfg: VncPluginConfig) {
        self.config = cfg;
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

    pub fn upsert_host(&mut self, host: VncProfile) {
        let clean = host.sanitized();
        if let Some(existing) = self.config.hosts.iter_mut().find(|h| h.id == clean.id) {
            *existing = clean;
        } else {
            self.config.hosts.push(clean);
        }
        self.bump_ui_revision();
    }

    pub fn delete_host(&mut self, id: &str) -> bool {
        let before = self.config.hosts.len();
        self.config.hosts.retain(|h| h.id != id);
        if self.config.hosts.len() == before {
            false
        } else {
            self.bump_ui_revision();
            true
        }
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(host) = self.config.hosts.iter_mut().find(|h| h.id == id) {
            host.favorite = !host.favorite;
            self.bump_ui_revision();
            true
        } else {
            false
        }
    }

    pub fn save_known_cert(&mut self, endpoint: String, fingerprint: String) {
        self.config.known_certs.insert(endpoint, fingerprint);
        self.bump_ui_revision();
    }

    /// Persists `allow_insecure_auth = true` on the matching saved VNC profile (by `id`, or
    /// creates a sanitized saved profile entry if connecting from an unsaved draft/URI).
    /// Returns `true` if configuration changed.
    pub fn allow_insecure_auth_for_profile(&mut self, profile: &VncProfile) -> bool {
        if let Some(existing) = self.config.hosts.iter_mut().find(|h| h.id == profile.id) {
            if existing.allow_insecure_auth {
                return false;
            }
            existing.allow_insecure_auth = true;
            self.bump_ui_revision();
            return true;
        }
        let mut clean = profile.clone().sanitized();
        clean.allow_insecure_auth = true;
        self.config.hosts.push(clean);
        self.bump_ui_revision();
        true
    }

    pub fn remove_known_cert(&mut self, endpoint: &str) -> bool {
        if self.config.known_certs.remove(endpoint).is_some() {
            self.bump_ui_revision();
            true
        } else {
            false
        }
    }

    pub fn clear_known_certs(&mut self) -> bool {
        if self.config.known_certs.is_empty() {
            return false;
        }
        self.config.known_certs.clear();
        self.bump_ui_revision();
        true
    }

    pub fn clear_ephemeral(&mut self) {
        self.live_sessions.clear();
        self.broker.clear_all();
        self.bump_ui_revision();
    }

    #[inline]
    pub fn bump_ui_revision(&self) {
        self.ui_revision.fetch_add(1, Ordering::AcqRel);
        self.ui_notify.notify_waiters();
    }
}

/// [`DesktopSessionProvider`] constructing pure-Rust async [`VncDesktopSession`] instances
/// for `"vnc"` (RFB/VeNCrypt) or `"vncs"` (direct TLS wrapper).
pub struct VncDesktopSessionProvider {
    scheme: &'static str,
    shared: Arc<RwLock<VncSharedState>>,
}

impl VncDesktopSessionProvider {
    pub fn new(scheme: &'static str, shared: Arc<RwLock<VncSharedState>>) -> Self {
        Self { scheme, shared }
    }
}

impl DesktopSessionProvider for VncDesktopSessionProvider {
    fn scheme(&self) -> &'static str {
        self.scheme
    }

    fn create_desktop_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn DesktopSession>, TransportError> {
        let mut profile = VncProfile::from_session_target(target)?;
        if self.scheme == VNCS_TRANSPORT_ID && profile.security_mode == VncSecurityMode::Auto {
            profile.security_mode = VncSecurityMode::TlsWrapper;
        }
        Ok(Box::new(VncDesktopSession::new(
            session_id,
            target.clone(),
            profile,
            Arc::clone(&self.shared),
        )))
    }
}

/// Helper building a [`TransportPluginEvent`] for an interactive auth prompt.
pub fn auth_prompt_plugin_event(req: VncAuthPromptRequest) -> TransportPluginEvent {
    let sid = req.session_id;
    TransportPluginEvent::new(VNC_TRANSPORT_ID, sid, VNC_EVENT_AUTH_PROMPT, req)
}

/// Helper building a [`TransportPluginEvent`] for an interactive TLS TOFU prompt.
pub fn tls_cert_prompt_plugin_event(req: VncTlsCertPromptRequest) -> TransportPluginEvent {
    let sid = req.session_id;
    TransportPluginEvent::new(VNC_TRANSPORT_ID, sid, VNC_EVENT_TLS_CERT_PROMPT, req)
}

/// Helper building a [`TransportPluginEvent`] for an interactive unencrypted-auth warning prompt.
pub fn insecure_auth_prompt_plugin_event(
    req: VncInsecureAuthPromptRequest,
) -> TransportPluginEvent {
    let sid = req.session_id;
    TransportPluginEvent::new(VNC_TRANSPORT_ID, sid, VNC_EVENT_INSECURE_AUTH_PROMPT, req)
}

/// Helper building a [`TransportPluginEvent`] dismissing an expired or cancelled unencrypted-auth prompt.
pub fn insecure_auth_dismissed_plugin_event(
    session_id: SessionId,
    prompt_id: u64,
) -> TransportPluginEvent {
    TransportPluginEvent::new(
        VNC_TRANSPORT_ID,
        session_id,
        VNC_EVENT_INSECURE_AUTH_DISMISSED,
        VncInsecureAuthDismissedEvent {
            prompt_id,
            session_id,
        },
    )
}

/// Zero-UI lifecycle plugin implementing [`PawshPlugin`] for `"pawsh.vnc"`.
pub struct VncPlugin {
    shared: Arc<RwLock<VncSharedState>>,
}

impl VncPlugin {
    pub fn new(shared: Arc<RwLock<VncSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<VncSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for VncPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "VNC Remote Desktop",
            version: env!("CARGO_PKG_VERSION"),
            description: "VNC remote desktop sessions",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: vnc_capabilities(),
            optional_dependencies: &["pawsh.ssh", "pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = VncPluginConfig::from_toml_value(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.sync_services(ctx.services());
            st.active = true;
        }

        // Register both `"vnc"` and `"vncs"` graphical desktop session providers.
        ctx.register_desktop_provider(Arc::new(VncDesktopSessionProvider::new(
            VNC_TRANSPORT_ID,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_desktop_provider(Arc::new(VncDesktopSessionProvider::new(
            VNCS_TRANSPORT_ID,
            Arc::clone(&self.shared),
        )))?;

        ctx.register_quick_connect(Arc::new(VncQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_CONNECT,
                PLUGIN_ID,
                "VNC: New Remote Desktop Connection",
            )
            .with_description("Open the VNC connection manager and saved hosts dialog")
            .with_category("VNC")
            .with_icon(IconName::ScreenShare.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-v", "ctrl-alt-v"))
            .with_shortcut_hints("⌘⌥V", "Ctrl+Alt+V"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SETTINGS, PLUGIN_ID, "VNC: Open Default Settings")
                .with_description(
                    "Configure default VNC encoding, quality, TLS policy, and display preferences",
                )
                .with_category("VNC")
                .with_icon(IconName::Sliders.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_TRANSPORT_INTERACTION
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
        let parsed = VncPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                let mut st = self.shared.write();
                st.broker.cancel_session_prompts(*session_id);
                if st.live_sessions.remove(session_id).is_some() {
                    st.bump_ui_revision();
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::LocaleChanged(_) => {
                self.shared.read().bump_ui_revision();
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
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::Path;

    #[test]
    fn vnc_plugin_registers_and_purges_desktop_providers_cleanly() {
        let mut host = PluginHost::new();
        let (domain, _ui) = crate::create_plugin();
        let id = host.register(domain).unwrap();

        assert!(host.desktop_provider(VNC_TRANSPORT_ID).is_none());
        assert!(host.desktop_provider(VNCS_TRANSPORT_ID).is_none());

        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();
        assert!(host.is_active(&id));
        assert!(host.desktop_provider(VNC_TRANSPORT_ID).is_some());
        assert!(host.desktop_provider(VNCS_TRANSPORT_ID).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_CONNECT))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_SETTINGS))
                .is_some()
        );
        assert_eq!(host.i18n().t("vnc.dialog.title"), "VNC Connection");

        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.desktop_provider(VNC_TRANSPORT_ID).is_none());
        assert!(host.desktop_provider(VNCS_TRANSPORT_ID).is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert_eq!(host.commands().all(), []);
        assert!(host.hook_mask().is_empty());
    }
}
