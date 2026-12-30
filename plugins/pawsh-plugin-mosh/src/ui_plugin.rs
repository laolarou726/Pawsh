//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.mosh"`.

use crate::argv::MoshEnvironmentStatus;
use crate::i18n::MoshKey;
use crate::modal::render_mosh_connect_modal;
use crate::model::{MoshPluginConfig, MoshPredictMode, MoshProfile, MoshUdpPortRange};
use crate::plugin::{MoshSharedState, mosh_capabilities};
use crate::prediction::RoamingState;
use crate::settings_tab::render_mosh_settings_tab;
use crate::{
    CMD_CONNECT, CMD_DELETE_PROFILE_PREFIX, CMD_EDIT_PROFILE_PREFIX, CMD_SETTINGS,
    OVERLAY_MOSH_CONNECT, PLUGIN_ID, SCHEME_MOSH, TAB_MOSH,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement, Styled,
    Window, div,
};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, OverlayId, PluginActions, PluginCapabilities,
    SettingsSearchItem, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::{Badge, StatusDot, TextEditOutcome, TextEditState, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormKeyAction, FormKeyDispatch, HostActionSink, IconName, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::sync::Arc;
use uuid::Uuid;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Focusable text input fields inside the Mosh Quick Connect / Profile Editor modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MoshDraftField {
    Name,
    Host,
    Username,
    SshPort,
    UdpRange,
    ServerPath,
    IdentityFile,
    ProxyJump,
    WslDistro,
}

impl MoshDraftField {
    pub const fn element_id(self) -> &'static str {
        match self {
            Self::Name => "mosh-field-name",
            Self::Host => "mosh-field-host",
            Self::Username => "mosh-field-username",
            Self::SshPort => "mosh-field-ssh-port",
            Self::UdpRange => "mosh-field-udp-range",
            Self::ServerPath => "mosh-field-server-path",
            Self::IdentityFile => "mosh-field-identity",
            Self::ProxyJump => "mosh-field-proxy-jump",
            Self::WslDistro => "mosh-field-wsl-distro",
        }
    }

    pub const fn next(self, include_wsl: bool) -> Self {
        match self {
            Self::Name => Self::Host,
            Self::Host => Self::Username,
            Self::Username => Self::SshPort,
            Self::SshPort => Self::UdpRange,
            Self::UdpRange => Self::ServerPath,
            Self::ServerPath => Self::IdentityFile,
            Self::IdentityFile => Self::ProxyJump,
            Self::ProxyJump => {
                if include_wsl {
                    Self::WslDistro
                } else {
                    Self::Name
                }
            }
            Self::WslDistro => Self::Name,
        }
    }

    pub const fn prev(self, include_wsl: bool) -> Self {
        match self {
            Self::Name => {
                if include_wsl {
                    Self::WslDistro
                } else {
                    Self::ProxyJump
                }
            }
            Self::Host => Self::Name,
            Self::Username => Self::Host,
            Self::SshPort => Self::Username,
            Self::UdpRange => Self::SshPort,
            Self::ServerPath => Self::UdpRange,
            Self::IdentityFile => Self::ServerPath,
            Self::ProxyJump => Self::IdentityFile,
            Self::WslDistro => Self::ProxyJump,
        }
    }
}

/// Editable modal form draft for creating/editing/launching a Mosh profile.
#[derive(Clone, Debug)]
pub struct MoshProfileDraft {
    pub editing_id: Option<String>,
    pub name: TextEditState,
    pub host: TextEditState,
    pub username: TextEditState,
    pub ssh_port: TextEditState,
    pub udp_range: TextEditState,
    pub server_path: TextEditState,
    pub predict: MoshPredictMode,
    pub identity_file: TextEditState,
    pub proxy_jump: TextEditState,
    pub use_wsl: bool,
    pub wsl_distro: TextEditState,
    pub favorite: bool,
    pub validation_error: Option<String>,
}

