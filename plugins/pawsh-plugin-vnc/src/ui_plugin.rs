//! GPUI 0.3 [`UiPlugin`] companion for `"pawsh.vnc"`:
//! - Frosted Z5 VNC Connection & Saved Hosts modal (`pawsh.vnc.connect`)
//! - Interactive Z5 VNC Authentication modal (`pawsh.vnc.auth`, zeroized via `VncPromptBroker`)
//! - Interactive Z5 TLS TOFU Certificate Verification modal (`pawsh.vnc.tls_cert`)
//! - Protocol-specific LIVE controls inside `DesktopPaneView`'s live settings drawer
//!   (`render_desktop_session_controls`: encoding preset, 32/16/8-bit pixel depth, Tight JPEG,
//!   ContinuousUpdates, keyboard mode, negotiated capability badges)
//! - Global Preferences tab (`"vnc"`) for default VNC security, codec, display, and TOFU certs
//! - Status bar indicator pills for active VNC sessions

use crate::config::{
    DEFAULT_VNC_PORT, EXTRA_CONTINUOUS_UPDATES, EXTRA_ENCODING_PRESET, EXTRA_JPEG_ENABLED,
    EXTRA_KEYBOARD_MODE, EXTRA_PIXEL_FORMAT, VNC_TRANSPORT_ID, VNCS_TRANSPORT_ID,
    VncEncodingPreset, VncKeyboardMode, VncPixelFormatPreset, VncPluginConfig, VncProfile,
    VncSecurityMode, VncTlsCertPolicy, normalize_vnc_port_or_display,
};
use crate::i18n::VncKey;
use crate::plugin::{
    VNC_EVENT_AUTH_PROMPT, VNC_EVENT_INSECURE_AUTH_DISMISSED, VNC_EVENT_INSECURE_AUTH_PROMPT,
    VNC_EVENT_TLS_CERT_PROMPT, VncAuthPromptRequest, VncInsecureAuthDismissedEvent,
    VncInsecureAuthPromptRequest, VncSharedState, VncTlsCertPromptRequest, vnc_capabilities,
};
use crate::rfb::auth::{InsecureAuthDecision, TlsTrustDecision, VncCredentials};
use crate::ui_insecure_auth::{
    INSECURE_AUTH_BTN_CANCEL, handle_insecure_auth_key_down, render_insecure_auth_modal,
};
use crate::{
    CMD_DELETE_HOST_PREFIX, CMD_EDIT_HOST_PREFIX, CMD_OPEN_CONNECT, CMD_SETTINGS, OVERLAY_VNC_AUTH,
    OVERLAY_VNC_CONNECT, OVERLAY_VNC_INSECURE_AUTH, OVERLAY_VNC_TLS_CERT, PLUGIN_ID, TAB_VNC,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use parking_lot::RwLock;
use pawsh_core::{
    CoreKey, DesktopClipboardMode, DesktopLiveSettings, DesktopScalingMode, DesktopTelemetry,
    PluginId, SecretString, SessionId, SessionTarget,
};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, OverlayId, PluginActions, PluginCapabilities,
    SettingsBadgeTone, SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor,
    StatusAlign,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, IconButton,
    ListRow, Modal, SecretInput, SectionHeader, SegmentedControl, SegmentedItem, SettingRow,
    SettingsGroup, Switch, TextEditOutcome, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormField, FormKeyAction, FormKeyDispatch, HostActionSink, IconName, UiPlugin,
    WorkspaceRenderView, labeled_field, labeled_input,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
const SUB_VNC_HOSTS: &str = "hosts";
const SUB_VNC_SECURITY: &str = "security";
const SUB_VNC_DISPLAY: &str = "display";

const DRAFT_FIELDS: &[VncInputFocus] = &[
    VncInputFocus::DraftHost,
    VncInputFocus::DraftPort,
    VncInputFocus::DraftName,
    VncInputFocus::DraftUsername,
    VncInputFocus::DraftPassword,
];

const AUTH_FIELDS: &[VncInputFocus] = &[VncInputFocus::AuthUsername, VncInputFocus::AuthPassword];

const FPS_OPTIONS: [(u16, Option<&str>); 5] = [
    (15, Some("15")),
    (30, Some("30")),
    (60, Some("60")),
    (120, Some("120")),
    (0, None),
];

/// Identifies which text input inside `pawsh.vnc` currently owns keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VncInputFocus {
    DraftName,
    DraftHost,
    DraftPort,
    DraftUsername,
    DraftPassword,
    AuthUsername,
    AuthPassword,
}

/// Editable draft state backing the VNC Connection & Saved Hosts Z5 modal.
#[derive(Clone, Debug)]
pub struct VncDraftState {
    pub editing_id: Option<String>,
    pub name: TextEditState,
    pub host: TextEditState,
    pub port: TextEditState,
    pub username: TextEditState,
    /// Transient session password (never persisted; wiped on connect, cancel, or close).
    pub password: TextEditState,
    pub password_revealed: bool,
    pub via_ssh_host_id: Option<String>,
    pub security_mode: VncSecurityMode,
    pub tls_cert_policy: VncTlsCertPolicy,
    pub allow_insecure_auth: bool,
    pub encoding_preset: VncEncodingPreset,
    pub pixel_format: VncPixelFormatPreset,
    pub shared_session: bool,
    pub view_only: bool,
    pub dynamic_resize: bool,
    pub continuous_updates: bool,
    pub validation_error: Option<&'static str>,
}

impl VncDraftState {
    pub fn from_defaults(cfg: &VncPluginConfig) -> Self {
        Self {
            editing_id: None,
            name: TextEditState::default(),
            host: TextEditState::default(),
            port: TextEditState::new(DEFAULT_VNC_PORT.to_string()),
            username: TextEditState::default(),
            password: TextEditState::default(),
            password_revealed: false,
            via_ssh_host_id: None,
            security_mode: cfg.default_security_mode,
            tls_cert_policy: cfg.default_tls_cert_policy,
            allow_insecure_auth: false,
            encoding_preset: cfg.default_encoding_preset,
            pixel_format: cfg.default_pixel_format,
            shared_session: cfg.default_shared_session,
            view_only: cfg.default_view_only,
            dynamic_resize: cfg.default_dynamic_resize,
            continuous_updates: cfg.default_continuous_updates,
            validation_error: None,
        }
    }

    pub fn load_profile(&mut self, profile: &VncProfile) {
        self.editing_id = Some(profile.id.clone());
        self.name.set_text(profile.name.clone());
        self.host.set_text(profile.host.clone());
        self.port.set_text(profile.port.to_string());
        self.username
            .set_text(profile.username.clone().unwrap_or_default());
        self.wipe_password();
        self.via_ssh_host_id.clone_from(&profile.via_ssh_host_id);
        self.security_mode = profile.security_mode;
        self.tls_cert_policy = profile.tls_cert_policy;
        self.allow_insecure_auth = profile.allow_insecure_auth;
        self.encoding_preset = profile.encoding_preset;
        self.pixel_format = profile.pixel_format;
        self.shared_session = profile.shared_session;
        self.view_only = profile.view_only;
        self.dynamic_resize = profile.dynamic_resize;
        self.continuous_updates = profile.continuous_updates;
        self.validation_error = None;
    }

    /// Wipes transient password text from heap memory in-place immediately via `zeroize`.
    pub fn wipe_password(&mut self) {
        self.password.zeroize_and_clear();
        self.password_revealed = false;
    }

    pub fn build_profile(&mut self, cfg: &VncPluginConfig) -> Result<VncProfile, &'static str> {
        let host = self.host.text().trim().to_string();
        if host.is_empty() {
            let key = VncKey::DialogErrHostRequired.key();
            self.validation_error = Some(key);
            return Err(key);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            let key = VncKey::DialogErrHostInvalid.key();
            self.validation_error = Some(key);
            return Err(key);
        }

        let port_raw = self.port.text().trim().trim_start_matches(':');
        let parsed_num = port_raw
            .parse::<u16>()
            .ok()
            .ok_or(VncKey::DialogErrPortInvalid.key())
            .inspect_err(|err| self.validation_error = Some(*err))?;
        let port = if port_raw == "0" && !self.port.text().trim().starts_with(':') {
            let key = VncKey::DialogErrPortInvalid.key();
            self.validation_error = Some(key);
            return Err(key);
        } else {
            normalize_vnc_port_or_display(parsed_num)
        };
        if port == 0 {
            let key = VncKey::DialogErrPortInvalid.key();
            self.validation_error = Some(key);
            return Err(key);
        }

        self.validation_error = None;
        let mut prof = self
            .editing_id
            .as_deref()
            .and_then(|id| cfg.hosts.iter().find(|h| h.id == id))
            .cloned()
            .unwrap_or_else(|| cfg.new_profile_from_defaults());
        prof.id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        prof.name = self.name.text().trim().to_string();
        prof.host = host;
        prof.port = port;
        prof.username = {
            let u = self.username.text().trim();
            (!u.is_empty()).then(|| u.to_string())
        };
        prof.via_ssh_host_id.clone_from(&self.via_ssh_host_id);
        prof.security_mode = self.security_mode;
        prof.tls_cert_policy = self.tls_cert_policy;
        prof.allow_insecure_auth = self.allow_insecure_auth;
        prof.encoding_preset = self.encoding_preset;
        prof.pixel_format = self.pixel_format;
        prof.shared_session = self.shared_session;
        prof.view_only = self.view_only;
        prof.dynamic_resize = self.dynamic_resize;
        prof.continuous_updates = self.continuous_updates;
        Ok(prof.sanitized())
    }
}

