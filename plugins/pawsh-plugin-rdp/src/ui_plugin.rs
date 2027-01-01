//! GPUI 0.3 [`UiPlugin`] companion for `"pawsh.rdp"`.
//!
//! Contributes:
//! - Z5 RDP Connect & Saved Profiles modal (`OVERLAY_RDP_CONNECT`)
//! - Z5 interactive Credentials & TLS TOFU verification modal (`OVERLAY_RDP_PROMPT`)
//! - Protocol-specific `[LIVE]` controls inside `DesktopPaneView`'s live settings drawer
//! - Global `Preferences -> RDP` settings tab (`TAB_RDP`)
//! - Active-session RDP status badge in the bottom status bar

use crate::config::{
    DEFAULT_RDP_PORT, EXTRA_AUDIO_MUTED, EXTRA_DPI_SCALE_PERCENT, EXTRA_KEYBOARD_MODE,
    EXTRA_PASSTHROUGH_SUPER, EXTRA_RECONNECT_POLICY, EXTRA_SERVER_CURSOR,
    EXTRA_SUPPRESS_WHEN_HIDDEN, MAX_RDP_HEIGHT, MAX_RDP_WIDTH, MIN_RDP_DIMENSION, RdpAudioMode,
    RdpBulkCompression, RdpColorDepth, RdpExperienceFlags, RdpGraphicsPipeline, RdpKeyboardMode,
    RdpNetworkPreset, RdpPluginConfig, RdpProfile, RdpReconnectPolicy, RdpResolutionMode,
    RdpResolutionPreset, RdpSecurityProtocol, RdpTlsCertPolicy, clamp_rdp_dimensions,
};
use crate::connect_modal::render_rdp_connect_modal_with_notice;
use crate::gateway::{
    DEFAULT_RDG_PORT, RdgCredentialVault, RdpGatewayConfig, gateway_launch_secret_key,
};
use crate::i18n::RdpKey;
use crate::live_controls::render_rdp_live_controls;
use crate::multi_monitor::RdpMonitorLayoutMode;
use crate::plugin::{ActiveRdpPrompt, RdpCredentialSubmission, RdpSharedState, rdp_capabilities};
use crate::prompt_modal::render_rdp_prompt_modal;
use crate::rdp::tls::TlsTrustDecision;
use crate::rdpdr::{DEFAULT_DRIVE_SHARE_NAME, RdpDriveRedirectConfig};
use crate::settings_tab::{
    SUB_RDP_DISPLAY, SUB_RDP_PROFILES, SUB_RDP_SECURITY, build_rdp_sub_sections,
    render_rdp_overview_header, render_rdp_settings_sub_section, render_rdp_settings_tab,
};
use crate::{
    CMD_DELETE_PROFILE_PREFIX, CMD_EDIT_PROFILE_PREFIX, CMD_OPEN_CONNECT, CMD_SETTINGS,
    OVERLAY_RDP_CONNECT, OVERLAY_RDP_PROMPT, PLUGIN_ID, SCHEME_RDP, TAB_RDP,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement, Styled,
    Window, div,
};
use parking_lot::RwLock;
use pawsh_core::{
    DesktopClipboardMode, DesktopLiveSettings, DesktopTelemetry, PluginId, SecretString, SessionId,
    SessionTarget,
};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, OverlayId, PluginActions, PluginCapabilities,
    SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::{StatusDot, TextEditOutcome, TextEditState, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormKeyAction, FormKeyDispatch, HostActionSink, IconName, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::sync::Arc;
use uuid::Uuid;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

const PROMPT_FIELDS: &[RdpInputFocus] = &[
    RdpInputFocus::PromptUsername,
    RdpInputFocus::PromptDomain,
    RdpInputFocus::PromptPassword,
];

/// Focusable text input fields inside the RDP modals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RdpInputFocus {
    DraftName,
    DraftHost,
    DraftPort,
    DraftUsername,
    DraftDomain,
    DraftPassword,
    DraftCustomWidth,
    DraftCustomHeight,
    DraftDrivePath,
    DraftDriveShareName,
    DraftGatewayHost,
    DraftGatewayPort,
    DraftGatewayUsername,
    DraftGatewayDomain,
    DraftGatewayPassword,
    PromptUsername,
    PromptDomain,
    PromptPassword,
}

impl RdpInputFocus {
    pub const fn element_id(self) -> &'static str {
        match self {
            Self::DraftName => "rdp-field-name",
            Self::DraftHost => "rdp-field-host",
            Self::DraftPort => "rdp-field-port",
            Self::DraftUsername => "rdp-field-username",
            Self::DraftDomain => "rdp-field-domain",
            Self::DraftPassword => "rdp-field-password",
            Self::DraftCustomWidth => "rdp-field-custom-w",
            Self::DraftCustomHeight => "rdp-field-custom-h",
            Self::DraftDrivePath => "rdp-field-drive-path",
            Self::DraftDriveShareName => "rdp-field-drive-share",
            Self::DraftGatewayHost => "rdp-field-gw-host",
            Self::DraftGatewayPort => "rdp-field-gw-port",
            Self::DraftGatewayUsername => "rdp-field-gw-user",
            Self::DraftGatewayDomain => "rdp-field-gw-domain",
            Self::DraftGatewayPassword => "rdp-field-gw-pass",
            Self::PromptUsername => "rdp-prompt-username",
            Self::PromptDomain => "rdp-prompt-domain",
            Self::PromptPassword => "rdp-prompt-password",
        }
    }

    pub const fn is_secret(self) -> bool {
        matches!(
            self,
            Self::DraftPassword | Self::DraftGatewayPassword | Self::PromptPassword
        )
    }

    pub const fn next_draft(self, include_custom_res: bool) -> Self {
        match self {
            Self::DraftHost => Self::DraftPort,
            Self::DraftPort => Self::DraftUsername,
            Self::DraftUsername => Self::DraftDomain,
            Self::DraftDomain => Self::DraftPassword,
            Self::DraftPassword => Self::DraftName,
            Self::DraftName => {
                if include_custom_res {
                    Self::DraftCustomWidth
                } else {
                    Self::DraftHost
                }
            }
            Self::DraftCustomWidth => Self::DraftCustomHeight,
            Self::DraftCustomHeight
            | Self::DraftDrivePath
            | Self::DraftDriveShareName
            | Self::DraftGatewayHost
            | Self::DraftGatewayPort
            | Self::DraftGatewayUsername
            | Self::DraftGatewayDomain
            | Self::DraftGatewayPassword
            | Self::PromptUsername
            | Self::PromptDomain
            | Self::PromptPassword => Self::DraftHost,
        }
    }

    pub const fn next_prompt(self) -> Self {
        match self {
            Self::PromptUsername => Self::PromptDomain,
            Self::PromptDomain => Self::PromptPassword,
            _ => Self::PromptUsername,
        }
    }
}

/// Editable draft state backing the Z5 RDP Connect / Profile Editor modal.
///
/// Transient `password` is zeroized on drop, close, cancel, reset, and connect;
/// it is NEVER saved into [`RdpProfile`] or TOML config.
#[derive(Clone)]
pub struct RdpProfileDraft {
    pub editing_id: Option<String>,
    pub name: TextEditState,
    pub host: TextEditState,
    pub port: TextEditState,
    pub username: TextEditState,
    pub domain: TextEditState,
    /// Ephemeral password text (redacted in `Debug`, zeroized on clear/drop).
    pub password: TextEditState,
    pub password_visible: bool,
    pub via_ssh_host_id: Option<String>,
    pub security_protocol: RdpSecurityProtocol,
    pub tls_cert_policy: RdpTlsCertPolicy,
    pub resolution_mode: RdpResolutionMode,
    pub monitor_layout: RdpMonitorLayoutMode,
    pub custom_width: TextEditState,
    pub custom_height: TextEditState,
    pub dpi_scale_percent: u16,
    pub color_depth: RdpColorDepth,
    pub network_preset: RdpNetworkPreset,
    pub graphics_pipeline: RdpGraphicsPipeline,
    pub bulk_compression: RdpBulkCompression,
    pub target_fps: u16,
    pub bitmap_caching: bool,
    pub experience: RdpExperienceFlags,
    pub clipboard_mode: DesktopClipboardMode,
    pub audio_mode: RdpAudioMode,
    pub keyboard_mode: RdpKeyboardMode,
    pub view_only: bool,
    // --- Drive Redirection ---
    pub drive_enabled: bool,
    pub drive_local_path: TextEditState,
    pub drive_share_name: TextEditState,
    pub drive_read_only: bool,
    // --- RD Gateway ---
    pub gateway_enabled: bool,
    pub gateway_host: TextEditState,
    pub gateway_port: TextEditState,
    pub gateway_username: TextEditState,
    pub gateway_domain: TextEditState,
    /// Ephemeral RD Gateway password (stored only in OS Keychain, redacted in Debug, zeroized on drop).
    pub gateway_password: TextEditState,
    pub gateway_password_visible: bool,
    pub gateway_use_same_creds: bool,
    pub gateway_bypass_local: bool,
    pub favorite: bool,
    pub validation_error: Option<&'static str>,
}