impl Default for MoshProfileDraft {
    fn default() -> Self {
        Self::from_defaults(&MoshPluginConfig::default())
    }
}

impl MoshProfileDraft {
    pub fn from_defaults(cfg: &MoshPluginConfig) -> Self {
        let mut ssh_port = TextEditState::default();
        ssh_port.set_text("22");
        let mut udp_range = TextEditState::default();
        udp_range.set_text(cfg.default_udp_range.to_cli_arg());
        let mut server_path = TextEditState::default();
        if let Some(ref srv) = cfg.default_server_path {
            server_path.set_text(srv.clone());
        }
        let mut wsl_distro = TextEditState::default();
        if let Some(ref d) = cfg.default_wsl_distro {
            wsl_distro.set_text(d.clone());
        }
        Self {
            editing_id: None,
            name: TextEditState::default(),
            host: TextEditState::default(),
            username: TextEditState::default(),
            ssh_port,
            udp_range,
            server_path,
            predict: cfg.default_predict,
            identity_file: TextEditState::default(),
            proxy_jump: TextEditState::default(),
            use_wsl: false,
            wsl_distro,
            favorite: false,
            validation_error: None,
        }
    }

    pub fn from_profile(profile: &MoshProfile) -> Self {
        let mut name = TextEditState::default();
        name.set_text(profile.name.clone());
        let mut host = TextEditState::default();
        host.set_text(profile.host.clone());
        let mut username = TextEditState::default();
        if let Some(ref u) = profile.username {
            username.set_text(u.clone());
        }
        let mut ssh_port = TextEditState::default();
        ssh_port.set_text(profile.ssh_port.to_string());
        let mut udp_range = TextEditState::default();
        udp_range.set_text(profile.udp_port_range.to_cli_arg());
        let mut server_path = TextEditState::default();
        if let Some(ref srv) = profile.server_path {
            server_path.set_text(srv.clone());
        }
        let mut identity_file = TextEditState::default();
        if let Some(ref id) = profile.identity_file {
            identity_file.set_text(id.clone());
        }
        let mut proxy_jump = TextEditState::default();
        if let Some(ref j) = profile.proxy_jump {
            proxy_jump.set_text(j.clone());
        }
        let mut wsl_distro = TextEditState::default();
        if let Some(ref d) = profile.wsl_distro {
            wsl_distro.set_text(d.clone());
        }
        Self {
            editing_id: Some(profile.id.clone()),
            name,
            host,
            username,
            ssh_port,
            udp_range,
            server_path,
            predict: profile.predict,
            identity_file,
            proxy_jump,
            use_wsl: profile.use_wsl,
            wsl_distro,
            favorite: profile.favorite,
            validation_error: None,
        }
    }

    pub fn field_state(&self, field: MoshDraftField) -> &TextEditState {
        match field {
            MoshDraftField::Name => &self.name,
            MoshDraftField::Host => &self.host,
            MoshDraftField::Username => &self.username,
            MoshDraftField::SshPort => &self.ssh_port,
            MoshDraftField::UdpRange => &self.udp_range,
            MoshDraftField::ServerPath => &self.server_path,
            MoshDraftField::IdentityFile => &self.identity_file,
            MoshDraftField::ProxyJump => &self.proxy_jump,
            MoshDraftField::WslDistro => &self.wsl_distro,
        }
    }

    pub fn field_state_mut(&mut self, field: MoshDraftField) -> &mut TextEditState {
        match field {
            MoshDraftField::Name => &mut self.name,
            MoshDraftField::Host => &mut self.host,
            MoshDraftField::Username => &mut self.username,
            MoshDraftField::SshPort => &mut self.ssh_port,
            MoshDraftField::UdpRange => &mut self.udp_range,
            MoshDraftField::ServerPath => &mut self.server_path,
            MoshDraftField::IdentityFile => &mut self.identity_file,
            MoshDraftField::ProxyJump => &mut self.proxy_jump,
            MoshDraftField::WslDistro => &mut self.wsl_distro,
        }
    }