impl Drop for VncDraftState {
    fn drop(&mut self) {
        self.wipe_password();
    }
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum VncUiMsg {
    OpenConnectDialog,
    OpenEditDialog(String),
    ResetDraft,
    CloseModal,
    FocusInput(Option<VncInputFocus>),
    SetSelection {
        focus: VncInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleDraftPasswordReveal,
    SetDraftViaSshHost(Option<String>),
    SetDraftSecurity(VncSecurityMode),
    SetDraftTlsPolicy(VncTlsCertPolicy),
    ToggleDraftAllowInsecureAuth,
    SetDraftEncoding(VncEncodingPreset),
    SetDraftPixelFormat(VncPixelFormatPreset),
    ToggleDraftShared,
    ToggleDraftViewOnly,
    ToggleDraftDynamicResize,
    ToggleDraftContinuous,
    SaveDraft,
    ConnectDraft,
    ConnectHost(VncProfile),
    EditHost(VncProfile),
    DeleteHost(String),
    ToggleFavorite(String),
    // Interactive Auth modal
    ToggleAuthPasswordReveal,
    SubmitAuthPrompt,
    CancelAuthPrompt,
    // Interactive TLS TOFU modal
    ResolveTlsPrompt(TlsTrustDecision),
    // Interactive Unencrypted-Auth Warning modal
    ResolveInsecureAuthPrompt(InsecureAuthDecision),
    // Global Settings tab actions
    SetDefaultSecurity(VncSecurityMode),
    SetDefaultTlsPolicy(VncTlsCertPolicy),
    SetDefaultEncoding(VncEncodingPreset),
    SetDefaultPixelFormat(VncPixelFormatPreset),
    SetDefaultCompression(u8),
    ToggleDefaultJpeg,
    SetDefaultJpegQuality(u8),
    SetDefaultTargetFps(u16),
    ToggleDefaultContinuous,
    SetDefaultScaling(DesktopScalingMode),
    ToggleDefaultDynamicResize,
    SetDefaultClipboard(DesktopClipboardMode),
    ToggleDefaultAutoReconnect,
    ToggleDefaultTelemetryHud,
    RemoveKnownCert(String),
    ClearKnownCerts,
}

/// GPUI foreground-thread UI plugin companion to [`crate::VncPlugin`].
pub struct VncUiPlugin {
    shared: Arc<RwLock<VncSharedState>>,
    draft: VncDraftState,
    focused_input: Option<VncInputFocus>,
    active_auth_prompt: Option<VncAuthPromptRequest>,
    auth_username: TextEditState,
    auth_password: TextEditState,
    auth_password_revealed: bool,
    active_cert_prompt: Option<VncTlsCertPromptRequest>,
    active_insecure_auth_prompt: Option<VncInsecureAuthPromptRequest>,
    insecure_auth_focus_idx: usize,
    ui_refresh_task: Option<Task<()>>,
}

impl VncUiPlugin {
    pub fn new(shared: Arc<RwLock<VncSharedState>>) -> Self {
        let draft = VncDraftState::from_defaults(&shared.read().config);
        Self {
            shared,
            draft,
            focused_input: None,
            active_auth_prompt: None,
            auth_username: TextEditState::default(),
            auth_password: TextEditState::default(),
            auth_password_revealed: false,
            active_cert_prompt: None,
            active_insecure_auth_prompt: None,
            insecure_auth_focus_idx: INSECURE_AUTH_BTN_CANCEL,
            ui_refresh_task: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> &Arc<RwLock<VncSharedState>> {
        &self.shared
    }

    fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().config.clone();
        ACTIONS.save_config(cfg.to_toml_value())
    }

    fn focused_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focused_input? {
            VncInputFocus::DraftName => Some(&mut self.draft.name),
            VncInputFocus::DraftHost => Some(&mut self.draft.host),
            VncInputFocus::DraftPort => Some(&mut self.draft.port),
            VncInputFocus::DraftUsername => Some(&mut self.draft.username),
            VncInputFocus::DraftPassword => Some(&mut self.draft.password),
            VncInputFocus::AuthUsername => Some(&mut self.auth_username),
            VncInputFocus::AuthPassword => Some(&mut self.auth_password),
        }
    }

    fn focused_edit(&self) -> Option<&TextEditState> {
        match self.focused_input? {
            VncInputFocus::DraftName => Some(&self.draft.name),
            VncInputFocus::DraftHost => Some(&self.draft.host),
            VncInputFocus::DraftPort => Some(&self.draft.port),
            VncInputFocus::DraftUsername => Some(&self.draft.username),
            VncInputFocus::DraftPassword => Some(&self.draft.password),
            VncInputFocus::AuthUsername => Some(&self.auth_username),
            VncInputFocus::AuthPassword => Some(&self.auth_password),
        }
    }

    fn is_secret_focus(&self) -> bool {
        matches!(
            self.focused_input,
            Some(VncInputFocus::DraftPassword | VncInputFocus::AuthPassword)
        )
    }

    fn clear_auth_prompt_state(&mut self) {
        self.active_auth_prompt = None;
        self.auth_username.clear();
        self.auth_password.zeroize_and_clear();
        self.auth_password_revealed = false;
    }

    pub fn handle_ui_msg(&mut self, msg: VncUiMsg) -> Vec<HostAction> {
        match msg {
            VncUiMsg::OpenConnectDialog => {
                let cfg = self.shared.read().config.clone();
                self.draft = VncDraftState::from_defaults(&cfg);
                self.focused_input = Some(VncInputFocus::DraftHost);
                vec![
                    ACTIONS.open_overlay(OVERLAY_VNC_CONNECT),
                    HostAction::NotifyPluginUi,
                ]
            }
            VncUiMsg::OpenEditDialog(id) => {
                let found = self
                    .shared
                    .read()
                    .config
                    .hosts
                    .iter()
                    .find(|h| h.id == id)
                    .cloned();
                if let Some(host) = found {
                    self.draft.load_profile(&host);
                    self.focused_input = Some(VncInputFocus::DraftHost);
                    vec![
                        ACTIONS.open_overlay(OVERLAY_VNC_CONNECT),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    self.handle_ui_msg(VncUiMsg::OpenConnectDialog)
                }
            }
            VncUiMsg::ResetDraft => {
                let cfg = self.shared.read().config.clone();
                self.draft = VncDraftState::from_defaults(&cfg);
                self.focused_input = Some(VncInputFocus::DraftHost);
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::CloseModal => {
                self.draft.wipe_password();
                if let Some(req) = self.active_auth_prompt.take() {
                    self.shared
                        .read()
                        .broker
                        .resolve_auth_prompt(req.prompt_id, None);
                }
                self.clear_auth_prompt_state();
                if let Some(req) = self.active_cert_prompt.take() {
                    self.shared
                        .read()
                        .broker
                        .resolve_tls_cert_prompt(req.prompt_id, TlsTrustDecision::Reject);
                }
                if let Some(req) = self.active_insecure_auth_prompt.take() {
                    self.shared
                        .read()
                        .broker
                        .resolve_insecure_auth_prompt(req.prompt_id, InsecureAuthDecision::Cancel);
                }
                self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
                self.focused_input = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            VncUiMsg::FocusInput(focus) => {
                self.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetSelection {
                focus,
                anchor,
                cursor,
            } => {
                self.focused_input = Some(focus);
                if let Some(edit) = self.focused_edit_mut() {
                    edit.set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftPasswordReveal => {
                self.draft.password_revealed = !self.draft.password_revealed;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDraftViaSshHost(host_id) => {
                self.draft.via_ssh_host_id = host_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDraftSecurity(sec) => {
                self.draft.security_mode = sec;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDraftTlsPolicy(pol) => {
                self.draft.tls_cert_policy = pol;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftAllowInsecureAuth => {
                self.draft.allow_insecure_auth = !self.draft.allow_insecure_auth;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDraftEncoding(enc) => {
                self.draft.encoding_preset = enc;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDraftPixelFormat(pf) => {
                self.draft.pixel_format = pf;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftShared => {
                self.draft.shared_session = !self.draft.shared_session;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftViewOnly => {
                self.draft.view_only = !self.draft.view_only;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftDynamicResize => {
                self.draft.dynamic_resize = !self.draft.dynamic_resize;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDraftContinuous => {
                self.draft.continuous_updates = !self.draft.continuous_updates;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SaveDraft => {
                let cfg = self.shared.read().config.clone();
                match self.draft.build_profile(&cfg) {
                    Ok(host) => {
                        let saved_id = host.id.clone();
                        self.draft.wipe_password();
                        self.shared.write().upsert_host(host);
                        self.draft.editing_id = Some(saved_id);
                        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            VncUiMsg::ConnectDraft => {
                let cfg = self.shared.read().config.clone();
                match self.draft.build_profile(&cfg) {
                    Ok(host) => {
                        // Stash transient zeroized password strictly in memory, then wipe field!
                        let pw_text = self.draft.password.text().to_string();
                        self.draft.wipe_password();
                        if !pw_text.is_empty() {
                            self.shared.read().broker.stash_transient_password(
                                host.endpoint_string(),
                                SecretString::new(pw_text),
                            );
                        }
                        self.focused_input = None;
                        vec![
                            HostAction::CloseOverlay,
                            HostAction::CloseSettings,
                            HostAction::OpenTab(host.to_session_target()),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            VncUiMsg::ConnectHost(host) => {
                self.draft.wipe_password();
                self.focused_input = None;
                vec![
                    HostAction::CloseOverlay,
                    HostAction::CloseSettings,
                    HostAction::OpenTab(host.to_session_target()),
                    HostAction::NotifyPluginUi,
                ]
            }
            VncUiMsg::EditHost(host) => {
                self.draft.load_profile(&host);
                self.focused_input = Some(VncInputFocus::DraftHost);
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::DeleteHost(id) => {
                let removed = self.shared.write().delete_host(&id);
                if self.draft.editing_id.as_deref() == Some(id.as_str()) {
                    let cfg = self.shared.read().config.clone();
                    self.draft = VncDraftState::from_defaults(&cfg);
                }
                if removed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            VncUiMsg::ToggleFavorite(id) => {
                if self.shared.write().toggle_favorite(&id) {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            VncUiMsg::ToggleAuthPasswordReveal => {
                self.auth_password_revealed = !self.auth_password_revealed;
                vec![HostAction::NotifyPluginUi]
            }
            VncUiMsg::SubmitAuthPrompt => {
                if let Some(req) = self.active_auth_prompt.take() {
                    let username = {
                        let u = self.auth_username.text().trim();
                        if u.is_empty() {
                            req.default_username.clone()
                        } else {
                            Some(u.to_string())
                        }
                    };
                    let password = SecretString::new(self.auth_password.text().to_string());
                    self.clear_auth_prompt_state();
                    self.focused_input = None;
                    self.shared.read().broker.resolve_auth_prompt(
                        req.prompt_id,
                        Some(VncCredentials { username, password }),
                    );
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            VncUiMsg::CancelAuthPrompt => {
                if let Some(req) = self.active_auth_prompt.take() {
                    self.shared
                        .read()
                        .broker
                        .resolve_auth_prompt(req.prompt_id, None);
                }
                self.clear_auth_prompt_state();
                self.focused_input = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            VncUiMsg::ResolveTlsPrompt(decision) => {
                let mut actions = vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                if let Some(req) = self.active_cert_prompt.take() {
                    if decision == TlsTrustDecision::TrustAndSave {
                        self.shared
                            .write()
                            .save_known_cert(req.endpoint.clone(), req.fingerprint.clone());
                        actions.insert(0, self.persist_config_action());
                    }
                    self.shared
                        .read()
                        .broker
                        .resolve_tls_cert_prompt(req.prompt_id, decision);
                }
                actions
            }
            VncUiMsg::ResolveInsecureAuthPrompt(decision) => {
                let mut actions = vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
                if let Some(req) = self.active_insecure_auth_prompt.take() {
                    if decision == InsecureAuthDecision::ConnectAndAllowProfile {
                        let changed = self
                            .shared
                            .write()
                            .allow_insecure_auth_for_profile(&req.profile);
                        if self.draft.editing_id.as_deref() == Some(req.profile.id.as_str()) {
                            self.draft.allow_insecure_auth = true;
                        }
                        if changed {
                            actions.insert(0, self.persist_config_action());
                        }
                    }
                    self.shared
                        .read()
                        .broker
                        .resolve_insecure_auth_prompt(req.prompt_id, decision);
                }
                actions
            }
            // --- Global Settings tab mutations ---
            VncUiMsg::SetDefaultSecurity(sec) => {
                self.shared.write().config.default_security_mode = sec;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultTlsPolicy(pol) => {
                self.shared.write().config.default_tls_cert_policy = pol;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultEncoding(enc) => {
                self.shared.write().config.default_encoding_preset = enc;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultPixelFormat(pf) => {
                self.shared.write().config.default_pixel_format = pf;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultCompression(lvl) => {
                self.shared.write().config.default_compression_level = lvl.min(9);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDefaultJpeg => {
                let mut st = self.shared.write();
                st.config.default_jpeg_enabled = !st.config.default_jpeg_enabled;
                drop(st);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultJpegQuality(q) => {
                self.shared.write().config.default_jpeg_quality = q.min(9);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultTargetFps(fps) => {
                self.shared.write().config.default_target_fps =
                    if fps == 0 { 0 } else { fps.clamp(1, 120) };
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDefaultContinuous => {
                let mut st = self.shared.write();
                st.config.default_continuous_updates = !st.config.default_continuous_updates;
                drop(st);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultScaling(mode) => {
                self.shared.write().config.default_scaling_mode = mode;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDefaultDynamicResize => {
                let mut st = self.shared.write();
                st.config.default_dynamic_resize = !st.config.default_dynamic_resize;
                drop(st);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::SetDefaultClipboard(mode) => {
                self.shared.write().config.default_clipboard_mode = mode;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDefaultAutoReconnect => {
                let mut st = self.shared.write();
                st.config.default_auto_reconnect = !st.config.default_auto_reconnect;
                drop(st);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::ToggleDefaultTelemetryHud => {
                let mut st = self.shared.write();
                st.config.default_show_telemetry_hud = !st.config.default_show_telemetry_hud;
                drop(st);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            VncUiMsg::RemoveKnownCert(endpoint) => {
                if self.shared.write().remove_known_cert(&endpoint) {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            VncUiMsg::ClearKnownCerts => {
                if self.shared.write().clear_known_certs() {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
        }
    }

    fn render_connect_modal(
        &self,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> AnyElement {
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let saved_hosts = self.shared.read().config.hosts.clone();

        let card_w = 600.0_f32;
        let modal_max_h = 680.0_f32;

        let dismiss_sink = Rc::clone(sink);
        let cancel_sink = Rc::clone(sink);
        let save_sink = Rc::clone(sink);
        let connect_sink = Rc::clone(sink);
        let tls_sink = Rc::clone(sink);
        let insecure_auth_sink = Rc::clone(sink);
        let depth_sink = Rc::clone(sink);
        let shared_sink = Rc::clone(sink);
        let vo_sink = Rc::clone(sink);
        let resize_sink = Rc::clone(sink);
        let cont_sink = Rc::clone(sink);
        let pw_focus_sink = Rc::clone(sink);
        let pw_reveal_sink = Rc::clone(sink);
        let pw_sel_sink = Rc::clone(sink);

        let mut sec_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
        for (idx, m) in VncSecurityMode::ALL.iter().enumerate() {
            let sec_sink = Rc::clone(sink);
            let mode = *m;
            sec_seg = sec_seg.child(
                Chip::new(("vnc-draft-sec", idx), m.label(), ct)
                    .active(self.draft.security_mode == mode)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        sec_sink(
                            HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDraftSecurity(mode)),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let tls_seg = SegmentedControl::new(
            "vnc-draft-tls",
            VncTlsCertPolicy::ALL
                .iter()
                .map(|p| SegmentedItem::new(p.label()))
                .collect(),
            self.draft.tls_cert_policy.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .compact()
        .motion(motion)
        .on_change(move |idx, w, cx| {
            tls_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    VncUiMsg::SetDraftTlsPolicy(VncTlsCertPolicy::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let mut enc_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
        for (idx, e) in VncEncodingPreset::ALL.iter().enumerate() {
            let enc_sink = Rc::clone(sink);
            let enc = *e;
            enc_seg = enc_seg.child(
                Chip::new(("vnc-draft-enc", idx), e.label(), ct)
                    .active(self.draft.encoding_preset == enc)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        enc_sink(
                            HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDraftEncoding(enc)),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let depth_seg = SegmentedControl::new(
            "vnc-draft-depth",
            VncPixelFormatPreset::ALL
                .iter()
                .map(|p| SegmentedItem::new(p.label()))
                .collect(),
            self.draft.pixel_format.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .compact()
        .motion(motion)
        .on_change(move |idx, w, cx| {
            depth_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    VncUiMsg::SetDraftPixelFormat(VncPixelFormatPreset::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let pw_input = labeled_field(
            view.msg(VncKey::DialogFieldPassword),
            SecretInput::new(
                "vnc-input-password",
                "",
                self.draft.password_revealed,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .state(&self.draft.password)
            .size(ControlSize::Sm)
            .focused(self.focused_input == Some(VncInputFocus::DraftPassword))
            .placeholder(view.msg(VncKey::DialogPlaceholderPassword))
            .motion(motion)
            .on_focus(move |w, cx| {
                pw_focus_sink(
                    ACTIONS.message(VncUiMsg::FocusInput(Some(VncInputFocus::DraftPassword))),
                    w,
                    cx,
                );
            })
            .on_toggle_reveal(move |w, cx| {
                pw_reveal_sink(ACTIONS.message(VncUiMsg::ToggleDraftPasswordReveal), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                pw_sel_sink(
                    ACTIONS.message(VncUiMsg::SetSelection {
                        focus: VncInputFocus::DraftPassword,
                        anchor,
                        cursor,
                    }),
                    w,
                    cx,
                );
            }),
            ct,
        );

        let mut saved_col = div().w_full().flex().flex_col().gap(px(4.0));
        if saved_hosts.is_empty() {
            saved_col = saved_col.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(VncKey::DialogNoSaved)),
            );
        } else {
            for (idx, host) in saved_hosts.into_iter().enumerate() {
                let h_conn = host.clone();
                let h_edit = host.clone();
                let h_del = host.id.clone();
                let c_sink = Rc::clone(sink);
                let e_sink = Rc::clone(sink);
                let d_sink = Rc::clone(sink);
                let badge = if matches!(
                    host.security_mode,
                    VncSecurityMode::TlsWrapper | VncSecurityMode::RequireTls
                ) {
                    view.msg(VncKey::QcBadgeVncs)
                } else {
                    view.msg(VncKey::QcBadgeVnc)
                };
                let is_row_editing = self.draft.editing_id.as_deref() == Some(host.id.as_str());
                saved_col = saved_col.child(
                    ListRow::new(("vnc-saved-row", idx), host.display_name(), ct)
                        .subtitle(host.display_subtitle())
                        .icon(IconName::ScreenShare)
                        .selected(is_row_editing)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            c_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    VncUiMsg::ConnectHost(h_conn.clone()),
                                ),
                                w,
                                cx,
                            );
                        })
                        .trailing({
                            let mut trailing = div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                            if let Some(ref ssh_id) = host.via_ssh_host_id {
                                trailing = trailing.child(
                                    Badge::new(
                                        crate::via_ssh::saved_row_via_ssh_badge(ssh_id, view),
                                        ct,
                                    )
                                    .tone(Tone::Accent),
                                );
                            }
                            trailing
                                .child(Badge::new(badge, ct).tone(Tone::Accent))
                                .child(
                                    IconButton::new(("vnc-edit-btn", idx), IconName::Edit, ct)
                                        .variant(ButtonVariant::Ghost)
                                        .box_size(22.0)
                                        .icon_size(13.0)
                                        .active(is_row_editing)
                                        .tooltip(view.msg(CoreKey::CommonEdit))
                                        .motion(motion)
                                        .on_click(move |w, cx| {
                                            cx.stop_propagation();
                                            e_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    VncUiMsg::EditHost(h_edit.clone()),
                                                ),
                                                w,
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    IconButton::new(("vnc-del-btn", idx), IconName::Trash, ct)
                                        .variant(ButtonVariant::Ghost)
                                        .danger_hover(true)
                                        .box_size(22.0)
                                        .icon_size(13.0)
                                        .tooltip(view.msg(CoreKey::CommonDelete))
                                        .motion(motion)
                                        .on_click(move |w, cx| {
                                            cx.stop_propagation();
                                            d_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    VncUiMsg::DeleteHost(h_del.clone()),
                                                ),
                                                w,
                                                cx,
                                            );
                                        }),
                                )
                        }),
                );
            }
        }

        let editing_host_id = self.draft.editing_id.clone();
        let is_editing = editing_host_id.is_some();
        let editing_subtitle = editing_host_id.as_deref().map(|id| {
            let name = self.draft.name.text().trim();
            if name.is_empty() {
                let host = self.draft.host.text().trim();
                SharedString::from(if host.is_empty() {
                    id.to_string()
                } else {
                    host.to_string()
                })
            } else {
                SharedString::from(name.to_string())
            }
        });
        let new_sink = Rc::clone(sink);
        let mut endpoint_header = SectionHeader::new(view.msg(VncKey::DialogSecEndpoint), ct);
        if is_editing {
            endpoint_header = endpoint_header.trailing_element(
                Button::new("vnc-draft-new", view.msg(VncKey::DialogBtnNew), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        new_sink(
                            HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ResetDraft),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let mut footer_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(8.0));
        if let Some(edit_id) = editing_host_id {
            let del_sink = Rc::clone(sink);
            footer_row = footer_row.justify_between().child(
                Button::new("vnc-modal-delete", view.msg(CoreKey::CommonDelete), ct)
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        del_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::DeleteHost(edit_id.clone()),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        } else {
            footer_row = footer_row.justify_end();
        }
        footer_row = footer_row.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new("vnc-modal-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            cancel_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::CloseModal),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new(
                        "vnc-modal-save",
                        view.msg(if is_editing {
                            VncKey::DialogBtnUpdate
                        } else {
                            VncKey::DialogBtnSave
                        }),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        save_sink(
                            HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SaveDraft),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new("vnc-modal-connect", view.msg(VncKey::DialogBtnConnect), ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::ScreenShare)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            connect_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ConnectDraft),
                                w,
                                cx,
                            );
                        }),
                ),
        );

        let mut modal = Modal::new("vnc-connect-modal", ct)
            .width(card_w)
            .max_height(modal_max_h)
            .scrollable(true)
            .icon(IconName::ScreenShare)
            .title(view.msg(if is_editing {
                VncKey::DialogTitleEdit
            } else {
                VncKey::DialogTitle
            }));
        if let Some(sub) = editing_subtitle {
            modal = modal.subtitle(sub);
        }
        let mut modal = modal
            .close_icon(IconName::Close)
            .close_tooltip(view.msg(CoreKey::CommonClose))
            .motion(motion)
            .on_dismiss(move |w, cx| {
                dismiss_sink(
                    HostAction::plugin_message(PLUGIN_ID, VncUiMsg::CloseModal),
                    w,
                    cx,
                );
            })
            .footer(footer_row)
            .child(endpoint_header)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(180.0))
                            .child(render_labeled_input(
                                "vnc-input-host",
                                view.msg(VncKey::DialogFieldHost),
                                &self.draft.host,
                                view.msg(VncKey::DialogPlaceholderHost),
                                VncInputFocus::DraftHost,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(VncKey::DialogErrHostRequired.key())
                                    || self.draft.validation_error
                                        == Some(VncKey::DialogErrHostInvalid.key()),
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .w(ui_rem(136.0))
                            .flex_shrink_0()
                            .child(render_labeled_input(
                                "vnc-input-port",
                                view.msg(VncKey::DialogFieldPort),
                                &self.draft.port,
                                "5900",
                                VncInputFocus::DraftPort,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(VncKey::DialogErrPortInvalid.key()),
                                view,
                                sink,
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(160.0))
                            .child(render_labeled_input(
                                "vnc-input-name",
                                view.msg(VncKey::DialogFieldName),
                                &self.draft.name,
                                view.msg(VncKey::DialogPlaceholderName),
                                VncInputFocus::DraftName,
                                self.focused_input,
                                false,
                                false,
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(160.0))
                            .child(render_labeled_input(
                                "vnc-input-user",
                                view.msg(VncKey::DialogFieldUsername),
                                &self.draft.username,
                                "ubuntu",
                                VncInputFocus::DraftUsername,
                                self.focused_input,
                                true,
                                false,
                                view,
                                sink,
                            )),
                    ),
            )
            .child(pw_input)
            .child(crate::via_ssh::render_via_ssh_picker(
                self.draft.via_ssh_host_id.as_deref(),
                view,
                motion,
                sink,
            ))
            .child(labeled_field(
                view.msg(VncKey::DialogFieldSecurity),
                sec_seg,
                ct,
            ))
            .child(labeled_field(
                view.msg(VncKey::DialogFieldTlsPolicy),
                tls_seg,
                ct,
            ));

        if self.draft.tls_cert_policy == VncTlsCertPolicy::AcceptInvalid {
            modal = modal.child(
                Banner::new(
                    "vnc-draft-insecure-tls",
                    view.msg(VncKey::SettingsInsecureWarning),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion),
            );
        }

        let allow_insecure_label = view.msg(VncKey::DialogFieldAllowInsecureAuth);
        modal = modal.child(
            SettingsGroup::new(ct).motion(motion).child(
                ToggleRow::new(
                    "vnc-draft-allow-insecure-auth",
                    allow_insecure_label.clone(),
                    self.draft.allow_insecure_auth,
                    ct,
                )
                .subtitle(view.msg(VncKey::DialogHintAllowInsecureAuth))
                .a11y_label(allow_insecure_label)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_toggle(move |w, cx| {
                    insecure_auth_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::ToggleDraftAllowInsecureAuth,
                        ),
                        w,
                        cx,
                    );
                }),
            ),
        );

        if self.draft.allow_insecure_auth {
            modal = modal.child(
                Banner::new(
                    "vnc-draft-allow-insecure-warn",
                    view.msg(VncKey::DialogWarnAllowInsecureAuth),
                    ct,
                )
                .tone(Tone::Warning)
                .icon(IconName::ShieldAlert)
                .motion(motion),
            );
        }

        modal = modal
            .child(SectionHeader::new(
                view.msg(VncKey::DialogSecPerformance),
                ct,
            ))
            .child(labeled_field(
                view.msg(VncKey::DialogFieldEncoding),
                enc_seg,
                ct,
            ))
            .child(labeled_field(
                view.msg(VncKey::DialogFieldDepth),
                depth_seg,
                ct,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        Checkbox::new(
                            "vnc-draft-shared",
                            self.draft.shared_session,
                            IconName::Check,
                            ct,
                        )
                        .label(view.msg(VncKey::DialogFieldShared))
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            shared_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ToggleDraftShared),
                                w,
                                cx,
                            );
                        }),
                    )
                    .child(
                        Checkbox::new(
                            "vnc-draft-viewonly",
                            self.draft.view_only,
                            IconName::Check,
                            ct,
                        )
                        .label(view.msg(VncKey::DialogFieldViewOnly))
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            vo_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    VncUiMsg::ToggleDraftViewOnly,
                                ),
                                w,
                                cx,
                            );
                        }),
                    )
                    .child(
                        Checkbox::new(
                            "vnc-draft-resize",
                            self.draft.dynamic_resize,
                            IconName::Check,
                            ct,
                        )
                        .label(view.msg(VncKey::DialogFieldDynamicResize))
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            resize_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    VncUiMsg::ToggleDraftDynamicResize,
                                ),
                                w,
                                cx,
                            );
                        }),
                    )
                    .child(
                        Checkbox::new(
                            "vnc-draft-cont",
                            self.draft.continuous_updates,
                            IconName::Check,
                            ct,
                        )
                        .label(view.msg(VncKey::DialogFieldContinuous))
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            cont_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    VncUiMsg::ToggleDraftContinuous,
                                ),
                                w,
                                cx,
                            );
                        }),
                    ),
            );

        if let Some(err_key) = self.draft.validation_error {
            modal = modal.child(
                Banner::new("vnc-draft-err", view.tr(err_key), ct)
                    .tone(Tone::Danger)
                    .motion(motion),
            );
        }

        modal = modal
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(view.msg(VncKey::DialogSecSaved), ct))
            .child(saved_col);

        modal.into_any_element()
    }

    fn render_auth_modal(
        &self,
        req: &VncAuthPromptRequest,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> AnyElement {
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let dismiss_sink = Rc::clone(sink);
        let cancel_sink = Rc::clone(sink);
        let submit_sink = Rc::clone(sink);
        let pw_focus_sink = Rc::clone(sink);
        let pw_reveal_sink = Rc::clone(sink);
        let pw_sel_sink = Rc::clone(sink);

        let mut modal = Modal::new("vnc-auth-modal", ct)
            .width(440.0)
            .max_height(520.0)
            .scrollable(true)
            .icon(IconName::Key)
            .title(view.msg(VncKey::AuthTitle))
            .close_icon(IconName::Close)
            .close_tooltip(view.msg(CoreKey::CommonClose))
            .motion(motion)
            .on_dismiss(move |w, cx| {
                dismiss_sink(
                    HostAction::plugin_message(PLUGIN_ID, VncUiMsg::CancelAuthPrompt),
                    w,
                    cx,
                );
            })
            .footer(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(ui_rem(6.0))
                    .child(
                        Button::new("vnc-auth-cancel", view.msg(CoreKey::CommonCancel), ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                cancel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::CancelAuthPrompt,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("vnc-auth-submit", view.msg(VncKey::AuthBtnSubmit), ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                submit_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::SubmitAuthPrompt,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            )
            .child(
                div()
                    .text_size(ui_rem(12.0))
                    .text_color(ct.text_muted)
                    .child(view.fmt(VncKey::auth_subtitle(&req.endpoint, &req.scheme_label))),
            );

        if req.requires_username {
            modal = modal.child(render_labeled_input(
                "vnc-auth-user",
                view.msg(VncKey::DialogFieldUsername),
                &self.auth_username,
                "username",
                VncInputFocus::AuthUsername,
                self.focused_input,
                true,
                false,
                view,
                sink,
            ));
        }

        modal = modal.child(labeled_field(
            view.msg(VncKey::DialogFieldPassword),
            SecretInput::new(
                "vnc-auth-pass",
                "",
                self.auth_password_revealed,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .state(&self.auth_password)
            .size(ControlSize::Sm)
            .focused(self.focused_input == Some(VncInputFocus::AuthPassword))
            .motion(motion)
            .on_focus(move |w, cx| {
                pw_focus_sink(
                    ACTIONS.message(VncUiMsg::FocusInput(Some(VncInputFocus::AuthPassword))),
                    w,
                    cx,
                );
            })
            .on_toggle_reveal(move |w, cx| {
                pw_reveal_sink(ACTIONS.message(VncUiMsg::ToggleAuthPasswordReveal), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                pw_sel_sink(
                    ACTIONS.message(VncUiMsg::SetSelection {
                        focus: VncInputFocus::AuthPassword,
                        anchor,
                        cursor,
                    }),
                    w,
                    cx,
                );
            }),
            ct,
        ));

        modal.into_any_element()
    }

    fn render_tls_cert_modal(
        req: &VncTlsCertPromptRequest,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> AnyElement {
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let is_mismatch = req.expected_fingerprint.is_some();

        let dismiss_sink = Rc::clone(sink);
        let reject_sink = Rc::clone(sink);
        let once_sink = Rc::clone(sink);
        let save_sink = Rc::clone(sink);

        let mut modal = Modal::new("vnc-tls-cert-modal", ct)
            .width(520.0)
            .max_height(560.0)
            .scrollable(true)
            .icon(if is_mismatch {
                IconName::ShieldAlert
            } else {
                IconName::Lock
            })
            .title(view.msg(if is_mismatch {
                VncKey::CertMismatchTitle
            } else {
                VncKey::CertTitle
            }))
            .close_icon(IconName::Close)
            .close_tooltip(view.msg(CoreKey::CommonClose))
            .motion(motion)
            .on_dismiss(move |w, cx| {
                dismiss_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        VncUiMsg::ResolveTlsPrompt(TlsTrustDecision::Reject),
                    ),
                    w,
                    cx,
                );
            })
            .footer(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(ui_rem(6.0))
                    .child(
                        Button::new("vnc-cert-reject", view.msg(VncKey::CertBtnReject), ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                reject_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::ResolveTlsPrompt(TlsTrustDecision::Reject),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("vnc-cert-once", view.msg(VncKey::CertBtnAcceptOnce), ct)
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                once_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::ResolveTlsPrompt(TlsTrustDecision::AcceptOnce),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("vnc-cert-save", view.msg(VncKey::CertBtnTrustSave), ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                save_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::ResolveTlsPrompt(TlsTrustDecision::TrustAndSave),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            );

        if is_mismatch {
            modal = modal.child(
                Banner::new(
                    "vnc-cert-mismatch-banner",
                    view.fmt(VncKey::cert_mismatch_desc(&req.endpoint)),
                    ct,
                )
                .tone(Tone::Danger)
                .motion(motion),
            );
            if let Some(ref prev_fp) = req.expected_fingerprint {
                modal = modal.child(labeled_field(
                    view.msg(VncKey::CertExpectedLabel),
                    div()
                        .id("vnc-cert-expected-fp")
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .p(ui_rem(8.0))
                        .rounded(ui_rem(6.0))
                        .bg(ct.surface)
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .child(prev_fp.clone())
                        .smooth_scroll()
                        .motion(motion),
                    ct,
                ));
            }
        } else {
            modal = modal.child(
                div()
                    .text_size(ui_rem(12.0))
                    .text_color(ct.text_muted)
                    .child(view.fmt(VncKey::cert_new_desc(&req.endpoint))),
            );
        }

        modal = modal.child(labeled_field(
            view.msg(VncKey::CertReceivedLabel),
            div()
                .id("vnc-cert-received-fp")
                .w_full()
                .min_w(ui_rem(0.0))
                .overflow_x_scroll()
                .whitespace_nowrap()
                .p(ui_rem(8.0))
                .rounded(ui_rem(6.0))
                .bg(ct.surface)
                .text_size(ui_rem(11.0))
                .text_color(ct.text)
                .child(req.fingerprint.clone())
                .smooth_scroll()
                .motion(motion),
            ct,
        ));

        modal.into_any_element()
    }
}

impl Drop for VncUiPlugin {
    fn drop(&mut self) {
        self.draft.wipe_password();
        self.clear_auth_prompt_state();
    }
}

impl UiPlugin for VncUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        vnc_capabilities()
    }

    fn priority(&self) -> i32 {
        52
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_TRANSPORT_INTERACTION | HookFlags::ON_SESSION_CLOSED
    }

    fn on_activate(
        &mut self,
        _config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let notify = Arc::clone(&self.shared.read().ui_notify);
        let rev = Arc::clone(&self.shared.read().ui_revision);
        let shared = Arc::clone(&self.shared);
        self.ui_refresh_task = Some(pawsh_ui::spawn_notify_refresh_task(
            notify,
            move || {
                if shared.read().active {
                    Some(rev.load(Ordering::Acquire))
                } else {
                    None
                }
            },
            window,
            cx,
        ));
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui_refresh_task = None;
        self.draft.wipe_password();
        self.clear_auth_prompt_state();
        self.active_cert_prompt = None;
        self.active_insecure_auth_prompt = None;
        self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
        self.focused_input = None;
        Vec::new()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.is_some_and(|id| {
            matches!(
                id.as_str(),
                OVERLAY_VNC_CONNECT
                    | OVERLAY_VNC_AUTH
                    | OVERLAY_VNC_TLS_CERT
                    | OVERLAY_VNC_INSECURE_AUTH
            )
        })
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(vnc_msg) = msg.downcast::<VncUiMsg>() {
            return self.handle_ui_msg(*vnc_msg);
        }
        Vec::new()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(ev) if ev.transport_id == VNC_TRANSPORT_ID => {
                if ev.kind == VNC_EVENT_AUTH_PROMPT
                    && let Some(req) = ev.downcast_ref::<VncAuthPromptRequest>()
                {
                    self.active_auth_prompt = Some(req.clone());
                    self.auth_username
                        .set_text(req.default_username.clone().unwrap_or_default());
                    self.auth_password.zeroize_and_clear();
                    self.auth_password_revealed = false;
                    self.focused_input = Some(
                        if req.requires_username && self.auth_username.text().is_empty() {
                            VncInputFocus::AuthUsername
                        } else {
                            VncInputFocus::AuthPassword
                        },
                    );
                    return vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_VNC_AUTH)),
                        HostAction::NotifyPluginUi,
                    ];
                }
                if ev.kind == VNC_EVENT_TLS_CERT_PROMPT
                    && let Some(req) = ev.downcast_ref::<VncTlsCertPromptRequest>()
                {
                    self.active_cert_prompt = Some(req.clone());
                    self.focused_input = None;
                    return vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_VNC_TLS_CERT)),
                        HostAction::NotifyPluginUi,
                    ];
                }
                if ev.kind == VNC_EVENT_INSECURE_AUTH_PROMPT
                    && let Some(req) = ev.downcast_ref::<VncInsecureAuthPromptRequest>()
                {
                    self.active_insecure_auth_prompt = Some(req.clone());
                    self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
                    self.focused_input = None;
                    return vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_VNC_INSECURE_AUTH)),
                        HostAction::NotifyPluginUi,
                    ];
                }
                if ev.kind == VNC_EVENT_INSECURE_AUTH_DISMISSED
                    && let Some(dismissed) = ev.downcast_ref::<VncInsecureAuthDismissedEvent>()
                    && self
                        .active_insecure_auth_prompt
                        .as_ref()
                        .is_some_and(|r| r.prompt_id == dismissed.prompt_id)
                {
                    self.active_insecure_auth_prompt = None;
                    self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
            }
            HostEvent::SessionClosed { session_id } => {
                if self
                    .active_auth_prompt
                    .as_ref()
                    .is_some_and(|r| r.session_id == *session_id)
                {
                    self.clear_auth_prompt_state();
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
                if self
                    .active_cert_prompt
                    .as_ref()
                    .is_some_and(|r| r.session_id == *session_id)
                {
                    self.active_cert_prompt = None;
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
                if self
                    .active_insecure_auth_prompt
                    .as_ref()
                    .is_some_and(|r| r.session_id == *session_id)
                {
                    self.active_insecure_auth_prompt = None;
                    self.insecure_auth_focus_idx = INSECURE_AUTH_BTN_CANCEL;
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        crate::via_ssh::sync_vnc_ssh_service(&self.shared, view.services);
        match command_id.as_str() {
            CMD_OPEN_CONNECT => self.handle_ui_msg(VncUiMsg::OpenConnectDialog),
            CMD_SETTINGS => vec![HostAction::open_settings_tab(TAB_VNC)],
            other => {
                if let Some(id) = other.strip_prefix(CMD_EDIT_HOST_PREFIX) {
                    self.handle_ui_msg(VncUiMsg::OpenEditDialog(id.to_string()))
                } else if let Some(id) = other.strip_prefix(CMD_DELETE_HOST_PREFIX) {
                    self.handle_ui_msg(VncUiMsg::DeleteHost(id.to_string()))
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let overlay = view.active_overlay.map(OverlayId::as_str)?;
        match overlay {
            OVERLAY_VNC_CONNECT => {
                let masked = self.is_secret_focus();
                match FormKeyDispatch::dispatch_keystroke(
                    keystroke,
                    self.focused_edit_mut(),
                    masked,
                    cx,
                ) {
                    FormKeyAction::Dismiss => Some(self.handle_ui_msg(VncUiMsg::CloseModal)),
                    FormKeyAction::Submit => Some(self.handle_ui_msg(VncUiMsg::ConnectDraft)),
                    FormKeyAction::FocusNext => {
                        self.focused_input =
                            FormKeyDispatch::cycle_focus(DRAFT_FIELDS, self.focused_input, false);
                        Some(vec![HostAction::NotifyPluginUi])
                    }
                    FormKeyAction::FocusPrev => {
                        self.focused_input =
                            FormKeyDispatch::cycle_focus(DRAFT_FIELDS, self.focused_input, true);
                        Some(vec![HostAction::NotifyPluginUi])
                    }
                    FormKeyAction::Edited(
                        TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged,
                    ) => {
                        self.draft.validation_error = None;
                        Some(vec![HostAction::NotifyPluginUi])
                    }
                    FormKeyAction::Edited(TextEditOutcome::Ignored) | FormKeyAction::Consumed => {
                        Some(Vec::new())
                    }
                }
            }
            OVERLAY_VNC_AUTH => {
                let masked = self.is_secret_focus();
                let requires_username = self
                    .active_auth_prompt
                    .as_ref()
                    .is_some_and(|r| r.requires_username);
                match FormKeyDispatch::dispatch_keystroke(
                    keystroke,
                    self.focused_edit_mut(),
                    masked,
                    cx,
                ) {
                    FormKeyAction::Dismiss => Some(self.handle_ui_msg(VncUiMsg::CancelAuthPrompt)),
                    FormKeyAction::Submit => Some(self.handle_ui_msg(VncUiMsg::SubmitAuthPrompt)),
                    FormKeyAction::FocusNext => {
                        if requires_username {
                            self.focused_input = FormKeyDispatch::cycle_focus(
                                AUTH_FIELDS,
                                self.focused_input,
                                false,
                            );
                            Some(vec![HostAction::NotifyPluginUi])
                        } else {
                            Some(Vec::new())
                        }
                    }
                    FormKeyAction::FocusPrev => {
                        if requires_username {
                            self.focused_input =
                                FormKeyDispatch::cycle_focus(AUTH_FIELDS, self.focused_input, true);
                            Some(vec![HostAction::NotifyPluginUi])
                        } else {
                            Some(Vec::new())
                        }
                    }
                    FormKeyAction::Edited(
                        TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged,
                    ) => Some(vec![HostAction::NotifyPluginUi]),
                    FormKeyAction::Edited(TextEditOutcome::Ignored) | FormKeyAction::Consumed => {
                        Some(Vec::new())
                    }
                }
            }
            OVERLAY_VNC_TLS_CERT => {
                match FormKeyDispatch::dispatch_keystroke(keystroke, None, false, cx) {
                    FormKeyAction::Dismiss => Some(
                        self.handle_ui_msg(VncUiMsg::ResolveTlsPrompt(TlsTrustDecision::Reject)),
                    ),
                    _ => Some(Vec::new()),
                }
            }
            OVERLAY_VNC_INSECURE_AUTH => {
                let prev = self.insecure_auth_focus_idx;
                if let Some(msg) =
                    handle_insecure_auth_key_down(keystroke, &mut self.insecure_auth_focus_idx)
                {
                    Some(self.handle_ui_msg(msg))
                } else if self.insecure_auth_focus_idx != prev {
                    Some(vec![HostAction::NotifyPluginUi])
                } else {
                    Some(Vec::new())
                }
            }
            _ => None,
        }
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.wants_input(view) {
            return None;
        }
        let edit = self.focused_edit_mut()?;
        if FormKeyDispatch::handle_paste(edit, text) {
            self.draft.validation_error = None;
            Some(vec![HostAction::NotifyPluginUi])
        } else {
            Some(Vec::new())
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.wants_input(view) {
            return None;
        }
        let masked = self.is_secret_focus();
        let edit = self.focused_edit()?;
        Some(FormKeyDispatch::handle_copy(edit, masked))
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        crate::via_ssh::sync_vnc_ssh_service(&self.shared, view.services);
        match overlay_id.as_str() {
            OVERLAY_VNC_CONNECT => Some(self.render_connect_modal(view, sink)),
            OVERLAY_VNC_AUTH => self
                .active_auth_prompt
                .as_ref()
                .map(|req| self.render_auth_modal(req, view, sink)),
            OVERLAY_VNC_TLS_CERT => self
                .active_cert_prompt
                .as_ref()
                .map(|req| Self::render_tls_cert_modal(req, view, sink)),
            OVERLAY_VNC_INSECURE_AUTH => self.active_insecure_auth_prompt.as_ref().map(|req| {
                render_insecure_auth_modal(req, self.insecure_auth_focus_idx, view, sink)
            }),
            _ => None,
        }
    }

    fn provides_desktop_controls(&self) -> bool {
        true
    }

    fn render_desktop_session_controls(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
        live_settings: &DesktopLiveSettings,
        _telemetry: &DesktopTelemetry,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if target.transport_id != VNC_TRANSPORT_ID && target.transport_id != VNCS_TRANSPORT_ID {
            return None;
        }

        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let info = self.shared.read().live_sessions.get(&session_id).cloned();

        let cur_enc = live_settings
            .protocol_extra
            .get(EXTRA_ENCODING_PRESET)
            .and_then(serde_json::Value::as_str)
            .and_then(VncEncodingPreset::parse)
            .unwrap_or_default();
        let cur_pf = live_settings
            .protocol_extra
            .get(EXTRA_PIXEL_FORMAT)
            .and_then(serde_json::Value::as_str)
            .and_then(VncPixelFormatPreset::parse)
            .unwrap_or_default();
        let cur_jpeg = live_settings
            .protocol_extra
            .get(EXTRA_JPEG_ENABLED)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let cur_cont = live_settings
            .protocol_extra
            .get(EXTRA_CONTINUOUS_UPDATES)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let cur_kb = live_settings
            .protocol_extra
            .get(EXTRA_KEYBOARD_MODE)
            .and_then(serde_json::Value::as_str)
            .and_then(VncKeyboardMode::parse)
            .unwrap_or_default();

        let base1 = live_settings.clone();
        let base2 = live_settings.clone();
        let base3 = live_settings.clone();
        let base4 = live_settings.clone();
        let base5 = live_settings.clone();
        let s1 = Rc::clone(sink);
        let s2 = Rc::clone(sink);
        let s3 = Rc::clone(sink);
        let s4 = Rc::clone(sink);
        let s5 = Rc::clone(sink);

        let mut badges = div().w_full().flex().flex_wrap().gap(px(4.0));
        if let Some(ref st) = info {
            if let Some(ref tunnel_badge) = st.via_ssh_badge {
                badges = badges.child(Badge::new(tunnel_badge.clone(), ct).tone(Tone::Accent));
            }
            if !st.rfb_version.is_empty() {
                badges = badges.child(Badge::new(st.rfb_version, ct).tone(Tone::Neutral));
            }
            if !st.security_label.is_empty() {
                badges = badges.child(Badge::new(st.security_label, ct).tone(if st.encrypted {
                    Tone::Success
                } else {
                    Tone::Warning
                }));
            }
            if st.continuous_updates_active {
                badges = badges.child(Badge::new("Continuous", ct).tone(Tone::Accent));
            }
            if st.extended_desktop_size_supported {
                badges = badges.child(Badge::new("Resize", ct).tone(Tone::Accent));
            }
            if st.qemu_extended_keys_supported {
                badges = badges.child(Badge::new("Ext Keys", ct).tone(Tone::Neutral));
            }
        }

        let section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(SectionHeader::new(view.msg(VncKey::LiveSecProtocol), ct))
            .child(badges)
            .child(labeled_field(
                view.msg(VncKey::LiveEncoding),
                {
                    let mut enc_chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
                    for (idx, e) in VncEncodingPreset::ALL.iter().enumerate() {
                        let base = base1.clone();
                        let s = Rc::clone(&s1);
                        let enc = *e;
                        enc_chips = enc_chips.child(
                            Chip::new(("vnc-live-enc", idx), e.label(), ct)
                                .active(cur_enc == enc)
                                .bordered(true)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    let mut next = base.clone();
                                    next.protocol_extra.insert(
                                        EXTRA_ENCODING_PRESET.to_string(),
                                        serde_json::Value::String(enc.as_str().to_string()),
                                    );
                                    s(
                                        HostAction::UpdateDesktopLiveSettings {
                                            session_id,
                                            settings: next,
                                        },
                                        w,
                                        cx,
                                    );
                                }),
                        );
                    }
                    enc_chips
                },
                ct,
            ))
            .child(labeled_field(
                view.msg(VncKey::LiveColorDepth),
                SegmentedControl::new(
                    "vnc-live-depth",
                    VncPixelFormatPreset::ALL
                        .iter()
                        .map(|p| SegmentedItem::new(p.label()))
                        .collect(),
                    cur_pf.index(),
                    ct,
                )
                .size(ControlSize::Xs)
                .compact()
                .motion(motion)
                .on_change(move |idx, w, cx| {
                    let mut next = base2.clone();
                    next.protocol_extra.insert(
                        EXTRA_PIXEL_FORMAT.to_string(),
                        serde_json::Value::String(
                            VncPixelFormatPreset::from_index(idx).as_str().to_string(),
                        ),
                    );
                    s2(
                        HostAction::UpdateDesktopLiveSettings {
                            session_id,
                            settings: next,
                        },
                        w,
                        cx,
                    );
                }),
                ct,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.5))
                            .text_color(ct.text)
                            .child(view.msg(VncKey::LiveTightJpeg)),
                    )
                    .child(
                        Switch::new("vnc-live-jpeg", cur_jpeg, ct)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_toggle(move |w, cx| {
                                let mut next = base3.clone();
                                next.protocol_extra.insert(
                                    EXTRA_JPEG_ENABLED.to_string(),
                                    serde_json::Value::Bool(!cur_jpeg),
                                );
                                s3(
                                    HostAction::UpdateDesktopLiveSettings {
                                        session_id,
                                        settings: next,
                                    },
                                    w,
                                    cx,
                                );
                            }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.5))
                            .text_color(ct.text)
                            .child(view.msg(VncKey::LiveContinuous)),
                    )
                    .child(
                        Switch::new("vnc-live-cont", cur_cont, ct)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_toggle(move |w, cx| {
                                let mut next = base4.clone();
                                next.protocol_extra.insert(
                                    EXTRA_CONTINUOUS_UPDATES.to_string(),
                                    serde_json::Value::Bool(!cur_cont),
                                );
                                s4(
                                    HostAction::UpdateDesktopLiveSettings {
                                        session_id,
                                        settings: next,
                                    },
                                    w,
                                    cx,
                                );
                            }),
                    ),
            )
            .child(labeled_field(
                view.msg(VncKey::LiveKeyboardMode),
                SegmentedControl::new(
                    "vnc-live-kb",
                    vec![
                        SegmentedItem::new(view.msg(VncKey::LiveKbAuto)),
                        SegmentedItem::new(view.msg(VncKey::LiveKbKeysym)),
                    ],
                    cur_kb.index(),
                    ct,
                )
                .size(ControlSize::Xs)
                .compact()
                .motion(motion)
                .on_change(move |idx, w, cx| {
                    let mut next = base5.clone();
                    next.protocol_extra.insert(
                        EXTRA_KEYBOARD_MODE.to_string(),
                        serde_json::Value::String(
                            VncKeyboardMode::from_index(idx).as_str().to_string(),
                        ),
                    );
                    s5(
                        HostAction::UpdateDesktopLiveSettings {
                            session_id,
                            settings: next,
                        },
                        w,
                        cx,
                    );
                }),
                ct,
            ));

        Some(section.into_any_element())
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        crate::via_ssh::sync_vnc_ssh_service(&self.shared, view.services);
        if align != StatusAlign::Right {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != VNC_TRANSPORT_ID
            && session.target.transport_id != VNCS_TRANSPORT_ID
        {
            return Vec::new();
        }
        let Some(info) = self.shared.read().live_sessions.get(&session.id).cloned() else {
            return Vec::new();
        };
        let ct = &view.theme.components;
        let mut pills = Vec::with_capacity(4);
        if let Some(tunnel_badge) = info.via_ssh_badge {
            pills.push(
                Badge::new(tunnel_badge, ct)
                    .tone(Tone::Accent)
                    .into_any_element(),
            );
        }
        pills.push(
            Badge::new(info.rfb_version, ct)
                .tone(Tone::Neutral)
                .into_any_element(),
        );
        pills.push(
            Badge::new(info.security_label, ct)
                .tone(if info.encrypted {
                    Tone::Success
                } else {
                    Tone::Warning
                })
                .into_any_element(),
        );
        if info.continuous_updates_active {
            pills.push(Badge::new("CU", ct).tone(Tone::Accent).into_any_element());
        }
        pills
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_VNC.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: VncKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::ScreenShare.asset_path().to_string()),
            priority: 44,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        if tab_id == TAB_VNC {
            Some(VncKey::SettingsTabDesc.key().to_string())
        } else {
            None
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_VNC {
            return Vec::new();
        }
        let cfg = self.shared.read().config.clone();
        let fps_label = format_vnc_fps_label(cfg.default_target_fps, view);
        let security_badge = format!(
            "{} · {}",
            cfg.default_security_mode.label(),
            cfg.default_tls_cert_policy.label()
        );
        let security_tone = match cfg.default_tls_cert_policy {
            VncTlsCertPolicy::AcceptInvalid => SettingsBadgeTone::Warning,
            VncTlsCertPolicy::Strict => SettingsBadgeTone::Success,
            VncTlsCertPolicy::Tofu => SettingsBadgeTone::Neutral,
        };
        let display_badge = format!("{} · {fps_label}", cfg.default_encoding_preset.label());

        vec![
            SettingsSubSectionDescriptor::new(
                SUB_VNC_HOSTS,
                VncKey::DialogSecSaved.key(),
                VncKey::SubHostsDesc.key(),
            )
            .with_icon_path(IconName::ScreenShare.asset_path())
            .with_badge(
                view.fmt(VncKey::settings_saved_count(cfg.hosts.len()))
                    .to_string(),
                if cfg.hosts.is_empty() {
                    SettingsBadgeTone::Neutral
                } else {
                    SettingsBadgeTone::Accent
                },
            )
            .with_keywords([
                VncKey::SettingsOpenConnect.key(),
                "hosts",
                "saved",
                "vnc",
            ]),
            SettingsSubSectionDescriptor::new(
                SUB_VNC_SECURITY,
                VncKey::SettingsSecSecurity.key(),
                VncKey::SubSecurityDesc.key(),
            )
            .with_icon_path(IconName::ShieldCheck.asset_path())
            .with_badge(security_badge, security_tone)
            .with_keywords([
                VncKey::DialogFieldSecurity.key(),
                VncKey::DialogFieldTlsPolicy.key(),
                VncKey::SettingsAutoReconnect.key(),
                VncKey::SettingsSecCerts.key(),
                VncKey::SettingsClearCerts.key(),
                "security",
                "tls",
                "certificate",
                "tofu",
            ]),
            SettingsSubSectionDescriptor::new(
                SUB_VNC_DISPLAY,
                VncKey::SettingsSecDisplay.key(),
                VncKey::SubDisplayDesc.key(),
            )
            .with_icon_path(IconName::Sliders.asset_path())
            .with_badge(display_badge, SettingsBadgeTone::Neutral)
            .with_keywords([
                VncKey::SettingsSecCodec.key(),
                VncKey::DialogFieldEncoding.key(),
                VncKey::DialogFieldDepth.key(),
                VncKey::SettingsCompression.key(),
                VncKey::SettingsJpegQuality.key(),
                VncKey::SettingsTargetFps.key(),
                VncKey::SettingsScaling.key(),
                VncKey::SettingsClipboard.key(),
                VncKey::SettingsTelemetryHud.key(),
                "codec",
                "tight",
                "zrle",
                "jpeg",
                "fps",
            ]),
        ]
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_VNC {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        Some(render_vnc_overview_header(&cfg, view, sink))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_VNC {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        match sub_section_id {
            SUB_VNC_HOSTS => Some(render_vnc_hosts_sub_section(&cfg, view, sink)),
            SUB_VNC_SECURITY => Some(render_vnc_security_sub_section(&cfg, view, sink)),
            SUB_VNC_DISPLAY => Some(render_vnc_display_sub_section(&cfg, view, sink)),
            _ => self.render_settings_tab(tab_id, view, sink),
        }
    }

    fn clear_settings_input_focus(&mut self) {}

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_VNC, VncKey::DialogSecSaved.key())
                .with_anchor(SUB_VNC_HOSTS)
                .with_keywords([VncKey::SettingsOpenConnect.key(), "vnc", "hosts", "saved"]),
            SettingsSearchItem::new(TAB_VNC, VncKey::SettingsSecSecurity.key())
                .with_anchor(SUB_VNC_SECURITY)
                .with_keywords([
                    VncKey::DialogFieldSecurity.key(),
                    VncKey::DialogFieldTlsPolicy.key(),
                    VncKey::SettingsAutoReconnect.key(),
                    VncKey::SettingsSecCerts.key(),
                    VncKey::SettingsClearCerts.key(),
                    "vnc",
                    "rfb",
                    "tls",
                    "certificate",
                ]),
            SettingsSearchItem::new(TAB_VNC, VncKey::SettingsSecCodec.key())
                .with_anchor(SUB_VNC_DISPLAY)
                .with_keywords([
                    VncKey::DialogFieldEncoding.key(),
                    VncKey::DialogFieldDepth.key(),
                    VncKey::SettingsCompression.key(),
                    VncKey::LiveTightJpeg.key(),
                    VncKey::SettingsJpegQuality.key(),
                    VncKey::SettingsTargetFps.key(),
                    "tight",
                    "zrle",
                    "raw",
                    "jpeg",
                ]),
            SettingsSearchItem::new(TAB_VNC, VncKey::SettingsSecDisplay.key())
                .with_anchor(SUB_VNC_DISPLAY)
                .with_keywords([
                    VncKey::SettingsScaling.key(),
                    VncKey::DialogFieldDynamicResize.key(),
                    VncKey::SettingsClipboard.key(),
                    VncKey::SettingsTelemetryHud.key(),
                ]),
        ];
        if let Some(st) = self.shared.try_read() {
            for host in &st.config.hosts {
                items.push(
                    SettingsSearchItem::new(TAB_VNC, host.display_name())
                        .with_anchor(SUB_VNC_HOSTS)
                        .with_section(VncKey::DialogSecSaved.key())
                        .with_keyword(host.display_subtitle()),
                );
            }
        }
        items
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_VNC {
            return None;
        }
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let cfg = self.shared.read().config.clone();
        let open_sink = Rc::clone(sink);
        let clear_certs_sink = Rc::clone(sink);

        let mut page = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                SectionHeader::new(view.msg(VncKey::DialogSecSaved), ct)
                    .trailing(cfg.hosts.len().to_string()),
            )
            .child(render_vnc_hosts_list(&cfg, view, sink))
            .child(SectionHeader::new(
                view.msg(VncKey::SettingsSecSecurity),
                ct,
            ))
            .child(render_vnc_security_group(&cfg, view, sink))
            .child(SectionHeader::new(view.msg(VncKey::SettingsSecCodec), ct))
            .child(render_vnc_codec_group(&cfg, view, sink))
            .child(SectionHeader::new(view.msg(VncKey::SettingsSecDisplay), ct))
            .child(render_vnc_display_group(&cfg, view, sink))
            .child(SectionHeader::new(view.msg(VncKey::SettingsSecCerts), ct))
            .child(render_vnc_certs_list(&cfg, view, sink))
            .child(SectionHeader::new(view.msg(VncKey::SettingsSecActions), ct))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        Button::new(
                            "vnc-settings-open-connect",
                            view.msg(VncKey::SettingsOpenConnect),
                            ct,
                        )
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon(IconName::ScreenShare)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            open_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::OpenConnectDialog),
                                w,
                                cx,
                            );
                        }),
                    )
                    .child(
                        Button::new(
                            "vnc-settings-clear-certs",
                            view.msg(VncKey::SettingsClearCerts),
                            ct,
                        )
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Trash)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            clear_certs_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ClearKnownCerts),
                                w,
                                cx,
                            );
                        }),
                    ),
            );

        if cfg.default_tls_cert_policy == VncTlsCertPolicy::AcceptInvalid {
            page = page.child(
                Banner::new(
                    "vnc-settings-insecure-tls",
                    view.msg(VncKey::SettingsInsecureWarning),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion),
            );
        }

        Some(page.into_any_element())
    }
}

fn format_vnc_fps_label(fps: u16, view: &WorkspaceRenderView<'_>) -> String {
    if fps == 0 {
        view.msg(VncKey::SettingsFpsUnlimited).to_string()
    } else {
        format!("{fps} FPS")
    }
}

fn render_vnc_overview_header(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let open_sink = Rc::clone(sink);

    let sec_tone = match cfg.default_tls_cert_policy {
        VncTlsCertPolicy::AcceptInvalid => Tone::Warning,
        VncTlsCertPolicy::Strict => Tone::Success,
        VncTlsCertPolicy::Tofu => Tone::Neutral,
    };
    let fps_label = format_vnc_fps_label(cfg.default_target_fps, view);

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(160.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(2.0))
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(view.msg(VncKey::SidebarSectionTitle)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.5))
                                .text_color(theme.text_muted)
                                .child(view.fmt(VncKey::settings_saved_count(cfg.hosts.len()))),
                        ),
                )
                .child(
                    Button::new(
                        "vnc-overview-open-connect",
                        view.msg(VncKey::SettingsOpenConnect),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::ScreenShare)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        open_sink(
                            HostAction::plugin_message(PLUGIN_ID, VncUiMsg::OpenConnectDialog),
                            w,
                            cx,
                        );
                    }),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(
                        format!(
                            "{} · {}",
                            cfg.default_security_mode.label(),
                            cfg.default_tls_cert_policy.label()
                        ),
                        ct,
                    )
                    .tone(sec_tone)
                    .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        format!("{} · {fps_label}", cfg.default_encoding_preset.label()),
                        ct,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        view.fmt(VncKey::settings_certs_count(cfg.known_certs.len())),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                ),
        );

    if cfg.default_tls_cert_policy == VncTlsCertPolicy::AcceptInvalid {
        body = body.child(
            Banner::new(
                "vnc-overview-insecure-tls",
                view.msg(VncKey::SettingsInsecureWarning),
                ct,
            )
            .tone(Tone::Warning)
            .motion(motion),
        );
    }

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(body)
        .into_any_element()
}

fn render_vnc_hosts_sub_section(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let open_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            SectionHeader::new(view.msg(VncKey::DialogSecSaved), ct).trailing_element(
                Button::new(
                    "vnc-sub-hosts-open-connect",
                    view.msg(VncKey::SettingsOpenConnect),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::ScreenShare)
                .motion(motion)
                .on_click(move |w, cx| {
                    open_sink(
                        HostAction::plugin_message(PLUGIN_ID, VncUiMsg::OpenConnectDialog),
                        w,
                        cx,
                    );
                }),
            ),
        )
        .child(render_vnc_hosts_list(cfg, view, sink))
        .into_any_element()
}

fn render_vnc_security_sub_section(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let mut certs_header = SectionHeader::new(view.msg(VncKey::SettingsSecCerts), ct);
    if !cfg.known_certs.is_empty() {
        let clear_sink = Rc::clone(sink);
        certs_header = certs_header.trailing_element(
            Button::new(
                "vnc-sub-clear-certs",
                view.msg(VncKey::SettingsClearCerts),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Trash)
            .motion(motion)
            .on_click(move |w, cx| {
                clear_sink(
                    HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ClearKnownCerts),
                    w,
                    cx,
                );
            }),
        );
    }

    let mut page = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(
            view.msg(VncKey::SettingsSecSecurity),
            ct,
        ))
        .child(render_vnc_security_group(cfg, view, sink));

    if cfg.default_tls_cert_policy == VncTlsCertPolicy::AcceptInvalid {
        page = page.child(
            Banner::new(
                "vnc-sub-insecure-tls",
                view.msg(VncKey::SettingsInsecureWarning),
                ct,
            )
            .tone(Tone::Warning)
            .motion(motion),
        );
    }

    page.child(certs_header)
        .child(render_vnc_certs_list(cfg, view, sink))
        .into_any_element()
}

fn render_vnc_display_sub_section(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(view.msg(VncKey::SettingsSecCodec), ct))
        .child(render_vnc_codec_group(cfg, view, sink))
        .child(SectionHeader::new(view.msg(VncKey::SettingsSecDisplay), ct))
        .child(render_vnc_display_group(cfg, view, sink))
        .into_any_element()
}

fn render_vnc_hosts_list(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let mut hosts_col = div().w_full().flex().flex_col().gap(px(4.0));
    if cfg.hosts.is_empty() {
        hosts_col = hosts_col.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(VncKey::DialogNoSaved)),
        );
    } else {
        for (idx, host) in cfg.hosts.iter().enumerate() {
            let h_row = host.id.clone();
            let h_edit = host.id.clone();
            let h_del = host.id.clone();
            let r_sink = Rc::clone(sink);
            let e_sink = Rc::clone(sink);
            let d_sink = Rc::clone(sink);
            let badge = if matches!(
                host.security_mode,
                VncSecurityMode::TlsWrapper | VncSecurityMode::RequireTls
            ) {
                view.msg(VncKey::QcBadgeVncs)
            } else {
                view.msg(VncKey::QcBadgeVnc)
            };
            hosts_col = hosts_col.child(
                ListRow::new(("vnc-settings-host-row", idx), host.display_name(), ct)
                    .subtitle(host.display_subtitle())
                    .icon(IconName::ScreenShare)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        r_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::OpenEditDialog(h_row.clone()),
                            ),
                            w,
                            cx,
                        );
                    })
                    .trailing(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(Badge::new(badge, ct).tone(Tone::Accent))
                            .child(
                                IconButton::new(
                                    ("vnc-settings-host-edit", idx),
                                    IconName::Edit,
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(13.0)
                                .tooltip(view.msg(CoreKey::CommonEdit))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    cx.stop_propagation();
                                    e_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            VncUiMsg::OpenEditDialog(h_edit.clone()),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(
                                    ("vnc-settings-host-del", idx),
                                    IconName::Trash,
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .danger_hover(true)
                                .box_size(22.0)
                                .icon_size(13.0)
                                .tooltip(view.msg(CoreKey::CommonDelete))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    cx.stop_propagation();
                                    d_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            VncUiMsg::DeleteHost(h_del.clone()),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            );
        }
    }
    hosts_col.into_any_element()
}

fn render_vnc_certs_list(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let mut certs_col = div().w_full().flex().flex_col().gap(px(4.0));
    if cfg.known_certs.is_empty() {
        certs_col = certs_col.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(VncKey::SettingsNoCerts)),
        );
    } else {
        for (idx, (endpoint, fp)) in cfg.known_certs.iter().enumerate() {
            let ep_del = endpoint.clone();
            let d_sink = Rc::clone(sink);
            certs_col = certs_col.child(
                ListRow::new(("vnc-cert-row", idx), endpoint.clone(), ct)
                    .subtitle(fp.clone())
                    .icon(IconName::Lock)
                    .motion(motion)
                    .trailing(
                        IconButton::new(("vnc-cert-del", idx), IconName::Trash, ct)
                            .variant(ButtonVariant::Ghost)
                            .box_size(22.0)
                            .icon_size(13.0)
                            .tooltip(view.msg(CoreKey::CommonDelete))
                            .motion(motion)
                            .on_click(move |w, cx| {
                                d_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        VncUiMsg::RemoveKnownCert(ep_del.clone()),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            );
        }
    }
    certs_col.into_any_element()
}

fn render_vnc_security_group(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let sec_sink = Rc::clone(sink);
    let tls_sink = Rc::clone(sink);
    let reconn_sink = Rc::clone(sink);

    SettingsGroup::new(ct)
        .child(
            SettingRow::new("vnc-set-sec-row", view.msg(VncKey::DialogFieldSecurity), ct)
                .stacked(true)
                .control({
                    let mut sec_chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
                    for (idx, m) in VncSecurityMode::ALL.iter().enumerate() {
                        let sec_sink = Rc::clone(&sec_sink);
                        let mode = *m;
                        sec_chips = sec_chips.child(
                            Chip::new(("vnc-set-sec", idx), m.label(), ct)
                                .active(cfg.default_security_mode == mode)
                                .bordered(true)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    sec_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            VncUiMsg::SetDefaultSecurity(mode),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        );
                    }
                    sec_chips
                })
                .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-tls-row",
                view.msg(VncKey::DialogFieldTlsPolicy),
                ct,
            )
            .stacked(true)
            .control(
                SegmentedControl::new(
                    "vnc-set-tls",
                    VncTlsCertPolicy::ALL
                        .iter()
                        .map(|p| SegmentedItem::new(p.label()))
                        .collect(),
                    cfg.default_tls_cert_policy.index(),
                    ct,
                )
                .size(ControlSize::Xs)
                .compact()
                .motion(motion)
                .on_change(move |idx, w, cx| {
                    tls_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::SetDefaultTlsPolicy(VncTlsCertPolicy::from_index(idx)),
                        ),
                        w,
                        cx,
                    );
                }),
            )
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-reconn-row",
                view.msg(VncKey::SettingsAutoReconnect),
                ct,
            )
            .control(
                Switch::new("vnc-set-reconn", cfg.default_auto_reconnect, ct)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        reconn_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::ToggleDefaultAutoReconnect,
                            ),
                            w,
                            cx,
                        );
                    }),
            )
            .motion(motion),
        )
}

fn render_vnc_codec_group(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let enc_sink = Rc::clone(sink);
    let depth_sink = Rc::clone(sink);
    let jpeg_sink = Rc::clone(sink);
    let cont_sink = Rc::clone(sink);

    let mut comp_chips = div().flex().flex_wrap().gap(px(4.0));
    for lvl in [0u8, 3, 6, 9] {
        let s = Rc::clone(sink);
        comp_chips = comp_chips.child(
            Chip::new(("vnc-set-comp", usize::from(lvl)), format!("{lvl}"), ct)
                .active(cfg.default_compression_level == lvl)
                .size(ControlSize::Xs)
                .bordered(true)
                .motion(motion)
                .on_click(move |w, cx| {
                    s(
                        HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDefaultCompression(lvl)),
                        w,
                        cx,
                    );
                }),
        );
    }

    let mut qual_chips = div().flex().flex_wrap().gap(px(4.0));
    for q in [2u8, 5, 7, 9] {
        let s = Rc::clone(sink);
        qual_chips = qual_chips.child(
            Chip::new(("vnc-set-qual", usize::from(q)), format!("{q}"), ct)
                .active(cfg.default_jpeg_quality == q)
                .size(ControlSize::Xs)
                .bordered(true)
                .motion(motion)
                .on_click(move |w, cx| {
                    s(
                        HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDefaultJpegQuality(q)),
                        w,
                        cx,
                    );
                }),
        );
    }

    let mut fps_chips = div().flex().flex_wrap().gap(px(4.0));
    for (fps, label) in FPS_OPTIONS {
        let s = Rc::clone(sink);
        let txt: SharedString = match label {
            Some(l) => SharedString::from(format!("{l} FPS")),
            None => view.msg(VncKey::SettingsFpsUnlimited),
        };
        fps_chips = fps_chips.child(
            Chip::new(("vnc-set-fps", usize::from(fps)), txt, ct)
                .active(cfg.default_target_fps == fps)
                .size(ControlSize::Xs)
                .bordered(true)
                .motion(motion)
                .on_click(move |w, cx| {
                    s(
                        HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDefaultTargetFps(fps)),
                        w,
                        cx,
                    );
                }),
        );
    }

    SettingsGroup::new(ct)
        .child(
            SettingRow::new("vnc-set-enc-row", view.msg(VncKey::DialogFieldEncoding), ct)
                .stacked(true)
                .control({
                    let mut enc_chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
                    for (idx, e) in VncEncodingPreset::ALL.iter().enumerate() {
                        let enc_sink = Rc::clone(&enc_sink);
                        let enc = *e;
                        enc_chips = enc_chips.child(
                            Chip::new(("vnc-set-enc", idx), e.label(), ct)
                                .active(cfg.default_encoding_preset == enc)
                                .bordered(true)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    enc_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            VncUiMsg::SetDefaultEncoding(enc),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        );
                    }
                    enc_chips
                })
                .motion(motion),
        )
        .child(
            SettingRow::new("vnc-set-depth-row", view.msg(VncKey::DialogFieldDepth), ct)
                .control(
                    SegmentedControl::new(
                        "vnc-set-depth",
                        VncPixelFormatPreset::ALL
                            .iter()
                            .map(|p| SegmentedItem::new(p.label()))
                            .collect(),
                        cfg.default_pixel_format.index(),
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .compact()
                    .motion(motion)
                    .on_change(move |idx, w, cx| {
                        depth_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::SetDefaultPixelFormat(VncPixelFormatPreset::from_index(
                                    idx,
                                )),
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-comp-row",
                view.msg(VncKey::SettingsCompression),
                ct,
            )
            .control(comp_chips)
            .motion(motion),
        )
        .child(
            SettingRow::new("vnc-set-jpeg-row", view.msg(VncKey::LiveTightJpeg), ct)
                .control(
                    Switch::new("vnc-set-jpeg", cfg.default_jpeg_enabled, ct)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            jpeg_sink(
                                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::ToggleDefaultJpeg),
                                w,
                                cx,
                            );
                        }),
                )
                .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-qual-row",
                view.msg(VncKey::SettingsJpegQuality),
                ct,
            )
            .control(qual_chips)
            .motion(motion),
        )
        .child(
            SettingRow::new("vnc-set-fps-row", view.msg(VncKey::SettingsTargetFps), ct)
                .stacked(true)
                .control(fps_chips)
                .motion(motion),
        )
        .child(
            SettingRow::new("vnc-set-cont-row", view.msg(VncKey::LiveContinuous), ct)
                .control(
                    Switch::new("vnc-set-cont", cfg.default_continuous_updates, ct)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            cont_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    VncUiMsg::ToggleDefaultContinuous,
                                ),
                                w,
                                cx,
                            );
                        }),
                )
                .motion(motion),
        )
}

fn render_vnc_display_group(
    cfg: &VncPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let scale_sink = Rc::clone(sink);
    let resize_sink = Rc::clone(sink);
    let clip_sink = Rc::clone(sink);
    let hud_sink = Rc::clone(sink);

    let scaling_idx = match cfg.default_scaling_mode {
        DesktopScalingMode::Fit => 0,
        DesktopScalingMode::ActualSize => 1,
        DesktopScalingMode::Stretch => 2,
    };
    let clip_idx = match cfg.default_clipboard_mode {
        DesktopClipboardMode::Bidirectional => 0,
        DesktopClipboardMode::RemoteToLocal => 1,
        DesktopClipboardMode::LocalToRemote => 2,
        DesktopClipboardMode::Disabled => 3,
    };

    SettingsGroup::new(ct)
        .child(
            SettingRow::new("vnc-set-scale-row", view.msg(VncKey::SettingsScaling), ct)
                .control(
                    SegmentedControl::new(
                        "vnc-set-scale",
                        vec![
                            SegmentedItem::new(view.msg(VncKey::ScaleFit)),
                            SegmentedItem::new("1:1"),
                            SegmentedItem::new(view.msg(VncKey::ScaleFill)),
                        ],
                        scaling_idx,
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .compact()
                    .motion(motion)
                    .on_change(move |idx, w, cx| {
                        let mode = match idx {
                            1 => DesktopScalingMode::ActualSize,
                            2 => DesktopScalingMode::Stretch,
                            _ => DesktopScalingMode::Fit,
                        };
                        scale_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::SetDefaultScaling(mode),
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-resize-row",
                view.msg(VncKey::DialogFieldDynamicResize),
                ct,
            )
            .control(
                Switch::new("vnc-set-resize", cfg.default_dynamic_resize, ct)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        resize_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::ToggleDefaultDynamicResize,
                            ),
                            w,
                            cx,
                        );
                    }),
            )
            .motion(motion),
        )
        .child(
            SettingRow::new("vnc-set-clip-row", view.msg(VncKey::SettingsClipboard), ct)
                .stacked(true)
                .control(
                    SegmentedControl::new(
                        "vnc-set-clip",
                        vec![
                            SegmentedItem::new(view.msg(VncKey::ClipBoth)),
                            SegmentedItem::new(view.msg(VncKey::ClipRecv)),
                            SegmentedItem::new(view.msg(VncKey::ClipSend)),
                            SegmentedItem::new(view.msg(VncKey::ClipOff)),
                        ],
                        clip_idx,
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .compact()
                    .motion(motion)
                    .on_change(move |idx, w, cx| {
                        let mode = match idx {
                            1 => DesktopClipboardMode::RemoteToLocal,
                            2 => DesktopClipboardMode::LocalToRemote,
                            3 => DesktopClipboardMode::Disabled,
                            _ => DesktopClipboardMode::Bidirectional,
                        };
                        clip_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::SetDefaultClipboard(mode),
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .motion(motion),
        )
        .child(
            SettingRow::new(
                "vnc-set-hud-row",
                view.msg(VncKey::SettingsTelemetryHud),
                ct,
            )
            .control(
                Switch::new("vnc-set-hud", cfg.default_show_telemetry_hud, ct)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        hud_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::ToggleDefaultTelemetryHud,
                            ),
                            w,
                            cx,
                        );
                    }),
            )
            .motion(motion),
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "labeled text input helper threads id, label, edit state, placeholder, focus state, style flags, view, and action sink"
)]
fn render_labeled_input(
    id: &'static str,
    label: impl Into<SharedString>,
    state: &TextEditState,
    placeholder: impl Into<SharedString>,
    focus: VncInputFocus,
    active_focus: Option<VncInputFocus>,
    monospace: bool,
    invalid: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> FormField {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    labeled_input(
        label,
        TextInput::from_state(id, state, ct)
            .size(ControlSize::Sm)
            .monospace(monospace)
            .focused(active_focus == Some(focus))
            .invalid(invalid)
            .placeholder(placeholder)
            .motion(motion)
            .on_focus(move |w, cx| {
                focus_sink(ACTIONS.message(VncUiMsg::FocusInput(Some(focus))), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                sel_sink(
                    ACTIONS.message(VncUiMsg::SetSelection {
                        focus,
                        anchor,
                        cursor,
                    }),
                    w,
                    cx,
                );
            }),
        ct,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vnc_ui_draft_validation_password_wiping_and_settings_persist_cleanly() {
        let (_domain, mut ui) = crate::create_plugin_pair();

        // Empty host rejected cleanly
        let actions = ui.handle_ui_msg(VncUiMsg::ConnectDraft);
        assert_eq!(
            ui.draft.validation_error,
            Some("vnc.dialog.err_host_required")
        );
        assert!(!actions.iter().any(|a| matches!(a, HostAction::OpenTab(_))));

        // Fill host + display :2 + transient password -> SaveDraft wipes password and NEVER stores it in TOML!
        ui.draft.host.set_text("10.0.0.5");
        ui.draft.port.set_text(":2");
        ui.draft.password.set_text("top-secret-password");
        let save_actions = ui.handle_ui_msg(VncUiMsg::SaveDraft);
        assert_eq!(ui.draft.password.text(), "");
        assert_eq!(ui.shared.read().config.hosts.len(), 1);
        assert_eq!(ui.shared.read().config.hosts[0].port, 5902);
        let toml_dump = toml::to_string(&ui.shared.read().config).unwrap();
        assert!(!toml_dump.contains("top-secret-password"));
        assert!(
            save_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        // ConnectDraft stashes transient zeroized password in broker, wipes draft field, and opens tab without password in SessionTarget!
        ui.draft.password.set_text("one-time-pw");
        let conn_actions = ui.handle_ui_msg(VncUiMsg::ConnectDraft);
        assert_eq!(ui.draft.password.text(), "");
        let tab_target = conn_actions
            .iter()
            .find_map(|a| match a {
                HostAction::OpenTab(t) => Some(t),
                _ => None,
            })
            .expect("expected OpenTab");
        assert_eq!(tab_target.transport_id, VNC_TRANSPORT_ID);
        let target_json = serde_json::to_string(tab_target).unwrap();
        assert!(!target_json.contains("one-time-pw"));
        let consumed = ui
            .shared
            .read()
            .broker
            .take_transient_password("10.0.0.5:5902")
            .expect("transient password stashed");
        assert_eq!(consumed.expose(), "one-time-pw");
        // Second take returns None (one-shot consumption!).
        assert!(
            ui.shared
                .read()
                .broker
                .take_transient_password("10.0.0.5:5902")
                .is_none()
        );

        // Settings tab metadata & desktop controls capability
        assert!(ui.provides_desktop_controls());
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_VNC);

        // Per-profile "Allow insecure auth" toggle defaults off, toggles cleanly, and persists on SaveDraft/EditHost.
        let _ = ui.handle_ui_msg(VncUiMsg::OpenConnectDialog);
        assert!(!ui.draft.allow_insecure_auth);
        ui.draft.host.set_text("10.0.0.8");
        let _ = ui.handle_ui_msg(VncUiMsg::ToggleDraftAllowInsecureAuth);
        assert!(ui.draft.allow_insecure_auth);
        let _ = ui.handle_ui_msg(VncUiMsg::SaveDraft);
        let saved = ui
            .shared
            .read()
            .config
            .hosts
            .iter()
            .find(|h| h.host == "10.0.0.8")
            .cloned()
            .expect("saved host");
        assert!(saved.allow_insecure_auth);
        let _ = ui.handle_ui_msg(VncUiMsg::OpenConnectDialog);
        assert!(!ui.draft.allow_insecure_auth);
        let _ = ui.handle_ui_msg(VncUiMsg::EditHost(saved));
        assert!(ui.draft.allow_insecure_auth);
    }

    #[test]
    fn vnc_edit_delete_commands_preserve_metadata_and_reset_draft() {
        use crate::quick_connect::VncQuickConnectProvider;
        use pawsh_plugin_api::QuickConnectProvider;

        let (_domain, mut ui) = crate::create_plugin_pair();
        let mut host = VncProfile::new("vnc-lab.lan", 5903);
        host.name = "Lab Desktop".to_string();
        host.username = Some("lab".to_string());
        host.favorite = true;
        host.color_tag = Some("#3B82F6".to_string());
        host.compression_level = 9;
        host.target_fps = 30;
        let hid = host.id.clone();
        {
            let mut st = ui.shared.write();
            st.active = true;
            st.upsert_host(host);
        }

        let qc = VncQuickConnectProvider::new(Arc::clone(&ui.shared));
        let direct = qc
            .parse_direct_target("vnc://10.0.0.2:5900")
            .expect("direct target");
        assert!(direct.edit_command.is_none());
        assert!(direct.delete_command.is_none());
        let entries = qc.search_entries("");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].edit_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_EDIT_HOST_PREFIX}{hid}").as_str())
        );
        assert_eq!(
            entries[0].delete_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_DELETE_HOST_PREFIX}{hid}").as_str())
        );

        let open_actions = ui.handle_ui_msg(VncUiMsg::OpenEditDialog(hid.clone()));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_VNC_CONNECT
        )));
        assert_eq!(ui.draft.editing_id.as_deref(), Some(hid.as_str()));
        assert_eq!(ui.draft.name.text(), "Lab Desktop");
        assert_eq!(ui.draft.host.text(), "vnc-lab.lan");
        assert_eq!(ui.draft.port.text(), "5903");
        assert_eq!(ui.draft.username.text(), "lab");

        ui.draft.name.set_text("Lab Desktop v2".to_string());
        let _ = ui.handle_ui_msg(VncUiMsg::SaveDraft);
        let _ = ui.handle_ui_msg(VncUiMsg::SaveDraft);
        assert_eq!(ui.shared.read().config.hosts.len(), 1);
        let updated = ui.shared.read().config.hosts[0].clone();
        assert_eq!(updated.id, hid);
        assert_eq!(updated.name, "Lab Desktop v2");
        assert!(updated.favorite);
        assert_eq!(updated.color_tag.as_deref(), Some("#3B82F6"));
        assert_eq!(updated.compression_level, 9);
        assert_eq!(updated.target_fps, 30);

        let del_actions = ui.handle_ui_msg(VncUiMsg::DeleteHost(hid));
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.shared.read().config.hosts.len(), 0);
        assert!(ui.draft.editing_id.is_none());
    }

    #[gpui_kit::test]
    fn vnc_form_key_dispatch_supports_shift_tab_modifier_guards_and_masked_copy(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext, Modifiers, Render, size};

        struct EmptyView;
        impl Render for EmptyView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                div()
            }
        }

        let make_key = |key: &str, shift: bool, control: bool, platform: bool| Keystroke {
            modifiers: Modifiers {
                shift,
                control,
                platform,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        };

        let (_domain, mut ui) = crate::create_plugin_pair();
        ui.handle_ui_msg(VncUiMsg::OpenConnectDialog);
        ui.draft.host.set_text("10.0.0.5");
        ui.draft.password.set_text("SecretVncPw!");
        ui.draft.password.select_all();

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
        let connect_overlay = OverlayId::new(OVERLAY_VNC_CONNECT);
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
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: Some(&connect_overlay),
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

        let win = cx.open_window(size(px(320.0), px(120.0)), |_, _| EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            // Shift+Tab from DraftHost wraps cleanly backward to DraftPassword.
            assert_eq!(ui.focused_input, Some(VncInputFocus::DraftHost));
            let _ = ui.handle_key_down(&make_key("tab", true, false, false), &view, window, cx);
            assert_eq!(ui.focused_input, Some(VncInputFocus::DraftPassword));

            // Ctrl+Enter must NOT submit/connect.
            let actions =
                ui.handle_key_down(&make_key("enter", false, true, false), &view, window, cx);
            assert!(
                actions
                    .as_deref()
                    .is_some_and(|a| !a.iter().any(|x| matches!(x, HostAction::OpenTab(_))))
            );

            // Ctrl+C / Cmd+C on masked DraftPassword must NOT write password to clipboard.
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("sentinel".to_string()));
            let copy_key = if cfg!(target_os = "macos") {
                make_key("c", false, false, true)
            } else {
                make_key("c", false, true, false)
            };
            let _ = ui.handle_key_down(&copy_key, &view, window, cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()),
                Some("sentinel".to_string())
            );
            assert_eq!(ui.handle_copy(&view), Some(String::new()));
        })
        .unwrap();
    }

    #[test]
    fn vnc_sub_menus_overview_and_search_anchors_work() {
        use gpui_kit::{px, size};
        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut ui = VncUiPlugin::new(Arc::clone(&shared));
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let reg = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        let i18n = reg.snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});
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
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_VNC),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(ui.settings_tab_description(TAB_VNC, &view).is_some());
        let subs = ui.settings_sub_sections(TAB_VNC, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["hosts", "security", "display"]);
        assert!(
            ui.render_settings_overview_header(TAB_VNC, &view, &sink)
                .is_some()
        );
        assert!(ui.render_settings_tab(TAB_VNC, &view, &sink).is_some());
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_VNC, id, &view, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&view) {
            assert!(item.anchor_id.as_deref().is_some_and(|a| ids.contains(&a)));
        }
        ui.clear_settings_input_focus();
        assert!(!ui.wants_input(&view));
    }
}