impl std::fmt::Debug for RdpProfileDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdpProfileDraft")
            .field("editing_id", &self.editing_id)
            .field("host", &self.host.text())
            .field("port", &self.port.text())
            .field("password", &"<redacted>")
            .field("gateway_host", &self.gateway_host.text())
            .field("gateway_password", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl Drop for RdpProfileDraft {
    fn drop(&mut self) {
        self.clear_secret();
    }
}

impl Default for RdpProfileDraft {
    fn default() -> Self {
        Self::from_defaults(&RdpPluginConfig::default())
    }
}

impl RdpProfileDraft {
    pub fn from_defaults(cfg: &RdpPluginConfig) -> Self {
        let (cw, ch) = match cfg.default_resolution_mode {
            RdpResolutionMode::Custom { width, height } => (width, height),
            RdpResolutionMode::Preset { preset } => preset.dimensions(),
            RdpResolutionMode::DynamicResize => (1920, 1080),
        };
        Self {
            editing_id: None,
            name: TextEditState::default(),
            host: TextEditState::default(),
            port: TextEditState::new(DEFAULT_RDP_PORT.to_string()),
            username: TextEditState::default(),
            domain: TextEditState::default(),
            password: TextEditState::default(),
            password_visible: false,
            via_ssh_host_id: None,
            security_protocol: cfg.default_security_protocol,
            tls_cert_policy: cfg.default_tls_cert_policy,
            resolution_mode: cfg.default_resolution_mode,
            monitor_layout: RdpMonitorLayoutMode::Single,
            custom_width: TextEditState::new(cw.to_string()),
            custom_height: TextEditState::new(ch.to_string()),
            dpi_scale_percent: cfg.default_dpi_scale_percent,
            color_depth: cfg.default_color_depth,
            network_preset: cfg.default_network_preset,
            graphics_pipeline: cfg.default_graphics_pipeline,
            bulk_compression: cfg.default_bulk_compression,
            target_fps: cfg.default_target_fps,
            bitmap_caching: cfg.default_bitmap_caching,
            experience: cfg.default_experience,
            clipboard_mode: cfg.default_clipboard_mode,
            audio_mode: cfg.default_audio_mode,
            keyboard_mode: cfg.default_keyboard_mode,
            view_only: false,
            drive_enabled: false,
            drive_local_path: TextEditState::default(),
            drive_share_name: TextEditState::new(DEFAULT_DRIVE_SHARE_NAME.to_string()),
            drive_read_only: true,
            gateway_enabled: false,
            gateway_host: TextEditState::default(),
            gateway_port: TextEditState::new(DEFAULT_RDG_PORT.to_string()),
            gateway_username: TextEditState::default(),
            gateway_domain: TextEditState::default(),
            gateway_password: TextEditState::default(),
            gateway_password_visible: false,
            gateway_use_same_creds: true,
            gateway_bypass_local: true,
            favorite: false,
            validation_error: None,
        }
    }

    pub fn load_profile(&mut self, profile: &RdpProfile) {
        self.clear_secret();
        self.editing_id = Some(profile.id.clone());
        self.name.set_text(profile.name.clone());
        self.host.set_text(profile.host.clone());
        self.port.set_text(profile.port.to_string());
        self.username
            .set_text(profile.username.clone().unwrap_or_default());
        self.domain
            .set_text(profile.domain.clone().unwrap_or_default());
        self.via_ssh_host_id.clone_from(&profile.via_ssh_host_id);
        self.security_protocol = profile.security_protocol;
        self.tls_cert_policy = profile.tls_cert_policy;
        self.resolution_mode = profile.resolution_mode;
        self.monitor_layout = profile.monitor_layout.clone();
        let (cw, ch) = match profile.resolution_mode {
            RdpResolutionMode::Custom { width, height } => (width, height),
            RdpResolutionMode::Preset { preset } => preset.dimensions(),
            RdpResolutionMode::DynamicResize => (1920, 1080),
        };
        self.custom_width.set_text(cw.to_string());
        self.custom_height.set_text(ch.to_string());
        self.dpi_scale_percent = profile.dpi_scale_percent;
        self.color_depth = profile.color_depth;
        self.network_preset = profile.network_preset;
        self.graphics_pipeline = profile.graphics_pipeline;
        self.bulk_compression = profile.bulk_compression;
        self.target_fps = profile.target_fps;
        self.bitmap_caching = profile.bitmap_caching;
        self.experience = profile.experience;
        self.clipboard_mode = profile.clipboard_mode;
        self.audio_mode = profile.audio_mode;
        self.keyboard_mode = profile.keyboard_mode;
        self.view_only = profile.view_only;
        self.drive_enabled = profile.drive_redirect.enabled;
        self.drive_local_path
            .set_text(profile.drive_redirect.local_path.clone());
        self.drive_share_name
            .set_text(profile.drive_redirect.share_name.clone());
        self.drive_read_only = profile.drive_redirect.read_only;
        self.gateway_enabled = profile.gateway.enabled;
        self.gateway_host.set_text(profile.gateway.host.clone());
        self.gateway_port.set_text(profile.gateway.port.to_string());
        self.gateway_username
            .set_text(profile.gateway.username.clone().unwrap_or_default());
        self.gateway_domain
            .set_text(profile.gateway.domain.clone().unwrap_or_default());
        self.gateway_use_same_creds = profile.gateway.use_same_credentials;
        self.gateway_bypass_local = profile.gateway.bypass_for_local;
        self.favorite = profile.favorite;
        self.validation_error = None;
    }

    /// Volatile-zeroizes and clears all transient password buffers (RDP & RD Gateway).
    pub fn clear_secret(&mut self) {
        self.password.zeroize_and_clear();
        self.password_visible = false;
        self.gateway_password.zeroize_and_clear();
        self.gateway_password_visible = false;
    }

    /// Extracts an ephemeral RD Gateway password if typed, immediately wiping the input buffer.
    pub fn take_gateway_password(&mut self) -> Option<SecretString> {
        let pwd = self.gateway_password.text();
        if pwd.is_empty() {
            return None;
        }
        let secret = SecretString::new(pwd.to_string());
        self.gateway_password.zeroize_and_clear();
        self.gateway_password_visible = false;
        Some(secret)
    }

    /// Returns the ordered slice of currently visible text input focus targets for Tab cycling.
    pub fn active_focus_fields(&self) -> Vec<RdpInputFocus> {
        let mut fields = vec![
            RdpInputFocus::DraftHost,
            RdpInputFocus::DraftPort,
            RdpInputFocus::DraftUsername,
            RdpInputFocus::DraftDomain,
            RdpInputFocus::DraftPassword,
            RdpInputFocus::DraftName,
        ];
        if matches!(self.resolution_mode, RdpResolutionMode::Custom { .. }) {
            fields.push(RdpInputFocus::DraftCustomWidth);
            fields.push(RdpInputFocus::DraftCustomHeight);
        }
        if self.drive_enabled {
            fields.push(RdpInputFocus::DraftDrivePath);
            fields.push(RdpInputFocus::DraftDriveShareName);
        }
        if self.gateway_enabled {
            fields.push(RdpInputFocus::DraftGatewayHost);
            fields.push(RdpInputFocus::DraftGatewayPort);
            if !self.gateway_use_same_creds {
                fields.push(RdpInputFocus::DraftGatewayUsername);
                fields.push(RdpInputFocus::DraftGatewayDomain);
                fields.push(RdpInputFocus::DraftGatewayPassword);
            }
        }
        fields
    }

    /// Extracts an ephemeral [`RdpCredentialSubmission`] if a non-empty password was typed,
    /// then immediately clears and wipes the draft password buffer.
    pub fn take_launch_credentials(&mut self) -> Option<RdpCredentialSubmission> {
        let pwd = self.password.text();
        if pwd.is_empty() {
            return None;
        }
        let creds = RdpCredentialSubmission {
            username: self.username.text().trim().to_string(),
            domain: {
                let d = self.domain.text().trim();
                (!d.is_empty()).then(|| d.to_string())
            },
            password: SecretString::new(pwd.to_string()),
        };
        self.clear_secret();
        Some(creds)
    }

    /// Validates all form fields and produces a clean, secret-free [`RdpProfile`].
    pub fn build_profile(
        &mut self,
        defaults: &RdpPluginConfig,
    ) -> Result<RdpProfile, &'static str> {
        let host = self.host.text().trim().to_string();
        if host.is_empty() {
            let key = RdpKey::ErrHostRequired.key();
            self.validation_error = Some(key);
            return Err(key);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            let key = RdpKey::ErrHostInvalid.key();
            self.validation_error = Some(key);
            return Err(key);
        }

        let port = self
            .port
            .text()
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(RdpKey::ErrPortInvalid.key())
            .inspect_err(|err| {
                self.validation_error = Some(*err);
            })?;

        let resolution_mode = match self.resolution_mode {
            RdpResolutionMode::Custom { .. } => {
                let w = self
                    .custom_width
                    .text()
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| (MIN_RDP_DIMENSION..=MAX_RDP_WIDTH).contains(&n))
                    .ok_or(RdpKey::ErrDimensionsInvalid.key())
                    .inspect_err(|err| self.validation_error = Some(*err))?;
                let h = self
                    .custom_height
                    .text()
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| (MIN_RDP_DIMENSION..=MAX_RDP_HEIGHT).contains(&n))
                    .ok_or(RdpKey::ErrDimensionsInvalid.key())
                    .inspect_err(|err| self.validation_error = Some(*err))?;
                let (cw, ch) = clamp_rdp_dimensions(w, h);
                RdpResolutionMode::Custom {
                    width: cw,
                    height: ch,
                }
            }
            other => other,
        };

        let opt_str = |edit: &TextEditState| -> Option<String> {
            let t = edit.text().trim();
            (!t.is_empty()).then(|| t.to_string())
        };

        let drive_redirect = {
            let mut cfg = RdpDriveRedirectConfig {
                enabled: self.drive_enabled,
                local_path: self.drive_local_path.text().trim().to_string(),
                share_name: self.drive_share_name.text().trim().to_string(),
                read_only: self.drive_read_only,
            };
            cfg.normalize();
            if cfg.validate().is_err() {
                let key = RdpKey::ErrDrivePathRequired.key();
                self.validation_error = Some(key);
                return Err(key);
            }
            cfg
        };

        let gateway = if self.gateway_enabled {
            let gw_host = self.gateway_host.text().trim().to_string();
            if gw_host.is_empty() || gw_host.chars().any(|c| c.is_whitespace() || c.is_control()) {
                let key = RdpKey::ErrGatewayHostRequired.key();
                self.validation_error = Some(key);
                return Err(key);
            }
            let gw_port = self
                .gateway_port
                .text()
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or(RdpKey::ErrGatewayPortInvalid.key())
                .inspect_err(|err| self.validation_error = Some(*err))?;
            let mut gw = RdpGatewayConfig {
                enabled: true,
                host: gw_host,
                port: gw_port,
                username: opt_str(&self.gateway_username),
                domain: opt_str(&self.gateway_domain),
                use_same_credentials: self.gateway_use_same_creds,
                bypass_for_local: self.gateway_bypass_local,
            };
            gw.normalize();
            gw
        } else {
            RdpGatewayConfig {
                enabled: false,
                host: self.gateway_host.text().trim().to_string(),
                port: self
                    .gateway_port
                    .text()
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .unwrap_or(DEFAULT_RDG_PORT),
                username: opt_str(&self.gateway_username),
                domain: opt_str(&self.gateway_domain),
                use_same_credentials: self.gateway_use_same_creds,
                bypass_for_local: self.gateway_bypass_local,
            }
        };

        if let RdpMonitorLayoutMode::Custom { ref monitors } = self.monitor_layout
            && crate::multi_monitor::validate_monitor_specs(monitors).is_err()
        {
            let key = RdpKey::ErrMonitorLayoutInvalid.key();
            self.validation_error = Some(key);
            return Err(key);
        }

        let mut profile = self
            .editing_id
            .as_deref()
            .and_then(|id| defaults.profiles.iter().find(|p| p.id == id))
            .cloned()
            .unwrap_or_else(|| defaults.new_profile_from_defaults(host.clone(), port));
        profile.id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        profile.host = host;
        profile.port = port;
        profile.name = self.name.text().trim().to_string();
        profile.username = opt_str(&self.username);
        profile.domain = opt_str(&self.domain);
        profile.via_ssh_host_id.clone_from(&self.via_ssh_host_id);
        profile.security_protocol = self.security_protocol;
        profile.tls_cert_policy = self.tls_cert_policy;
        profile.resolution_mode = resolution_mode;
        profile.monitor_layout = self.monitor_layout.clone();
        profile.dpi_scale_percent = self.dpi_scale_percent;
        profile.color_depth = self.color_depth;
        profile.network_preset = self.network_preset;
        profile.graphics_pipeline = self.graphics_pipeline;
        profile.bulk_compression = self.bulk_compression;
        profile.target_fps = self.target_fps;
        profile.bitmap_caching = self.bitmap_caching;
        profile.lossy_compression = !matches!(self.network_preset, RdpNetworkPreset::Lan);
        profile.experience = self.experience;
        profile.clipboard_mode = self.clipboard_mode;
        profile.audio_mode = self.audio_mode;
        profile.drive_redirect = drive_redirect;
        profile.gateway = gateway;
        profile.keyboard_mode = self.keyboard_mode;
        profile.view_only = self.view_only;
        profile.favorite = self.favorite;
        profile.normalize();
        self.validation_error = None;
        Ok(profile)
    }
}