    /// Validates all fields and builds a ready-to-launch [`MoshProfile`].
    pub fn build_profile(&self) -> Result<MoshProfile, String> {
        self.build_profile_with_existing(None)
    }

    pub fn build_profile_with_existing(
        &self,
        existing: Option<&MoshProfile>,
    ) -> Result<MoshProfile, String> {
        let host = self.host.text().trim();
        if host.is_empty() {
            return Err(MoshKey::ErrorHostRequired.key().to_string());
        }
        if host.starts_with('-') || host.chars().any(char::is_whitespace) {
            return Err(MoshKey::ErrorHostInvalid.key().to_string());
        }

        let port_raw = self.ssh_port.text().trim();
        let ssh_port = if port_raw.is_empty() {
            22
        } else {
            let parsed = port_raw
                .parse::<u16>()
                .map_err(|_| MoshKey::ErrorSshPortRange.key().to_string())?;
            if parsed == 0 {
                return Err(MoshKey::ErrorSshPortRange.key().to_string());
            }
            parsed
        };

        let udp_port_range = MoshUdpPortRange::parse(self.udp_range.text())
            .map_err(|_| MoshKey::ErrorUdpRangeInvalid.key().to_string())?;

        let opt_trimmed = |s: &TextEditState| -> Option<String> {
            let t = s.text().trim();
            (!t.is_empty()).then(|| t.to_string())
        };

        let mut profile = MoshProfile {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: self.name.text().trim().to_string(),
            host: host.to_string(),
            username: opt_trimmed(&self.username),
            ssh_port,
            udp_port_range,
            server_path: opt_trimmed(&self.server_path),
            predict: self.predict,
            identity_file: opt_trimmed(&self.identity_file),
            proxy_jump: opt_trimmed(&self.proxy_jump),
            ssh_extra_options: existing.map_or_default(|p| p.ssh_extra_options.clone()),
            use_wsl: self.use_wsl,
            wsl_distro: opt_trimmed(&self.wsl_distro),
            color_tag: existing.and_then(|p| p.color_tag.clone()),
            env_tag: existing.and_then(|p| p.env_tag.clone()),
            favorite: self.favorite,
        };
        if profile.name.is_empty() {
            profile.name = profile.display_address();
        }
        Ok(profile)
    }
}

/// Plugin-private UI mutation messages routed via [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoshUiMsg {
    OpenModal,
    OpenEditModal(String),
    CloseModal,
    ResetDraft,
    EditProfile(String),
    DeleteProfile(String),
    ToggleFavorite(String),
    FocusField(MoshDraftField),
    SetFieldText {
        field: MoshDraftField,
        text: String,
    },
    SetFieldSelection {
        field: MoshDraftField,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetDraftPredict(MoshPredictMode),
    ToggleDraftUseWsl,
    ConnectDraft,
    SaveDraft {
        connect: bool,
    },
    RefreshEnvironment,
    SetDefaultPredict(MoshPredictMode),
    ToggleWslFallback,
    SetAdaptiveThresholdMs(u32),
    SetUnderlineThresholdMs(u32),
}

/// Foreground GPUI modal state for `pawsh.mosh`.
#[derive(Clone, Debug, Default)]
pub struct MoshUiState {
    pub draft: MoshProfileDraft,
    pub focused_field: Option<MoshDraftField>,
}

/// GPUI 0.3 [`UiPlugin`] companion to [`crate::MoshPlugin`].
pub struct MoshUiPlugin {
    shared: Arc<RwLock<MoshSharedState>>,
    ui_state: MoshUiState,
}

impl MoshUiPlugin {
    pub fn new(shared: Arc<RwLock<MoshSharedState>>) -> Self {
        let draft = MoshProfileDraft::from_defaults(&shared.read().config);
        Self {
            shared,
            ui_state: MoshUiState {
                draft,
                focused_field: Some(MoshDraftField::Host),
            },
        }
    }

    pub fn ui_state(&self) -> &MoshUiState {
        &self.ui_state
    }

    fn config_and_env(&self) -> (MoshPluginConfig, MoshEnvironmentStatus) {
        {
            let st = self.shared.read();
            if st.environment_probed {
                return (st.config.clone(), st.environment.clone());
            }
        }
        let mut st = self.shared.write();
        st.ensure_environment_probed();
        (st.config.clone(), st.environment.clone())
    }

    /// Pure message processor callable from both GPUI `handle_message` and headless unit tests.
    pub fn process_message(&mut self, msg: MoshUiMsg) -> Vec<HostAction> {
        match msg {
            MoshUiMsg::OpenModal => {
                let cfg = {
                    let mut st = self.shared.write();
                    st.refresh_environment();
                    st.config.clone()
                };
                self.ui_state.draft = MoshProfileDraft::from_defaults(&cfg);
                self.ui_state.focused_field = Some(MoshDraftField::Host);
                vec![
                    ACTIONS.open_overlay(OVERLAY_MOSH_CONNECT),
                    HostAction::NotifyPluginUi,
                ]
            }
            MoshUiMsg::OpenEditModal(id) => {
                let found = {
                    let mut st = self.shared.write();
                    st.refresh_environment();
                    st.config.profiles.iter().find(|p| p.id == id).cloned()
                };
                if let Some(profile) = found {
                    self.ui_state.draft = MoshProfileDraft::from_profile(&profile);
                    self.ui_state.focused_field = Some(MoshDraftField::Host);
                    vec![
                        ACTIONS.open_overlay(OVERLAY_MOSH_CONNECT),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    self.process_message(MoshUiMsg::OpenModal)
                }
            }
            MoshUiMsg::CloseModal => {
                self.ui_state.focused_field = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            MoshUiMsg::ResetDraft => {
                let cfg = self.shared.read().config.clone();
                self.ui_state.draft = MoshProfileDraft::from_defaults(&cfg);
                self.ui_state.focused_field = Some(MoshDraftField::Host);
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::EditProfile(id) => {
                let profile = self
                    .shared
                    .read()
                    .config
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .cloned();
                if let Some(profile) = profile {
                    self.ui_state.draft = MoshProfileDraft::from_profile(&profile);
                    self.ui_state.focused_field = Some(MoshDraftField::Host);
                }
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::DeleteProfile(id) => {
                let removed = self.shared.write().delete_profile(&id);
                if self.ui_state.draft.editing_id.as_deref() == Some(id.as_str()) {
                    let cfg = self.shared.read().config.clone();
                    self.ui_state.draft = MoshProfileDraft::from_defaults(&cfg);
                }
                if removed {
                    ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            MoshUiMsg::ToggleFavorite(id) => {
                if self.shared.write().toggle_favorite(&id) {
                    ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
                } else {
                    Vec::new()
                }
            }
            MoshUiMsg::FocusField(field) => {
                self.ui_state.focused_field = Some(field);
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::SetFieldText { field, text } => {
                self.ui_state.draft.field_state_mut(field).set_text(text);
                self.ui_state.focused_field = Some(field);
                self.ui_state.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::SetFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                self.ui_state
                    .draft
                    .field_state_mut(field)
                    .set_selection(anchor, cursor);
                self.ui_state.focused_field = Some(field);
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::SetDraftPredict(mode) => {
                self.ui_state.draft.predict = mode;
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::ToggleDraftUseWsl => {
                self.ui_state.draft.use_wsl = !self.ui_state.draft.use_wsl;
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::ConnectDraft => {
                let existing = self.ui_state.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .profiles
                        .iter()
                        .find(|p| p.id == id)
                        .cloned()
                });
                match self
                    .ui_state
                    .draft
                    .build_profile_with_existing(existing.as_ref())
                {
                    Ok(profile) => {
                        self.ui_state.draft.validation_error = None;
                        self.ui_state.focused_field = None;
                        vec![
                            HostAction::CloseOverlay,
                            HostAction::CloseSettings,
                            HostAction::OpenTab(profile.to_session_target()),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        self.ui_state.draft.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            MoshUiMsg::SaveDraft { connect } => {
                let existing = self.ui_state.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .profiles
                        .iter()
                        .find(|p| p.id == id)
                        .cloned()
                });
                match self
                    .ui_state
                    .draft
                    .build_profile_with_existing(existing.as_ref())
                {
                    Ok(profile) => {
                        let target = profile.to_session_target();
                        let saved_id = profile.id.clone();
                        self.shared.write().upsert_profile(profile);
                        let mut actions =
                            vec![ACTIONS.save_config(self.shared.read().config.to_toml())];
                        if connect {
                            let cfg = self.shared.read().config.clone();
                            self.ui_state.draft = MoshProfileDraft::from_defaults(&cfg);
                            self.ui_state.focused_field = None;
                            actions.push(HostAction::CloseOverlay);
                            actions.push(HostAction::CloseSettings);
                            actions.push(HostAction::OpenTab(target));
                        } else {
                            self.ui_state.draft.editing_id = Some(saved_id);
                            self.ui_state.draft.validation_error = None;
                        }
                        actions.push(HostAction::NotifyPluginUi);
                        actions
                    }
                    Err(err) => {
                        self.ui_state.draft.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            MoshUiMsg::RefreshEnvironment => {
                self.shared.write().refresh_environment();
                vec![HostAction::NotifyPluginUi]
            }
            MoshUiMsg::SetDefaultPredict(mode) => {
                {
                    let mut st = self.shared.write();
                    st.config.default_predict = mode;
                    st.bump_revision();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
            }
            MoshUiMsg::ToggleWslFallback => {
                {
                    let mut st = self.shared.write();
                    st.config.use_wsl_fallback = !st.config.use_wsl_fallback;
                    st.bump_revision();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
            }
            MoshUiMsg::SetAdaptiveThresholdMs(ms) => {
                {
                    let mut st = self.shared.write();
                    st.config.adaptive_prediction_threshold_ms = ms;
                    st.config.normalize();
                    st.bump_revision();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
            }
            MoshUiMsg::SetUnderlineThresholdMs(ms) => {
                {
                    let mut st = self.shared.write();
                    st.config.adaptive_underline_threshold_ms = ms;
                    st.config.normalize();
                    st.bump_revision();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
            }
        }
    }
}

impl UiPlugin for MoshUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        mosh_capabilities()
    }

    fn priority(&self) -> i32 {
        115
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.map(OverlayId::as_str) == Some(OVERLAY_MOSH_CONNECT)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<MoshUiMsg>() else {
            return Vec::new();
        };
        self.process_message(*msg)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_CONNECT => self.process_message(MoshUiMsg::OpenModal),
            CMD_SETTINGS => {
                self.shared.write().ensure_environment_probed();
                vec![HostAction::open_settings_tab(TAB_MOSH)]
            }
            other => {
                if let Some(id) = other.strip_prefix(CMD_EDIT_PROFILE_PREFIX) {
                    self.process_message(MoshUiMsg::OpenEditModal(id.to_string()))
                } else if let Some(id) = other.strip_prefix(CMD_DELETE_PROFILE_PREFIX) {
                    self.process_message(MoshUiMsg::DeleteProfile(id.to_string()))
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
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MOSH_CONNECT) {
            return None;
        }
        let edit = self
            .ui_state
            .focused_field
            .map(|field| self.ui_state.draft.field_state_mut(field));
        match FormKeyDispatch::dispatch_keystroke(keystroke, edit, false, cx) {
            FormKeyAction::Dismiss => Some(self.process_message(MoshUiMsg::CloseModal)),
            FormKeyAction::Submit => Some(self.process_message(MoshUiMsg::ConnectDraft)),
            FormKeyAction::FocusNext => {
                let current = self.ui_state.focused_field.unwrap_or(MoshDraftField::Host);
                self.ui_state.focused_field = Some(current.next(self.ui_state.draft.use_wsl));
                Some(vec![HostAction::NotifyPluginUi])
            }
            FormKeyAction::FocusPrev => {
                let current = self.ui_state.focused_field.unwrap_or(MoshDraftField::Host);
                self.ui_state.focused_field = Some(current.prev(self.ui_state.draft.use_wsl));
                Some(vec![HostAction::NotifyPluginUi])
            }
            FormKeyAction::Edited(
                TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged,
            ) => {
                self.ui_state.draft.validation_error = None;
                Some(vec![HostAction::NotifyPluginUi])
            }
            FormKeyAction::Edited(TextEditOutcome::Ignored) | FormKeyAction::Consumed => {
                Some(Vec::new())
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MOSH_CONNECT) {
            return None;
        }
        let field = self.ui_state.focused_field?;
        Some(FormKeyDispatch::handle_copy(
            self.ui_state.draft.field_state(field),
            false,
        ))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MOSH_CONNECT) {
            return None;
        }
        let field = self.ui_state.focused_field?;
        if FormKeyDispatch::handle_paste(self.ui_state.draft.field_state_mut(field), text) {
            self.ui_state.draft.validation_error = None;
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
        if overlay_id.as_str() != OVERLAY_MOSH_CONNECT {
            return None;
        }
        let (config, env) = self.config_and_env();
        Some(render_mosh_connect_modal(
            &config,
            &env,
            &self.ui_state,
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
        if align != StatusAlign::Left {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SCHEME_MOSH {
            return Vec::new();
        }

        let metrics = self
            .shared
            .read()
            .session_telemetry
            .get(&session.id)
            .copied()
            .unwrap_or_default();

        let theme = view.theme;
        let ct = &theme.components;
        let motion = view.effective_motion();

        let (tone, pulsing, text_color, bg_tint) = match metrics.roaming_state {
            RoamingState::Connected => (Tone::Success, false, theme.text, theme.control_bg),
            RoamingState::Roaming | RoamingState::Reconnecting => {
                (Tone::Warning, true, theme.warning, theme.warning_tint())
            }
            RoamingState::Disconnected | RoamingState::Unavailable => {
                (Tone::Danger, false, theme.danger, theme.control_bg)
            }
        };

        let state_label = view.i18n.msg(metrics.roaming_state.message_key());
        let pill_text = if let Some(rtt) = metrics.rtt_ms {
            view.fmt(MoshKey::status_badge_rtt(&state_label, rtt))
        } else {
            view.fmt(MoshKey::status_badge_no_rtt(&state_label))
        };

        let mut pill = div()
            .id("mosh-status-health-pill")
            .h(ui_rem(view.chrome_metrics().status_segment_h))
            .px(ui_rem(7.0))
            .rounded(ui_rem(ct.radius_sm))
            .bg(bg_tint)
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(5.0))
            .whitespace_nowrap()
            .text_size(ui_rem(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(text_color)
            .child(
                StatusDot::from_tone(tone, ct)
                    .size(6.0)
                    .pulsing("mosh-status-roaming-dot", pulsing)
                    .motion(motion),
            )
            .child(pill_text);

        if metrics.pending_predictions > 0 {
            pill = pill.child(
                Badge::new(
                    view.fmt(MoshKey::status_pending(metrics.pending_predictions)),
                    ct,
                )
                .tone(Tone::Accent),
            );
        }

        vec![pill.into_any_element()]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_MOSH.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: MoshKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Wifi.asset_path().to_string()),
            priority: 46,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_MOSH, MoshKey::SettingsSecEnvironment.key())
                .with_keywords(["mosh", "udp", "roaming", "wsl"]),
            SettingsSearchItem::new(TAB_MOSH, MoshKey::SettingsDefaultPredictTitle.key())
                .with_section(MoshKey::SettingsSecDefaults.key())
                .with_keywords([
                    MoshKey::SettingsWslFallbackTitle.key(),
                    MoshKey::SettingsAdaptiveMsTitle.key(),
                    MoshKey::SettingsUnderlineMsTitle.key(),
                    "predictive echo",
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MOSH {
            return None;
        }
        let (config, env) = self.config_and_env();
        Some(render_mosh_settings_tab(&config, &env, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_plugin_draft_validation_and_profile_crud_lifecycle() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let mut ui = MoshUiPlugin::new(Arc::clone(&shared));

        // Empty host fails validation cleanly
        ui.process_message(MoshUiMsg::ConnectDraft);
        assert_eq!(
            ui.ui_state().draft.validation_error.as_deref(),
            Some("mosh.error.host_required")
        );

        // Fill valid host and save + connect
        ui.ui_state.draft.name.set_text("Edge Box");
        ui.ui_state.draft.host.set_text("edge.example.com");
        ui.ui_state.draft.username.set_text("ops");
        ui.ui_state.draft.ssh_port.set_text("2222");
        ui.ui_state.draft.udp_range.set_text("60100:60150");
        ui.process_message(MoshUiMsg::SetDraftPredict(MoshPredictMode::Always));

        let actions = ui.process_message(MoshUiMsg::SaveDraft { connect: true });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::OpenTab(t) if t.transport_id == SCHEME_MOSH))
        );
        assert_eq!(shared.read().config.profiles.len(), 1);
        let saved_id = shared.read().config.profiles[0].id.clone();

        // Favorite toggle & edit & delete
        ui.process_message(MoshUiMsg::ToggleFavorite(saved_id.clone()));
        assert!(shared.read().config.profiles[0].favorite);

        ui.process_message(MoshUiMsg::EditProfile(saved_id.clone()));
        assert_eq!(
            ui.ui_state().draft.editing_id.as_deref(),
            Some(saved_id.as_str())
        );

        ui.process_message(MoshUiMsg::DeleteProfile(saved_id));
        assert_eq!(shared.read().config.profiles, Vec::new());

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_MOSH);
        assert_eq!(tabs[0].label, MoshKey::SettingsTabLabel.key());
        assert_eq!(ui.subscribed_events(), HookFlags::empty());

        let reg = pawsh_core::I18nRegistry::with_locale(pawsh_core::Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        assert_eq!(
            pawsh_ui::I18nUiExt::resolve_settings_tab_label(reg.snapshot().as_ref(), &tabs[0])
                .as_str(),
            "Mosh"
        );
    }

    #[test]
    fn mosh_edit_delete_commands_preserve_metadata_and_reset_draft() {
        use crate::quick_connect::MoshQuickConnectProvider;
        use pawsh_plugin_api::QuickConnectProvider;

        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let mut prof = MoshProfile::new("mosh-prod.example.com");
        prof.name = "Prod Mosh".to_string();
        prof.username = Some("ops".to_string());
        prof.ssh_port = 2222;
        prof.favorite = true;
        prof.color_tag = Some("#8B5CF6".to_string());
        prof.env_tag = Some("prod".to_string());
        prof.ssh_extra_options = vec!["-o".to_string(), "StrictHostKeyChecking=yes".to_string()];
        let pid = prof.id.clone();
        {
            let mut st = shared.write();
            st.active = true;
            st.upsert_profile(prof);
        }

        let qc = MoshQuickConnectProvider::new(Arc::clone(&shared));
        let direct = qc
            .parse_direct_target("mosh://alice@10.0.0.4:2222")
            .expect("direct mosh");
        assert!(direct.edit_command.is_none());
        assert!(direct.delete_command.is_none());

        let entries = qc.search_entries("");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].edit_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_EDIT_PROFILE_PREFIX}{pid}").as_str())
        );
        assert_eq!(
            entries[0].delete_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_DELETE_PROFILE_PREFIX}{pid}").as_str())
        );

        let mut ui = MoshUiPlugin::new(Arc::clone(&shared));
        let open_actions = ui.process_message(MoshUiMsg::OpenEditModal(pid.clone()));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_MOSH_CONNECT
        )));
        assert_eq!(
            ui.ui_state().draft.editing_id.as_deref(),
            Some(pid.as_str())
        );
        assert_eq!(ui.ui_state().draft.name.text(), "Prod Mosh");
        assert_eq!(ui.ui_state().draft.host.text(), "mosh-prod.example.com");
        assert_eq!(ui.ui_state().draft.ssh_port.text(), "2222");

        ui.ui_state.draft.name.set_text("Prod Mosh v2".to_string());
        let _ = ui.process_message(MoshUiMsg::SaveDraft { connect: false });
        let _ = ui.process_message(MoshUiMsg::SaveDraft { connect: false });
        assert_eq!(shared.read().config.profiles.len(), 1);
        let updated = shared.read().config.profiles[0].clone();
        assert_eq!(updated.id, pid);
        assert_eq!(updated.name, "Prod Mosh v2");
        assert!(updated.favorite);
        assert_eq!(updated.color_tag.as_deref(), Some("#8B5CF6"));
        assert_eq!(updated.env_tag.as_deref(), Some("prod"));
        assert_eq!(
            updated.ssh_extra_options,
            vec!["-o".to_string(), "StrictHostKeyChecking=yes".to_string()]
        );

        let del_actions = ui.process_message(MoshUiMsg::DeleteProfile(pid));
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().config.profiles.len(), 0);
        assert!(ui.ui_state().draft.editing_id.is_none());
    }

    #[gpui_kit::test]
    fn mosh_form_key_dispatch_handles_shift_tab_modifier_guards_copy_and_paste(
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

        let make_key = |key: &str, shift: bool, control: bool| Keystroke {
            modifiers: Modifiers {
                shift,
                control,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        };

        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let mut ui = MoshUiPlugin::new(shared);
        ui.process_message(MoshUiMsg::OpenModal);
        ui.ui_state.draft.host.set_text("mosh.example.com");
        ui.ui_state.draft.host.select_all();

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
        let mosh_overlay = OverlayId::new(OVERLAY_MOSH_CONNECT);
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
            active_overlay: Some(&mosh_overlay),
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

        assert_eq!(ui.handle_copy(&view), Some("mosh.example.com".to_string()));
        assert!(ui.handle_paste("edge.lan\n", &view).is_some());
        assert_eq!(ui.ui_state.draft.host.text(), "edge.lan");

        let win = cx.open_window(size(px(320.0), px(120.0)), |_, _| EmptyView);
        cx.update_window(win.into(), |_, window, cx| {
            // Ctrl+Enter must NOT submit.
            let actions = ui.handle_key_down(&make_key("enter", false, true), &view, window, cx);
            assert!(
                actions
                    .as_deref()
                    .is_some_and(|a| !a.iter().any(|x| matches!(x, HostAction::OpenTab(_))))
            );

            // Shift+Tab cycles backward from Host -> Name.
            assert_eq!(ui.ui_state.focused_field, Some(MoshDraftField::Host));
            let _ = ui.handle_key_down(&make_key("tab", true, false), &view, window, cx);
            assert_eq!(ui.ui_state.focused_field, Some(MoshDraftField::Name));
        })
        .unwrap();
    }

    #[test]
    fn set_field_text_updates_identity_file_and_clears_validation_error() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let mut ui = MoshUiPlugin::new(shared);
        ui.ui_state.draft.validation_error = Some("mosh.error.host_required".to_string());

        let actions = ui.process_message(MoshUiMsg::SetFieldText {
            field: MoshDraftField::IdentityFile,
            text: "/home/ops/.ssh/id_mosh".to_string(),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(
            ui.ui_state.draft.identity_file.text(),
            "/home/ops/.ssh/id_mosh"
        );
        assert_eq!(
            ui.ui_state.focused_field,
            Some(MoshDraftField::IdentityFile)
        );
        assert!(ui.ui_state.draft.validation_error.is_none());
    }
}