/// Interactive credential prompt input state (wiped immediately upon submit or dismiss).
#[derive(Clone, Default)]
pub struct RdpPromptInputState {
    pub initialized_for_session: Option<SessionId>,
    pub username: TextEditState,
    pub domain: TextEditState,
    pub password: TextEditState,
    pub password_visible: bool,
}

impl RdpPromptInputState {
    pub fn clear_secret(&mut self) {
        self.password.zeroize_and_clear();
        self.password_visible = false;
        self.initialized_for_session = None;
    }
}

impl Drop for RdpPromptInputState {
    fn drop(&mut self) {
        self.clear_secret();
    }
}

/// Plugin-private UI mutation messages routed via [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum RdpUiMsg {
    OpenConnectModal,
    OpenEditModal(String),
    CloseConnectModal,
    ResetDraft,
    FocusInput(Option<RdpInputFocus>),
    SetFieldText {
        focus: RdpInputFocus,
        text: String,
    },
    SetSelection {
        focus: RdpInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleDraftPasswordVisibility,
    SetDraftViaSshHost(Option<String>),
    SetDraftSecurity(RdpSecurityProtocol),
    SetDraftCertPolicy(RdpTlsCertPolicy),
    SetDraftResolutionDynamic,
    SetDraftResolutionPreset(RdpResolutionPreset),
    SetDraftResolutionCustom,
    SetDraftMonitorLayout(usize),
    SetDraftDpiScale(u16),
    SetDraftColorDepth(RdpColorDepth),
    SetDraftNetworkPreset(RdpNetworkPreset),
    SetDraftGraphics(RdpGraphicsPipeline),
    SetDraftCompression(RdpBulkCompression),
    SetDraftTargetFps(u16),
    SetDraftClipboard(DesktopClipboardMode),
    SetDraftAudio(RdpAudioMode),
    SetDraftKeyboard(RdpKeyboardMode),
    ToggleDraftBitmapCaching,
    ToggleDraftViewOnly,
    ToggleDraftDriveEnabled,
    ToggleDraftDriveReadOnly,
    ToggleDraftGatewayEnabled,
    ToggleDraftGatewaySameCreds,
    ToggleDraftGatewayBypassLocal,
    ToggleDraftGatewayPasswordVisibility,
    ToggleDraftExpWallpaper,
    ToggleDraftExpFullWindowDrag,
    ToggleDraftExpMenuAnimations,
    ToggleDraftExpVisualThemes,
    ToggleDraftExpFontSmoothing,
    ToggleDraftExpComposition,
    SaveDraft {
        connect: bool,
    },
    ConnectDraft,
    ConnectProfile(Box<RdpProfile>),
    EditProfile(String),
    DeleteProfile(String),
    ToggleFavorite(String),
    // --- Interactive Prompt Modal ---
    TogglePromptPasswordVisibility,
    SubmitCredentialsPrompt,
    CancelPrompt,
    ResolveTlsPrompt(TlsTrustDecision),
    // --- Live Session Drawer Patch ---
    PatchLiveExtra {
        session_id: SessionId,
        base: DesktopLiveSettings,
        key: &'static str,
        value: serde_json::Value,
    },
    // --- Global Settings Tab ---
    SetDefaultSecurity(RdpSecurityProtocol),
    SetDefaultCertPolicy(RdpTlsCertPolicy),
    SetDefaultNetworkPreset(RdpNetworkPreset),
    SetDefaultGraphics(RdpGraphicsPipeline),
    SetDefaultCompression(RdpBulkCompression),
    SetDefaultColorDepth(RdpColorDepth),
    SetDefaultTargetFps(u16),
    SetDefaultDpiScale(u16),
    SetDefaultAudio(RdpAudioMode),
    SetDefaultKeyboard(RdpKeyboardMode),
    ToggleDefaultBitmapCaching,
    ToggleDefaultSuppressHidden,
    ToggleDefaultFontSmoothing,
    ToggleDefaultWallpaper,
    ToggleDefaultComposition,
    RevokeKnownHost(String),
    ClearAllKnownHosts,
}

/// GPUI foreground-thread UI plugin companion to [`crate::RdpPlugin`].
pub struct RdpUiPlugin {
    shared: Arc<RwLock<RdpSharedState>>,
    gateway_vault: RdgCredentialVault,
    pub draft: RdpProfileDraft,
    pub prompt_input: RdpPromptInputState,
    pub focused_input: Option<RdpInputFocus>,
}

impl RdpUiPlugin {
    pub fn new(shared: Arc<RwLock<RdpSharedState>>) -> Self {
        let draft = RdpProfileDraft::from_defaults(&shared.read().config);
        Self {
            shared,
            gateway_vault: RdgCredentialVault::system(),
            draft,
            prompt_input: RdpPromptInputState::default(),
            focused_input: None,
        }
    }

    /// Injects a custom [`RdgCredentialVault`] (used in tests to avoid host OS keychain prompts).
    pub fn with_gateway_vault(mut self, vault: RdgCredentialVault) -> Self {
        self.gateway_vault = vault;
        self
    }

    /// Returns the most recent OS Keychain error recorded while persisting an RD Gateway password.
    pub fn last_gateway_keychain_error(&self) -> Option<String> {
        self.shared
            .read()
            .last_gateway_keychain_error
            .lock()
            .clone()
    }

    fn should_stage_gateway_secret(profile: &RdpProfile) -> bool {
        profile.via_ssh_host_id.is_none()
            && profile.gateway.is_active_for(&profile.host)
            && !profile.gateway.use_same_credentials
    }

    fn persist_gateway_password_off_thread(
        &self,
        gateway: &RdpGatewayConfig,
        secret: SecretString,
    ) {
        if !gateway.enabled || gateway.use_same_credentials || secret.is_empty() {
            return;
        }
        let seq = self
            .shared
            .read()
            .gateway_keychain_write_seq
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let shared = Arc::clone(&self.shared);
        let vault = self.gateway_vault.clone();
        let host = gateway.host.clone();
        let port = gateway.port;
        let user = gateway.username.clone().unwrap_or_default();
        let host_for_err = host.clone();
        let user_for_err = user.clone();
        // Never block the GPUI foreground thread on OS keychain I/O.
        if let Err(err) = std::thread::Builder::new()
            .name("pawsh-rdg-vault".to_string())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        let detail = err.to_string();
                        tracing::warn!(
                            gateway = %host,
                            port,
                            user = %user,
                            error = %detail,
                            "failed to initialize Tokio runtime for RD Gateway keychain persistence"
                        );
                        shared
                            .read()
                            .finish_gateway_keychain_write(seq, Some(detail));
                        return;
                    }
                };
                match rt.block_on(vault.store_password(&host, port, &user, &secret)) {
                    Ok(()) => {
                        shared.read().finish_gateway_keychain_write(seq, None);
                    }
                    Err(err) => {
                        let detail = err.to_string();
                        tracing::warn!(
                            gateway = %host,
                            port,
                            user = %user,
                            error = %detail,
                            "failed to store RD Gateway password in OS keychain"
                        );
                        shared
                            .read()
                            .finish_gateway_keychain_write(seq, Some(detail));
                    }
                }
            })
        {
            let detail = err.to_string();
            tracing::warn!(
                gateway = %host_for_err,
                port,
                user = %user_for_err,
                error = %detail,
                "failed to spawn RD Gateway keychain persistence thread"
            );
            self.shared
                .read()
                .finish_gateway_keychain_write(seq, Some(detail));
        }
    }

    fn focused_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focused_input? {
            RdpInputFocus::DraftName => Some(&mut self.draft.name),
            RdpInputFocus::DraftHost => Some(&mut self.draft.host),
            RdpInputFocus::DraftPort => Some(&mut self.draft.port),
            RdpInputFocus::DraftUsername => Some(&mut self.draft.username),
            RdpInputFocus::DraftDomain => Some(&mut self.draft.domain),
            RdpInputFocus::DraftPassword => Some(&mut self.draft.password),
            RdpInputFocus::DraftCustomWidth => Some(&mut self.draft.custom_width),
            RdpInputFocus::DraftCustomHeight => Some(&mut self.draft.custom_height),
            RdpInputFocus::DraftDrivePath => Some(&mut self.draft.drive_local_path),
            RdpInputFocus::DraftDriveShareName => Some(&mut self.draft.drive_share_name),
            RdpInputFocus::DraftGatewayHost => Some(&mut self.draft.gateway_host),
            RdpInputFocus::DraftGatewayPort => Some(&mut self.draft.gateway_port),
            RdpInputFocus::DraftGatewayUsername => Some(&mut self.draft.gateway_username),
            RdpInputFocus::DraftGatewayDomain => Some(&mut self.draft.gateway_domain),
            RdpInputFocus::DraftGatewayPassword => Some(&mut self.draft.gateway_password),
            RdpInputFocus::PromptUsername => Some(&mut self.prompt_input.username),
            RdpInputFocus::PromptDomain => Some(&mut self.prompt_input.domain),
            RdpInputFocus::PromptPassword => Some(&mut self.prompt_input.password),
        }
    }

    fn focused_edit(&self) -> Option<&TextEditState> {
        match self.focused_input? {
            RdpInputFocus::DraftName => Some(&self.draft.name),
            RdpInputFocus::DraftHost => Some(&self.draft.host),
            RdpInputFocus::DraftPort => Some(&self.draft.port),
            RdpInputFocus::DraftUsername => Some(&self.draft.username),
            RdpInputFocus::DraftDomain => Some(&self.draft.domain),
            RdpInputFocus::DraftPassword => Some(&self.draft.password),
            RdpInputFocus::DraftCustomWidth => Some(&self.draft.custom_width),
            RdpInputFocus::DraftCustomHeight => Some(&self.draft.custom_height),
            RdpInputFocus::DraftDrivePath => Some(&self.draft.drive_local_path),
            RdpInputFocus::DraftDriveShareName => Some(&self.draft.drive_share_name),
            RdpInputFocus::DraftGatewayHost => Some(&self.draft.gateway_host),
            RdpInputFocus::DraftGatewayPort => Some(&self.draft.gateway_port),
            RdpInputFocus::DraftGatewayUsername => Some(&self.draft.gateway_username),
            RdpInputFocus::DraftGatewayDomain => Some(&self.draft.gateway_domain),
            RdpInputFocus::DraftGatewayPassword => Some(&self.draft.gateway_password),
            RdpInputFocus::PromptUsername => Some(&self.prompt_input.username),
            RdpInputFocus::PromptDomain => Some(&self.prompt_input.domain),
            RdpInputFocus::PromptPassword => Some(&self.prompt_input.password),
        }
    }

    /// Copies selected text from the currently focused input while strictly suppressing
    /// clipboard copy from masked secret password fields.
    pub fn copy_focused_text(&self) -> Option<String> {
        let focus = self.focused_input?;
        let edit = self.focused_edit()?;
        Some(FormKeyDispatch::handle_copy(edit, focus.is_secret()))
    }

    fn sync_prompt_input_fields(&mut self) {
        let st = self.shared.read();
        let queue = st.prompt_queue.lock();
        if let Some(ActiveRdpPrompt::Credentials {
            session_id,
            initial_username,
            initial_domain,
            ..
        }) = queue.front()
            && self.prompt_input.initialized_for_session != Some(*session_id)
        {
            self.prompt_input.clear_secret();
            self.prompt_input.initialized_for_session = Some(*session_id);
            self.prompt_input
                .username
                .set_text(initial_username.clone());
            self.prompt_input
                .domain
                .set_text(initial_domain.clone().unwrap_or_default());
            self.focused_input = Some(if initial_username.is_empty() {
                RdpInputFocus::PromptUsername
            } else {
                RdpInputFocus::PromptPassword
            });
        }
    }

    /// Pure message processor callable from both GPUI `handle_message` and headless unit tests.
    pub fn process_message(&mut self, msg: RdpUiMsg) -> Vec<HostAction> {
        match msg {
            RdpUiMsg::OpenConnectModal => {
                let cfg = self.shared.read().config.clone();
                self.draft = RdpProfileDraft::from_defaults(&cfg);
                self.focused_input = Some(RdpInputFocus::DraftHost);
                vec![
                    ACTIONS.open_overlay(OVERLAY_RDP_CONNECT),
                    HostAction::NotifyPluginUi,
                ]
            }
            RdpUiMsg::OpenEditModal(id) => {
                let found = self
                    .shared
                    .read()
                    .config
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .cloned();
                if let Some(profile) = found {
                    self.draft.load_profile(&profile);
                    self.focused_input = Some(RdpInputFocus::DraftHost);
                    vec![
                        ACTIONS.open_overlay(OVERLAY_RDP_CONNECT),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    self.process_message(RdpUiMsg::OpenConnectModal)
                }
            }
            RdpUiMsg::CloseConnectModal => {
                self.draft.clear_secret();
                self.shared.read().invalidate_gateway_keychain_writes();
                self.focused_input = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ResetDraft => {
                let cfg = self.shared.read().config.clone();
                self.draft = RdpProfileDraft::from_defaults(&cfg);
                self.focused_input = Some(RdpInputFocus::DraftHost);
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::FocusInput(focus) => {
                self.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetFieldText { focus, text } => {
                self.focused_input = Some(focus);
                if let Some(edit) = self.focused_edit_mut() {
                    edit.set_text(text);
                }
                self.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetSelection {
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
            RdpUiMsg::ToggleDraftPasswordVisibility => {
                self.draft.password_visible = !self.draft.password_visible;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftViaSshHost(host_id) => {
                self.draft.via_ssh_host_id = host_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftSecurity(sec) => {
                self.draft.security_protocol = sec;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftCertPolicy(policy) => {
                self.draft.tls_cert_policy = policy;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftResolutionDynamic => {
                self.draft.resolution_mode = RdpResolutionMode::DynamicResize;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftResolutionPreset(preset) => {
                let (w, h) = preset.dimensions();
                self.draft.resolution_mode = RdpResolutionMode::Preset { preset };
                self.draft.custom_width.set_text(w.to_string());
                self.draft.custom_height.set_text(h.to_string());
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftResolutionCustom => {
                let w = self
                    .draft
                    .custom_width
                    .text()
                    .parse::<u16>()
                    .unwrap_or(1920);
                let h = self
                    .draft
                    .custom_height
                    .text()
                    .parse::<u16>()
                    .unwrap_or(1080);
                let (cw, ch) = clamp_rdp_dimensions(w, h);
                self.draft.resolution_mode = RdpResolutionMode::Custom {
                    width: cw,
                    height: ch,
                };
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftMonitorLayout(idx) => {
                let (w, h) = match self.draft.resolution_mode {
                    RdpResolutionMode::Preset { preset } => preset.dimensions(),
                    RdpResolutionMode::Custom { width, height } => (width, height),
                    RdpResolutionMode::DynamicResize => (1920, 1080),
                };
                self.draft.monitor_layout =
                    RdpMonitorLayoutMode::from_index(idx, w, h, self.draft.dpi_scale_percent);
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftDpiScale(dpi) => {
                self.draft.dpi_scale_percent = dpi.clamp(100, 500);
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftColorDepth(depth) => {
                self.draft.color_depth = depth;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftNetworkPreset(preset) => {
                self.draft.network_preset = preset;
                if preset != RdpNetworkPreset::Custom {
                    self.draft.experience = RdpExperienceFlags::for_network_preset(preset);
                }
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftGraphics(gfx) => {
                self.draft.graphics_pipeline = gfx;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftCompression(comp) => {
                self.draft.bulk_compression = comp;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftTargetFps(fps) => {
                self.draft.target_fps = if fps == 0 { 0 } else { fps.clamp(5, 120) };
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftClipboard(mode) => {
                self.draft.clipboard_mode = mode;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftAudio(mode) => {
                self.draft.audio_mode = mode;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SetDraftKeyboard(mode) => {
                self.draft.keyboard_mode = mode;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftBitmapCaching => {
                self.draft.bitmap_caching = !self.draft.bitmap_caching;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftViewOnly => {
                self.draft.view_only = !self.draft.view_only;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftDriveEnabled => {
                self.draft.drive_enabled = !self.draft.drive_enabled;
                self.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftDriveReadOnly => {
                self.draft.drive_read_only = !self.draft.drive_read_only;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftGatewayEnabled => {
                self.draft.gateway_enabled = !self.draft.gateway_enabled;
                self.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftGatewaySameCreds => {
                self.draft.gateway_use_same_creds = !self.draft.gateway_use_same_creds;
                if self.draft.gateway_use_same_creds {
                    self.draft.gateway_password.zeroize_and_clear();
                    self.draft.gateway_password_visible = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftGatewayBypassLocal => {
                self.draft.gateway_bypass_local = !self.draft.gateway_bypass_local;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftGatewayPasswordVisibility => {
                self.draft.gateway_password_visible = !self.draft.gateway_password_visible;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpWallpaper => {
                self.draft.experience.show_wallpaper = !self.draft.experience.show_wallpaper;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpFullWindowDrag => {
                self.draft.experience.full_window_drag = !self.draft.experience.full_window_drag;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpMenuAnimations => {
                self.draft.experience.menu_animations = !self.draft.experience.menu_animations;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpVisualThemes => {
                self.draft.experience.visual_themes = !self.draft.experience.visual_themes;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpFontSmoothing => {
                self.draft.experience.font_smoothing = !self.draft.experience.font_smoothing;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ToggleDraftExpComposition => {
                self.draft.experience.desktop_composition =
                    !self.draft.experience.desktop_composition;
                self.draft.network_preset = RdpNetworkPreset::Custom;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::ConnectDraft => {
                let defaults = self.shared.read().config.clone();
                match self.draft.build_profile(&defaults) {
                    Ok(profile) => {
                        if let Some(gw_pwd) = self.draft.take_gateway_password()
                            && profile.gateway.enabled
                            && !profile.gateway.use_same_credentials
                        {
                            if Self::should_stage_gateway_secret(&profile) {
                                let key = gateway_launch_secret_key(
                                    &profile.gateway.host,
                                    profile.gateway.port,
                                    profile.gateway.username.as_deref().unwrap_or_default(),
                                );
                                self.shared
                                    .read()
                                    .gateway_launch_secrets
                                    .lock()
                                    .insert(key, gw_pwd.clone());
                            }
                            self.persist_gateway_password_off_thread(&profile.gateway, gw_pwd);
                        }
                        if let Some(creds) = self.draft.take_launch_credentials() {
                            self.shared
                                .read()
                                .launch_secrets
                                .lock()
                                .push(&profile.endpoint_string(), creds);
                        }
                        self.focused_input = None;
                        vec![
                            HostAction::CloseOverlay,
                            HostAction::CloseSettings,
                            HostAction::OpenTab(profile.to_session_target()),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            RdpUiMsg::SaveDraft { connect } => {
                let defaults = self.shared.read().config.clone();
                match self.draft.build_profile(&defaults) {
                    Ok(profile) => {
                        let target = profile.to_session_target();
                        let ep = profile.endpoint_string();
                        let saved_id = profile.id.clone();
                        if let Some(gw_pwd) = self.draft.take_gateway_password()
                            && profile.gateway.enabled
                            && !profile.gateway.use_same_credentials
                        {
                            if connect && Self::should_stage_gateway_secret(&profile) {
                                let key = gateway_launch_secret_key(
                                    &profile.gateway.host,
                                    profile.gateway.port,
                                    profile.gateway.username.as_deref().unwrap_or_default(),
                                );
                                self.shared
                                    .read()
                                    .gateway_launch_secrets
                                    .lock()
                                    .insert(key, gw_pwd.clone());
                            }
                            self.persist_gateway_password_off_thread(&profile.gateway, gw_pwd);
                        }
                        if connect && let Some(creds) = self.draft.take_launch_credentials() {
                            self.shared.read().launch_secrets.lock().push(&ep, creds);
                        } else {
                            self.draft.clear_secret();
                        }
                        self.shared.write().upsert_profile(profile);
                        let mut actions =
                            vec![ACTIONS.save_config(self.shared.read().config.to_toml_value())];
                        if connect {
                            let cfg = self.shared.read().config.clone();
                            self.draft = RdpProfileDraft::from_defaults(&cfg);
                            self.focused_input = None;
                            actions.push(HostAction::CloseOverlay);
                            actions.push(HostAction::CloseSettings);
                            actions.push(HostAction::OpenTab(target));
                        } else {
                            self.draft.editing_id = Some(saved_id);
                        }
                        actions.push(HostAction::NotifyPluginUi);
                        actions
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            RdpUiMsg::ConnectProfile(profile) => {
                self.draft.clear_secret();
                self.focused_input = None;
                vec![
                    HostAction::CloseOverlay,
                    HostAction::CloseSettings,
                    HostAction::OpenTab(profile.to_session_target()),
                    HostAction::NotifyPluginUi,
                ]
            }
            RdpUiMsg::EditProfile(id) => {
                let found = self
                    .shared
                    .read()
                    .config
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .cloned();
                if let Some(profile) = found {
                    self.draft.load_profile(&profile);
                    self.focused_input = Some(RdpInputFocus::DraftHost);
                }
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::DeleteProfile(id) => {
                let removed = self.shared.write().delete_profile(&id);
                if self.draft.editing_id.as_deref() == Some(id.as_str()) {
                    let cfg = self.shared.read().config.clone();
                    self.draft = RdpProfileDraft::from_defaults(&cfg);
                }
                if removed {
                    ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            RdpUiMsg::ToggleFavorite(id) => {
                if self.shared.write().toggle_favorite(&id) {
                    ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
                } else {
                    Vec::new()
                }
            }
            RdpUiMsg::TogglePromptPasswordVisibility => {
                self.prompt_input.password_visible = !self.prompt_input.password_visible;
                vec![HostAction::NotifyPluginUi]
            }
            RdpUiMsg::SubmitCredentialsPrompt => {
                let next_prompt = self.shared.read().prompt_queue.lock().pop_front();
                if let Some(ActiveRdpPrompt::Credentials { reply, .. }) = next_prompt {
                    let submission = RdpCredentialSubmission {
                        username: self.prompt_input.username.text().trim().to_string(),
                        domain: {
                            let d = self.prompt_input.domain.text().trim();
                            (!d.is_empty()).then(|| d.to_string())
                        },
                        password: SecretString::new(self.prompt_input.password.text().to_string()),
                    };
                    self.prompt_input.clear_secret();
                    let _ = reply.send(Some(submission));
                }
                self.finish_prompt_action()
            }
            RdpUiMsg::CancelPrompt => {
                let next_prompt = self.shared.read().prompt_queue.lock().pop_front();
                self.prompt_input.clear_secret();
                if let Some(prompt) = next_prompt {
                    match prompt {
                        ActiveRdpPrompt::Credentials { reply, .. } => {
                            let _ = reply.send(None);
                        }
                        ActiveRdpPrompt::TlsCertificate { reply, .. } => {
                            let _ = reply.send(TlsTrustDecision::Reject);
                        }
                    }
                }
                self.finish_prompt_action()
            }
            RdpUiMsg::ResolveTlsPrompt(decision) => {
                let next_prompt = self.shared.read().prompt_queue.lock().pop_front();
                if let Some(ActiveRdpPrompt::TlsCertificate { reply, .. }) = next_prompt {
                    let _ = reply.send(decision);
                }
                self.finish_prompt_action()
            }
            RdpUiMsg::PatchLiveExtra {
                session_id,
                mut base,
                key,
                value,
            } => {
                base.protocol_extra.insert(key.to_string(), value.clone());
                if key == EXTRA_PASSTHROUGH_SUPER
                    && let Some(b) = value.as_bool()
                {
                    base.capture_all_keys = b;
                }
                vec![
                    HostAction::UpdateDesktopLiveSettings {
                        session_id,
                        settings: base,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            RdpUiMsg::SetDefaultSecurity(sec) => {
                self.shared.write().config.default_security_protocol = sec;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultCertPolicy(policy) => {
                self.shared.write().config.default_tls_cert_policy = policy;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultNetworkPreset(preset) => {
                {
                    let mut st = self.shared.write();
                    st.config.default_network_preset = preset;
                    if preset != RdpNetworkPreset::Custom {
                        st.config.default_experience =
                            RdpExperienceFlags::for_network_preset(preset);
                    }
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultGraphics(gfx) => {
                self.shared.write().config.default_graphics_pipeline = gfx;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultCompression(comp) => {
                self.shared.write().config.default_bulk_compression = comp;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultColorDepth(depth) => {
                self.shared.write().config.default_color_depth = depth;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultTargetFps(fps) => {
                self.shared.write().config.default_target_fps =
                    if fps == 0 { 0 } else { fps.clamp(5, 120) };
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultDpiScale(dpi) => {
                self.shared.write().config.default_dpi_scale_percent = dpi.clamp(100, 500);
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultAudio(mode) => {
                self.shared.write().config.default_audio_mode = mode;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::SetDefaultKeyboard(mode) => {
                self.shared.write().config.default_keyboard_mode = mode;
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::ToggleDefaultBitmapCaching => {
                {
                    let mut st = self.shared.write();
                    st.config.default_bitmap_caching = !st.config.default_bitmap_caching;
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::ToggleDefaultSuppressHidden => {
                {
                    let mut st = self.shared.write();
                    st.config.default_suppress_output_when_hidden =
                        !st.config.default_suppress_output_when_hidden;
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::ToggleDefaultFontSmoothing => {
                {
                    let mut st = self.shared.write();
                    st.config.default_experience.font_smoothing =
                        !st.config.default_experience.font_smoothing;
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::ToggleDefaultWallpaper => {
                {
                    let mut st = self.shared.write();
                    st.config.default_experience.show_wallpaper =
                        !st.config.default_experience.show_wallpaper;
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::ToggleDefaultComposition => {
                {
                    let mut st = self.shared.write();
                    st.config.default_experience.desktop_composition =
                        !st.config.default_experience.desktop_composition;
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
            RdpUiMsg::RevokeKnownHost(endpoint) => {
                if self.shared.write().config.revoke_known_host(&endpoint) {
                    ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
                } else {
                    Vec::new()
                }
            }
            RdpUiMsg::ClearAllKnownHosts => {
                {
                    let mut st = self.shared.write();
                    st.config.known_hosts.clear();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml_value())
            }
        }
    }

    fn finish_prompt_action(&mut self) -> Vec<HostAction> {
        let has_more = !self.shared.read().prompt_queue.lock().is_empty();
        if has_more {
            self.sync_prompt_input_fields();
            vec![HostAction::NotifyPluginUi]
        } else {
            self.focused_input = None;
            vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
        }
    }
}

impl UiPlugin for RdpUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        rdp_capabilities()
    }

    fn priority(&self) -> i32 {
        118
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.draft.clear_secret();
        self.prompt_input.clear_secret();
        self.focused_input = None;
        Vec::new()
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        matches!(
            view.active_overlay.map(OverlayId::as_str),
            Some(OVERLAY_RDP_CONNECT | OVERLAY_RDP_PROMPT)
        )
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<RdpUiMsg>() else {
            return Vec::new();
        };
        self.process_message(*msg)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        crate::via_ssh::sync_rdp_ssh_service(&self.shared, view.services);
        match command_id.as_str() {
            CMD_OPEN_CONNECT => self.process_message(RdpUiMsg::OpenConnectModal),
            CMD_SETTINGS => vec![HostAction::open_settings_tab(TAB_RDP)],
            other => {
                if let Some(id) = other.strip_prefix(CMD_EDIT_PROFILE_PREFIX) {
                    self.process_message(RdpUiMsg::OpenEditModal(id.to_string()))
                } else if let Some(id) = other.strip_prefix(CMD_DELETE_PROFILE_PREFIX) {
                    self.process_message(RdpUiMsg::DeleteProfile(id.to_string()))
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
        if overlay == OVERLAY_RDP_CONNECT {
            let masked = self.focused_input.is_some_and(RdpInputFocus::is_secret);
            let fields = self.draft.active_focus_fields();
            let edit = self.focused_edit_mut();
            return match FormKeyDispatch::dispatch_keystroke(keystroke, edit, masked, cx) {
                FormKeyAction::Dismiss => Some(self.process_message(RdpUiMsg::CloseConnectModal)),
                FormKeyAction::Submit => Some(self.process_message(RdpUiMsg::ConnectDraft)),
                FormKeyAction::FocusNext => {
                    self.focused_input =
                        FormKeyDispatch::cycle_focus(&fields, self.focused_input, false);
                    Some(vec![HostAction::NotifyPluginUi])
                }
                FormKeyAction::FocusPrev => {
                    self.focused_input =
                        FormKeyDispatch::cycle_focus(&fields, self.focused_input, true);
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
            };
        }

        if overlay == OVERLAY_RDP_PROMPT {
            self.sync_prompt_input_fields();
            let is_creds = matches!(
                self.shared.read().prompt_queue.lock().front(),
                Some(ActiveRdpPrompt::Credentials { .. })
            );
            let masked = self.focused_input.is_some_and(RdpInputFocus::is_secret);
            let edit = if is_creds {
                self.focused_edit_mut()
            } else {
                None
            };
            return match FormKeyDispatch::dispatch_keystroke(keystroke, edit, masked, cx) {
                FormKeyAction::Dismiss => Some(self.process_message(RdpUiMsg::CancelPrompt)),
                FormKeyAction::Submit => {
                    if is_creds {
                        Some(self.process_message(RdpUiMsg::SubmitCredentialsPrompt))
                    } else {
                        Some(Vec::new())
                    }
                }
                FormKeyAction::FocusNext => {
                    if is_creds {
                        self.focused_input =
                            FormKeyDispatch::cycle_focus(PROMPT_FIELDS, self.focused_input, false);
                        Some(vec![HostAction::NotifyPluginUi])
                    } else {
                        Some(Vec::new())
                    }
                }
                FormKeyAction::FocusPrev => {
                    if is_creds {
                        self.focused_input =
                            FormKeyDispatch::cycle_focus(PROMPT_FIELDS, self.focused_input, true);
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
            };
        }

        None
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.wants_input(view) {
            return None;
        }
        self.copy_focused_text()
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

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        crate::via_ssh::sync_rdp_ssh_service(&self.shared, view.services);
        match overlay_id.as_str() {
            OVERLAY_RDP_CONNECT => {
                let config = self.shared.read().config.clone();
                let gw_keychain_err = self.last_gateway_keychain_error();
                Some(render_rdp_connect_modal_with_notice(
                    &config,
                    &self.draft,
                    self.focused_input,
                    gw_keychain_err.as_deref(),
                    view,
                    sink,
                ))
            }
            OVERLAY_RDP_PROMPT => {
                let st = self.shared.read();
                let queue = st.prompt_queue.lock();
                let front = queue.front()?;
                Some(render_rdp_prompt_modal(
                    front,
                    &self.prompt_input,
                    self.focused_input,
                    view,
                    sink,
                ))
            }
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
        telemetry: &DesktopTelemetry,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if target.transport_id != SCHEME_RDP {
            return None;
        }
        let diag = self
            .shared
            .read()
            .live_diagnostics
            .get(&session_id)
            .cloned();
        Some(render_rdp_live_controls(
            session_id,
            live_settings,
            telemetry,
            diag.as_ref(),
            view,
            sink,
        ))
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        crate::via_ssh::sync_rdp_ssh_service(&self.shared, view.services);
        if align != StatusAlign::Left {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SCHEME_RDP {
            return Vec::new();
        }
        let diag = self
            .shared
            .read()
            .live_diagnostics
            .get(&session.id)
            .cloned();

        let theme = view.theme;
        let ct = &theme.components;

        let status_tone = match &session.connection_state {
            pawsh_core::ConnectionState::Connected => Tone::Success,
            pawsh_core::ConnectionState::Connecting
            | pawsh_core::ConnectionState::Authenticating
            | pawsh_core::ConnectionState::Reconnecting { .. } => Tone::Warning,
            pawsh_core::ConnectionState::Disconnected { .. } => Tone::Neutral,
            pawsh_core::ConnectionState::Failed { .. } => Tone::Danger,
        };
        let mut parts = vec!["RDP".to_string()];
        if let Some(d) = diag {
            if let Some(tunnel_badge) = d.via_ssh_badge {
                parts.push(tunnel_badge);
            }
            if let Some(gw_badge) = d.gateway_badge {
                parts.push(gw_badge);
            }
            if !d.active_codec.is_empty() {
                parts.push(d.active_codec);
            }
            if !d.security_label.is_empty() {
                parts.push(d.security_label);
            }
        }

        let pill = div()
            .id("rdp-status-pill")
            .h(ui_rem(view.chrome_metrics().status_segment_h))
            .px(ui_rem(7.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(5.0))
            .whitespace_nowrap()
            .text_size(ui_rem(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_muted)
            .child(StatusDot::from_tone(status_tone, ct).size(6.0))
            .child(parts.join(" · "));

        vec![pill.into_any_element()]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_RDP.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: RdpKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Monitor.asset_path().to_string()),
            priority: 48,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        if tab_id == TAB_RDP {
            Some(RdpKey::SettingsTabDesc.key().to_string())
        } else {
            None
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_RDP {
            return Vec::new();
        }
        let cfg = self.shared.read().config.clone();
        build_rdp_sub_sections(&cfg, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_RDP {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        Some(render_rdp_overview_header(&cfg, view, sink))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_RDP {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        Some(render_rdp_settings_sub_section(
            &cfg,
            sub_section_id,
            view,
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {}

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_RDP, RdpKey::DialogSecSaved.key())
                .with_anchor(SUB_RDP_PROFILES)
                .with_keywords([
                    RdpKey::SettingsOpenConnect.key(),
                    "profiles",
                    "saved",
                    "remote desktop",
                    "rdp",
                ]),
            SettingsSearchItem::new(TAB_RDP, RdpKey::SubSecurityTitle.key())
                .with_anchor(SUB_RDP_SECURITY)
                .with_keywords([
                    RdpKey::DialogFieldSecurity.key(),
                    RdpKey::DialogFieldCertPolicy.key(),
                    RdpKey::SettingsSecTrustedCerts.key(),
                    RdpKey::SettingsClearCerts.key(),
                    "nla",
                    "tls",
                    "tofu",
                    "certificate",
                ]),
            SettingsSearchItem::new(TAB_RDP, RdpKey::SettingsSecDefaults.key())
                .with_anchor(SUB_RDP_DISPLAY)
                .with_keywords([
                    RdpKey::DialogFieldNetworkPreset.key(),
                    RdpKey::DialogFieldGraphics.key(),
                    RdpKey::DialogFieldCompression.key(),
                    RdpKey::DialogFieldColorDepth.key(),
                    RdpKey::DialogFieldTargetFps.key(),
                    RdpKey::DialogFieldDpiScale.key(),
                    RdpKey::DialogFieldAudio.key(),
                    RdpKey::DialogFieldKeyboard.key(),
                    "egfx",
                    "remote desktop",
                    "rdp",
                ]),
            SettingsSearchItem::new(TAB_RDP, RdpKey::SettingsSecExperience.key())
                .with_anchor(SUB_RDP_DISPLAY)
                .with_keywords([
                    RdpKey::LiveSuppressHidden.key(),
                    RdpKey::LiveServerCursor.key(),
                    "bitmap cache",
                    "audio",
                    "dpi",
                ]),
            SettingsSearchItem::new(TAB_RDP, RdpKey::SettingsSecTrustedCerts.key())
                .with_anchor(SUB_RDP_SECURITY)
                .with_keywords([RdpKey::SettingsClearCerts.key(), "certificate"]),
        ];
        if let Some(st) = self.shared.try_read() {
            for profile in &st.config.profiles {
                items.push(
                    SettingsSearchItem::new(TAB_RDP, profile.display_name())
                        .with_anchor(SUB_RDP_PROFILES)
                        .with_section(RdpKey::DialogSecSaved.key())
                        .with_keyword(profile.display_subtitle()),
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
        if tab_id != TAB_RDP {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        Some(render_rdp_settings_tab(&cfg, view, sink))
    }
}

/// Helper reading an RDP live extra string/u16/bool from `DesktopLiveSettings`.
pub fn live_extra_keyboard(live: &DesktopLiveSettings) -> RdpKeyboardMode {
    live.protocol_extra
        .get(EXTRA_KEYBOARD_MODE)
        .and_then(serde_json::Value::as_str)
        .and_then(RdpKeyboardMode::parse)
        .unwrap_or_default()
}

pub fn live_extra_dpi(live: &DesktopLiveSettings) -> u16 {
    live.protocol_extra
        .get(EXTRA_DPI_SCALE_PERCENT)
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .map_or(100, |v| v.clamp(100, 500))
}

pub fn live_extra_bool(live: &DesktopLiveSettings, key: &str, default: bool) -> bool {
    live.protocol_extra
        .get(key)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(default)
}

pub fn live_extra_reconnect(live: &DesktopLiveSettings) -> RdpReconnectPolicy {
    live.protocol_extra
        .get(EXTRA_RECONNECT_POLICY)
        .and_then(serde_json::Value::as_str)
        .and_then(RdpReconnectPolicy::parse)
        .unwrap_or_default()
}

#[allow(dead_code, reason = "ensures extra key constants stay referenced")]
const _EXTRA_KEYS: [&str; 3] = [
    EXTRA_SERVER_CURSOR,
    EXTRA_SUPPRESS_WHEN_HIDDEN,
    EXTRA_AUDIO_MUTED,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdp::tls::TlsCertPromptInfo;
    use tokio::sync::oneshot;

    #[test]
    fn draft_validation_crud_and_secret_hygiene() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));

        // 1. Empty host fails validation without closing modal or persisting.
        ui.draft.host.set_text(String::new());
        let actions = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert!(ui.draft.validation_error.is_some());
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        // 2. Valid draft with transient password: Debug redacts password, copy_focused_text blocks secret,
        //    SaveDraft{connect:true} stages zeroized SecretString privately and NEVER writes password
        //    into saved TOML config or SessionTarget.
        ui.draft.name.set_text("Prod Win11".to_string());
        ui.draft.host.set_text("win11.corp.lan".to_string());
        ui.draft.port.set_text("3389".to_string());
        ui.draft.username.set_text("alice".to_string());
        ui.draft.domain.set_text("CORP".to_string());
        ui.draft.password.set_text("UltraSecretPwd!99".to_string());

        let dbg_str = format!("{:?}", ui.draft);
        assert!(!dbg_str.contains("UltraSecretPwd!99"));
        assert!(dbg_str.contains("<redacted>"));

        ui.focused_input = Some(RdpInputFocus::DraftPassword);
        assert_eq!(ui.copy_focused_text(), Some(String::new()));
        ui.focused_input = Some(RdpInputFocus::PromptPassword);
        assert_eq!(ui.copy_focused_text(), Some(String::new()));

        let save_actions = ui.process_message(RdpUiMsg::SaveDraft { connect: true });
        assert_eq!(ui.draft.password.text(), "");
        assert_eq!(shared.read().config.profiles.len(), 1);

        // Verify persisted TOML and SessionTarget contain zero plaintext password.
        let toml_str = toml::to_string(&shared.read().config.to_toml_value()).expect("toml");
        assert!(!toml_str.contains("UltraSecretPwd!99"));
        let target_opt = save_actions.iter().find_map(|a| match a {
            HostAction::OpenTab(t) => Some(t),
            _ => None,
        });
        let target = target_opt.expect("expected OpenTab action");
        let target_json = serde_json::to_string(target).expect("serialize target");
        assert!(!target_json.contains("UltraSecretPwd!99"));

        // Staged launch secret is retrievable once and then empty.
        let staged = shared
            .read()
            .launch_secrets
            .lock()
            .take("win11.corp.lan:3389")
            .expect("staged launch secret");
        assert_eq!(staged.password.expose(), "UltraSecretPwd!99");
        assert!(
            shared
                .read()
                .launch_secrets
                .lock()
                .take("win11.corp.lan:3389")
                .is_none()
        );

        // 3. Favorite toggle, edit, and delete CRUD.
        let id = shared.read().config.profiles[0].id.clone();
        let _ = ui.process_message(RdpUiMsg::ToggleFavorite(id.clone()));
        assert!(shared.read().config.profiles[0].favorite);
        let _ = ui.process_message(RdpUiMsg::EditProfile(id.clone()));
        assert_eq!(ui.draft.editing_id.as_deref(), Some(id.as_str()));
        let _ = ui.process_message(RdpUiMsg::DeleteProfile(id));
        assert_eq!(shared.read().config.profiles.len(), 0);
    }

    #[test]
    fn rdp_edit_command_preserves_metadata_prevents_duplicates_and_delete_command_cleans_up() {
        use crate::quick_connect::RdpQuickConnectProvider;
        use pawsh_plugin_api::QuickConnectProvider;

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut prof = RdpProfile::new("rdp-prod.corp.local", 3390);
        prof.name = "Prod Desktop".to_string();
        prof.username = Some("admin".to_string());
        prof.domain = Some("CORP".to_string());
        prof.favorite = true;
        prof.color_tag = Some("#22C55E".to_string());
        prof.env_tag = Some("prod".to_string());
        prof.client_name = Some("PAWSHBOX".to_string());
        prof.scaling_mode = pawsh_core::DesktopScalingMode::ActualSize;
        prof.reconnect_policy = RdpReconnectPolicy::Manual;
        let pid = prof.id.clone();
        {
            let mut st = shared.write();
            st.active = true;
            st.upsert_profile(prof);
        }

        // 1. QuickConnectProvider exposes per-entry edit_command and delete_command for saved
        //    profiles and None for direct targets.
        let qc = RdpQuickConnectProvider::new(Arc::clone(&shared));
        let direct = qc
            .parse_direct_target("rdp://10.0.0.1:3389")
            .expect("direct target");
        assert!(direct.edit_command.is_none());
        assert!(direct.delete_command.is_none());

        let entries = qc.search_entries("");
        assert_eq!(entries.len(), 1);
        let edit_cmd = entries[0].edit_command.clone().expect("edit_command");
        let del_cmd = entries[0].delete_command.clone().expect("delete_command");
        assert_eq!(edit_cmd.as_str(), format!("{CMD_EDIT_PROFILE_PREFIX}{pid}"));
        assert_eq!(
            del_cmd.as_str(),
            format!("{CMD_DELETE_PROFILE_PREFIX}{pid}")
        );

        // 2. OpenEditModal loads ALL saved fields into draft (never empty!).
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        let open_actions = ui.process_message(RdpUiMsg::OpenEditModal(pid.clone()));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_RDP_CONNECT
        )));
        assert_eq!(ui.draft.editing_id.as_deref(), Some(pid.as_str()));
        assert_eq!(ui.draft.name.text(), "Prod Desktop");
        assert_eq!(ui.draft.host.text(), "rdp-prod.corp.local");
        assert_eq!(ui.draft.port.text(), "3390");
        assert_eq!(ui.draft.username.text(), "admin");
        assert_eq!(ui.draft.domain.text(), "CORP");

        // 3. Double SaveDraft{connect:false} updates in-place (no duplicates) and preserves
        //    unedited metadata fields.
        ui.draft.name.set_text("Prod Desktop v2".to_string());
        let _ = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert_eq!(ui.draft.editing_id.as_deref(), Some(pid.as_str()));
        let _ = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert_eq!(shared.read().config.profiles.len(), 1);
        let updated = shared.read().config.profiles[0].clone();
        assert_eq!(updated.id, pid);
        assert_eq!(updated.name, "Prod Desktop v2");
        assert!(updated.favorite);
        assert_eq!(updated.color_tag.as_deref(), Some("#22C55E"));
        assert_eq!(updated.env_tag.as_deref(), Some("prod"));
        assert_eq!(updated.client_name.as_deref(), Some("PAWSHBOX"));
        assert_eq!(
            updated.scaling_mode,
            pawsh_core::DesktopScalingMode::ActualSize
        );
        assert_eq!(updated.reconnect_policy, RdpReconnectPolicy::Manual);

        // 4. DeleteProfile removes profile, resets draft.editing_id, and persists config.
        let del_actions = ui.process_message(RdpUiMsg::DeleteProfile(pid));
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(shared.read().config.profiles.len(), 0);
        assert!(ui.draft.editing_id.is_none());
    }

    #[test]
    fn live_extra_patch_prompts_and_known_host_revocation() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        let sid = SessionId::new();

        // 1. PatchLiveExtra emits HostAction::UpdateDesktopLiveSettings and syncs capture_all_keys.
        let actions = ui.process_message(RdpUiMsg::PatchLiveExtra {
            session_id: sid,
            base: DesktopLiveSettings::default(),
            key: EXTRA_PASSTHROUGH_SUPER,
            value: serde_json::Value::Bool(false),
        });
        let updated = actions.iter().find_map(|a| match a {
            HostAction::UpdateDesktopLiveSettings {
                session_id,
                settings,
            } if *session_id == sid => Some(settings),
            _ => None,
        });
        let settings = updated.expect("expected UpdateDesktopLiveSettings");
        assert!(!settings.capture_all_keys);
        assert!(!live_extra_bool(settings, EXTRA_PASSTHROUGH_SUPER, true));

        // 2. Interactive Credentials prompt submission delivers SecretString & wipes input buffer.
        let (cred_tx, cred_rx) = oneshot::channel();
        shared.read().enqueue_prompt(ActiveRdpPrompt::Credentials {
            session_id: sid,
            endpoint: "10.0.0.8:3389".to_string(),
            initial_username: "bob".to_string(),
            initial_domain: Some("LAB".to_string()),
            reply: cred_tx,
        });
        ui.sync_prompt_input_fields();
        ui.prompt_input.password.set_text("TempPass42".to_string());
        let _ = ui.process_message(RdpUiMsg::SubmitCredentialsPrompt);
        assert_eq!(ui.prompt_input.password.text(), "");
        let received = cred_rx
            .blocking_recv()
            .expect("cred reply")
            .expect("some creds");
        assert_eq!(received.username, "bob");
        assert_eq!(received.domain.as_deref(), Some("LAB"));
        assert_eq!(received.password.expose(), "TempPass42");

        // 3. Interactive TLS TOFU prompt resolves via async oneshot without blocking.
        let (tls_tx, mut tls_rx) = oneshot::channel();
        shared
            .read()
            .enqueue_prompt(ActiveRdpPrompt::TlsCertificate {
                session_id: sid,
                info: TlsCertPromptInfo {
                    endpoint: "10.0.0.8:3389".to_string(),
                    fingerprint_sha256: "cd".repeat(32),
                    fingerprint_display: "CD:CD".to_string(),
                    previous_fingerprint_display: None,
                    is_mismatch: false,
                    validation_error: "self-signed".to_string(),
                },
                reply: tls_tx,
            });
        let _ = ui.process_message(RdpUiMsg::ResolveTlsPrompt(TlsTrustDecision::TrustAndSave));
        assert_eq!(
            tls_rx.try_recv().expect("tls decision"),
            TlsTrustDecision::TrustAndSave
        );

        // 4. Known-host revoke and clear all.
        {
            let mut st = shared.write();
            st.config
                .upsert_known_host("h1:3389".to_string(), "11".repeat(32));
            st.config
                .upsert_known_host("h2:3389".to_string(), "22".repeat(32));
        }
        let _ = ui.process_message(RdpUiMsg::RevokeKnownHost("h1:3389".to_string()));
        assert_eq!(shared.read().config.known_hosts.len(), 1);
        let _ = ui.process_message(RdpUiMsg::ClearAllKnownHosts);
        assert_eq!(shared.read().config.known_hosts.len(), 0);
    }

    #[gpui_kit::test]
    fn rdp_form_key_dispatch_supports_shift_tab_modifier_guards_and_masked_copy(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext, Modifiers, Render, px, size};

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

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        ui.process_message(RdpUiMsg::OpenConnectModal);
        ui.draft.host.set_text("rdp.corp.lan");
        ui.draft.password.set_text("TopSecretRdp!");
        ui.draft.password.select_all();

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
        let connect_overlay = OverlayId::new(OVERLAY_RDP_CONNECT);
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
            // Shift+Tab from DraftHost reverse-cycles to DraftName (wrap-around).
            assert_eq!(ui.focused_input, Some(RdpInputFocus::DraftHost));
            let _ = ui.handle_key_down(&make_key("tab", true, false, false), &view, window, cx);
            assert_eq!(ui.focused_input, Some(RdpInputFocus::DraftName));

            // Shift+Tab again moves to DraftPassword.
            let _ = ui.handle_key_down(&make_key("tab", true, false, false), &view, window, cx);
            assert_eq!(ui.focused_input, Some(RdpInputFocus::DraftPassword));

            // Ctrl+Enter / Shift+Enter must NOT submit the connect form.
            let actions =
                ui.handle_key_down(&make_key("enter", false, true, false), &view, window, cx);
            assert!(
                actions
                    .as_deref()
                    .is_some_and(|a| !a.iter().any(|x| matches!(x, HostAction::OpenTab(_))))
            );

            // Ctrl+C / Cmd+C on masked password field must NOT leak password to clipboard!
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
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn rdp_handle_command_routes_per_entry_edit_and_delete(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext, Render, px, size};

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

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut prof = RdpProfile::new("rdp-e2e.corp.lan", 3391);
        prof.name = "E2E Win Box".to_string();
        prof.username = Some("e2euser".to_string());
        prof.domain = Some("E2EDOM".to_string());
        let pid = prof.id.clone();
        shared.write().upsert_profile(prof);

        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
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

        let edit_cmd = CommandId::new(format!("{CMD_EDIT_PROFILE_PREFIX}{pid}"));
        let del_cmd = CommandId::new(format!("{CMD_DELETE_PROFILE_PREFIX}{pid}"));

        let win = cx.open_window(size(px(320.0), px(120.0)), |_, _| EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            // 1. Edit command opens overlay with populated draft fields (not empty).
            let edit_actions = ui.handle_command(&edit_cmd, &view, window, cx);
            assert!(edit_actions.iter().any(|a| matches!(
                a,
                HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_RDP_CONNECT
            )));
            assert_eq!(ui.draft.editing_id.as_deref(), Some(pid.as_str()));
            assert_eq!(ui.draft.name.text(), "E2E Win Box");
            assert_eq!(ui.draft.host.text(), "rdp-e2e.corp.lan");
            assert_eq!(ui.draft.port.text(), "3391");
            assert_eq!(ui.draft.username.text(), "e2euser");
            assert_eq!(ui.draft.domain.text(), "E2EDOM");

            // 2. Delete command removes the profile, clears editing_id, and persists config.
            let del_actions = ui.handle_command(&del_cmd, &view, window, cx);
            assert!(
                del_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
            );
            assert_eq!(shared.read().config.profiles.len(), 0);
            assert!(ui.draft.editing_id.is_none());
        })
        .unwrap();
    }

    #[test]
    fn draft_advanced_controls_drive_gateway_audio_multimon_and_keychain_secret_hygiene() {
        use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mem_store = Arc::new(InMemoryCredentialStore::new());
        let vault =
            RdgCredentialVault::with_store(Arc::clone(&mem_store) as Arc<dyn CredentialStore>);
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared)).with_gateway_vault(vault);

        ui.draft.name.set_text("Corp VDI".to_string());
        ui.draft.host.set_text("vdi.corp.example.com".to_string());
        ui.draft.port.set_text("3389".to_string());

        // Enable PlayLocal audio + DualHorizontal multi-monitor.
        let _ = ui.process_message(RdpUiMsg::SetDraftAudio(RdpAudioMode::PlayLocal));
        let _ = ui.process_message(RdpUiMsg::SetDraftMonitorLayout(1));
        assert_eq!(ui.draft.audio_mode, RdpAudioMode::PlayLocal);
        assert_eq!(
            ui.draft.monitor_layout,
            RdpMonitorLayoutMode::DualHorizontal
        );

        // Enable Drive Redirection — missing path triggers validation error.
        let _ = ui.process_message(RdpUiMsg::ToggleDraftDriveEnabled);
        let _ = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert_eq!(
            ui.draft.validation_error,
            Some(RdpKey::ErrDrivePathRequired.key())
        );
        ui.draft.drive_local_path.set_text("/tmp".to_string());
        ui.draft.drive_share_name.set_text("WorkDir".to_string());

        // Enable RD Gateway with separate credentials — missing host triggers validation error.
        let _ = ui.process_message(RdpUiMsg::ToggleDraftGatewayEnabled);
        let _ = ui.process_message(RdpUiMsg::ToggleDraftGatewaySameCreds);
        let _ = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert_eq!(
            ui.draft.validation_error,
            Some(RdpKey::ErrGatewayHostRequired.key())
        );

        ui.draft
            .gateway_host
            .set_text("rdg.corp.example.com".to_string());
        ui.draft.gateway_port.set_text("443".to_string());
        ui.draft.gateway_username.set_text("gw-alice".to_string());
        ui.draft.gateway_domain.set_text("CORP".to_string());
        ui.draft
            .gateway_password
            .set_text("UltraSecretGwPwd!77".to_string());

        // Debug redacts gateway password & copy blocks masked secret field.
        let dbg = format!("{:?}", ui.draft);
        assert!(!dbg.contains("UltraSecretGwPwd!77"));
        ui.focused_input = Some(RdpInputFocus::DraftGatewayPassword);
        assert_eq!(ui.copy_focused_text(), Some(String::new()));

        // SaveDraft persists profile WITHOUT gateway password in TOML, clears draft buffer,
        // and stores gateway password strictly in the injected CredentialStore.
        let _ = ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert!(ui.draft.validation_error.is_none());
        assert_eq!(ui.draft.gateway_password.text(), "");
        let toml_str = toml::to_string(&shared.read().config.to_toml_value()).expect("toml");
        assert!(!toml_str.contains("UltraSecretGwPwd!77"));
        assert!(toml_str.contains("rdg.corp.example.com"));
        assert!(toml_str.contains("play_local"));
        assert!(toml_str.contains("dual_horizontal"));

        // Verify background keychain store completed cleanly.
        let key = crate::gateway::gateway_credential_key("rdg.corp.example.com", 443, "gw-alice");
        let mut found = None;
        for _ in 0..50 {
            if let Some(secret) = mem_store.peek_sync(&key) {
                found = Some(secret);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            found.as_ref().map(pawsh_ssh::SecretString::expose),
            Some("UltraSecretGwPwd!77")
        );

        // Live mute toggle patches EXTRA_AUDIO_MUTED cleanly.
        let sid = SessionId::new();
        let mute_actions = ui.process_message(RdpUiMsg::PatchLiveExtra {
            session_id: sid,
            base: DesktopLiveSettings::default(),
            key: EXTRA_AUDIO_MUTED,
            value: serde_json::Value::Bool(true),
        });
        let updated = mute_actions.iter().find_map(|a| match a {
            HostAction::UpdateDesktopLiveSettings { settings, .. } => Some(settings),
            _ => None,
        });
        assert!(live_extra_bool(
            updated.expect("live settings"),
            EXTRA_AUDIO_MUTED,
            false
        ));
    }

    #[test]
    fn gateway_launch_secrets_isolated_by_username_skipped_when_bypassed_and_surfaces_keychain_errors()
     {
        use async_trait::async_trait;
        use pawsh_ssh::credentials::{
            CredentialBackendKind, CredentialError, CredentialKey, CredentialReadOptions,
            CredentialStore, InMemoryCredentialStore, SecretString as SshSecretString, VaultStatus,
        };

        struct FailingCredentialStore;

        #[async_trait]
        impl CredentialStore for FailingCredentialStore {
            fn backend_kind(&self) -> CredentialBackendKind {
                CredentialBackendKind::InMemory
            }
            fn backend_name(&self) -> &'static str {
                "failing-test-store"
            }
            async fn probe_status(&self) -> VaultStatus {
                VaultStatus {
                    backend: CredentialBackendKind::InMemory,
                    display_name: "failing-test-store".to_string(),
                    detail: "locked".to_string(),
                    available: false,
                    user_verification_available: false,
                }
            }
            async fn get(
                &self,
                _key: &CredentialKey,
                _opts: &CredentialReadOptions,
            ) -> Result<Option<SshSecretString>, CredentialError> {
                Err(CredentialError::Backend("keychain locked".to_string()))
            }
            async fn store(
                &self,
                _key: &CredentialKey,
                _secret: &SshSecretString,
            ) -> Result<(), CredentialError> {
                Err(CredentialError::Backend(
                    "keychain write denied".to_string(),
                ))
            }
            async fn delete(&self, _key: &CredentialKey) -> Result<(), CredentialError> {
                Ok(())
            }
            async fn has(&self, _key: &CredentialKey) -> Result<bool, CredentialError> {
                Ok(false)
            }
        }

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mem = Arc::new(InMemoryCredentialStore::new());
        let vault = RdgCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared)).with_gateway_vault(vault);

        // 1. Two profiles targeting the same gateway host:port with different usernames isolate secrets.
        for (user, pwd) in [("alice", "AlicePwd!1"), ("bob", "BobPwd!2")] {
            ui.draft.host.set_text("prod.corp.example.com");
            ui.draft.port.set_text("3389");
            ui.draft.via_ssh_host_id = None;
            ui.draft.gateway_enabled = true;
            ui.draft.gateway_use_same_creds = false;
            ui.draft.gateway_bypass_local = true;
            ui.draft.gateway_host.set_text("rdg.corp.example.com");
            ui.draft.gateway_port.set_text("443");
            ui.draft.gateway_username.set_text(user);
            ui.draft.gateway_password.set_text(pwd);
            let _ = ui.process_message(RdpUiMsg::ConnectDraft);
        }

        let key_alice = gateway_launch_secret_key("rdg.corp.example.com", 443, "alice");
        let key_bob = gateway_launch_secret_key("rdg.corp.example.com", 443, "bob");
        {
            let st = shared.read();
            let staged = st.gateway_launch_secrets.lock();
            assert_eq!(staged.len(), 2);
            assert_eq!(
                staged.get(&key_alice).map(SecretString::expose),
                Some("AlicePwd!1")
            );
            assert_eq!(
                staged.get(&key_bob).map(SecretString::expose),
                Some("BobPwd!2")
            );
        }

        // 2. Gateway bypassed for local address MUST NOT stage a gateway launch secret.
        shared.read().gateway_launch_secrets.lock().clear();
        ui.draft.host.set_text("127.0.0.1");
        ui.draft.port.set_text("3389");
        ui.draft.via_ssh_host_id = None;
        ui.draft.gateway_enabled = true;
        ui.draft.gateway_use_same_creds = false;
        ui.draft.gateway_bypass_local = true;
        ui.draft.gateway_host.set_text("rdg.corp.example.com");
        ui.draft.gateway_port.set_text("443");
        ui.draft.gateway_username.set_text("localuser");
        ui.draft.gateway_password.set_text("ShouldNotStageLocal");
        let _ = ui.process_message(RdpUiMsg::ConnectDraft);
        assert!(
            shared.read().gateway_launch_secrets.lock().is_empty(),
            "bypassed local target must not stage gateway secret"
        );

        // 3. Gateway overridden by via_ssh_host_id MUST NOT stage a gateway launch secret.
        ui.draft.host.set_text("prod.corp.example.com");
        ui.draft.via_ssh_host_id = Some("bastion-1".to_string());
        ui.draft.gateway_enabled = true;
        ui.draft.gateway_use_same_creds = false;
        ui.draft.gateway_username.set_text("sshuser");
        ui.draft.gateway_password.set_text("ShouldNotStageViaSsh");
        let _ = ui.process_message(RdpUiMsg::ConnectDraft);
        assert!(
            shared.read().gateway_launch_secrets.lock().is_empty(),
            "via-SSH target must not stage gateway secret"
        );

        // 4. Failing OS Keychain surfaces error state instead of silently swallowing it.
        let failing_vault = RdgCredentialVault::with_store(Arc::new(FailingCredentialStore));
        let mut ui_fail = RdpUiPlugin::new(Arc::clone(&shared)).with_gateway_vault(failing_vault);
        ui_fail.draft.host.set_text("prod.corp.example.com");
        ui_fail.draft.port.set_text("3389");
        ui_fail.draft.gateway_enabled = true;
        ui_fail.draft.gateway_use_same_creds = false;
        ui_fail.draft.gateway_host.set_text("rdg.corp.example.com");
        ui_fail.draft.gateway_port.set_text("443");
        ui_fail.draft.gateway_username.set_text("failuser");
        ui_fail.draft.gateway_password.set_text("SecretToFailSave");
        let _ = ui_fail.process_message(RdpUiMsg::SaveDraft { connect: false });

        let mut surfaced = None;
        for _ in 0..50 {
            if let Some(err) = ui_fail.last_gateway_keychain_error() {
                surfaced = Some(err);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            surfaced
                .as_deref()
                .is_some_and(|e| e.contains("keychain write denied")),
            "expected keychain write failure to surface, got {surfaced:?}"
        );

        // 5. Out-of-order stale completions cannot clear a newer error or repopulate after close.
        let latest_seq = shared
            .read()
            .gateway_keychain_write_seq
            .load(std::sync::atomic::Ordering::Acquire);
        shared
            .read()
            .finish_gateway_keychain_write(latest_seq.saturating_sub(1), None);
        assert!(
            ui_fail
                .last_gateway_keychain_error()
                .as_deref()
                .is_some_and(|e| e.contains("keychain write denied")),
            "stale Ok completion must not clear a newer keychain error"
        );
        let _ = ui_fail.process_message(RdpUiMsg::CloseConnectModal);
        assert!(ui_fail.last_gateway_keychain_error().is_none());
        shared
            .read()
            .finish_gateway_keychain_write(latest_seq, Some("late error".to_string()));
        assert!(
            ui_fail.last_gateway_keychain_error().is_none(),
            "stale error completion after CloseConnectModal must be ignored"
        );
    }

    #[test]
    fn set_field_text_updates_drive_path_and_clears_validation_error() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        ui.draft.validation_error = Some("rdp.error.invalid");

        let actions = ui.process_message(RdpUiMsg::SetFieldText {
            focus: RdpInputFocus::DraftDrivePath,
            text: "/Users/alice/SharedDrive".to_string(),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(ui.draft.drive_local_path.text(), "/Users/alice/SharedDrive");
        assert_eq!(ui.focused_input, Some(RdpInputFocus::DraftDrivePath));
        assert!(ui.draft.validation_error.is_none());
    }

    #[test]
    fn rdp_sub_menus_overview_and_search_anchors_work() {
        use gpui_kit::{px, size};
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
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
            active_settings_tab: Some(TAB_RDP),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(ui.settings_tab_description(TAB_RDP, &view).is_some());
        let subs = ui.settings_sub_sections(TAB_RDP, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["profiles", "security", "display"]);
        assert!(
            ui.render_settings_overview_header(TAB_RDP, &view, &sink)
                .is_some()
        );
        assert!(ui.render_settings_tab(TAB_RDP, &view, &sink).is_some());
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_RDP, id, &view, &sink)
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
