//! GPUI 0.3 [`UiPlugin`] companion to [`crate::MuxPlugin`] providing the bilingual status bar
//! badge, Multiplexer Control Panel modal (`OverlayId("pawsh.mux.panel")`), and Settings tab.

use crate::daemon::MuxEndpoint;
use crate::i18n::MuxKey;
use crate::panel::{render_mux_panel_modal, render_mux_settings_tab};
use crate::plugin::{MuxSharedState, mux_capabilities};
use crate::transport::{
    CONTROL_MUX_DETACH, MuxMode, PawshMuxTarget, TmuxCcTarget, is_valid_session_name,
};
use crate::{
    CMD_ATTACH_TMUX_CC, CMD_DETACH, CMD_OPEN_PANEL, OVERLAY_MUX_PANEL, PLUGIN_ID, SCHEME_MUX,
    SCHEME_TMUX_CC, TAB_MUX,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId, TransportControl};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, OverlayId, PluginActions, PluginCapabilities,
    SettingsSearchItem, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::{StatusDot, TextEditOutcome, TextEditState, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormKeyAction, FormKeyDispatch, HostActionSink, IconName, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

const TMUX_DRAFT_FIELDS: &[MuxDraftField] = &[MuxDraftField::SessionName, MuxDraftField::SshHost];
const MUX_DRAFT_FIELDS: &[MuxDraftField] = &[MuxDraftField::SessionName, MuxDraftField::Endpoint];

/// Focusable text input fields inside the Multiplexer Control Panel modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MuxDraftField {
    SessionName,
    SshHost,
    Endpoint,
}

impl MuxDraftField {
    pub const fn element_id(self) -> &'static str {
        match self {
            Self::SessionName => "mux-field-session",
            Self::SshHost => "mux-field-ssh-host",
            Self::Endpoint => "mux-field-endpoint",
        }
    }

    pub const fn next(self, mode: MuxMode) -> Self {
        match (self, mode) {
            (Self::SessionName, MuxMode::TmuxCc) => Self::SshHost,
            (Self::SessionName, MuxMode::PawshMux) => Self::Endpoint,
            (Self::SshHost | Self::Endpoint, _) => Self::SessionName,
        }
    }
}

/// Editable form state inside the Multiplexer Control Panel.
#[derive(Clone, Debug)]
pub struct MuxPanelDraft {
    pub mode: MuxMode,
    pub session_name: TextEditState,
    pub ssh_host: TextEditState,
    pub endpoint: TextEditState,
    pub validation_error: Option<String>,
}

impl Default for MuxPanelDraft {
    fn default() -> Self {
        let mut session_name = TextEditState::default();
        session_name.set_text("main");
        Self {
            mode: MuxMode::TmuxCc,
            session_name,
            ssh_host: TextEditState::default(),
            endpoint: TextEditState::default(),
            validation_error: None,
        }
    }
}

impl MuxPanelDraft {
    pub fn field_state(&self, field: MuxDraftField) -> &TextEditState {
        match field {
            MuxDraftField::SessionName => &self.session_name,
            MuxDraftField::SshHost => &self.ssh_host,
            MuxDraftField::Endpoint => &self.endpoint,
        }
    }

    pub fn field_state_mut(&mut self, field: MuxDraftField) -> &mut TextEditState {
        match field {
            MuxDraftField::SessionName => &mut self.session_name,
            MuxDraftField::SshHost => &mut self.ssh_host,
            MuxDraftField::Endpoint => &mut self.endpoint,
        }
    }

    /// Validates draft fields and builds a ready-to-open [`pawsh_core::SessionTarget`].
    pub fn build_target(&self) -> Result<pawsh_core::SessionTarget, String> {
        let session = self.session_name.text().trim();
        if session.is_empty() {
            return Err(MuxKey::PanelErrorSessionRequired.key().to_string());
        }
        if !is_valid_session_name(session) {
            return Err(MuxKey::PanelErrorSessionInvalid.key().to_string());
        }
        match self.mode {
            MuxMode::TmuxCc => {
                let ssh_raw = self.ssh_host.text().trim();
                let target = TmuxCcTarget {
                    session_name: session.to_string(),
                    ssh_host: (!ssh_raw.is_empty()).then(|| ssh_raw.to_string()),
                    ssh_port: None,
                    create_if_missing: true,
                };
                Ok(target.to_session_target())
            }
            MuxMode::PawshMux => {
                let ep_raw = self.endpoint.text().trim();
                let endpoint = if ep_raw.is_empty() {
                    None
                } else if let Ok(addr) = ep_raw.parse::<SocketAddr>() {
                    Some(MuxEndpoint::Loopback {
                        addr,
                        token: String::new(),
                    })
                } else {
                    #[cfg(unix)]
                    {
                        Some(MuxEndpoint::Unix {
                            path: std::path::PathBuf::from(ep_raw),
                        })
                    }
                    #[cfg(not(unix))]
                    {
                        None
                    }
                };
                let target = PawshMuxTarget {
                    session_name: session.to_string(),
                    endpoint,
                    program: None,
                    args: Vec::new(),
                    cwd: None,
                    replay_scrollback: true,
                };
                Ok(target.to_session_target())
            }
        }
    }
}

/// Plugin-private UI messages routed via [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MuxUiMsg {
    OpenPanel(Option<MuxMode>),
    ClosePanel,
    SetMode(MuxMode),
    FocusField(MuxDraftField),
    SetFieldText {
        field: MuxDraftField,
        text: String,
    },
    SetFieldSelection {
        field: MuxDraftField,
        anchor: Option<usize>,
        cursor: usize,
    },
    AttachDraft,
    DetachActive,
    ToggleNativeLayoutSync,
}

/// Foreground GPUI modal state for `pawsh.mux`.
#[derive(Clone, Debug, Default)]
pub struct MuxUiState {
    pub draft: MuxPanelDraft,
    pub focused_field: Option<MuxDraftField>,
    pub last_active_session: Option<SessionId>,
}

/// GPUI 0.3 [`UiPlugin`] companion for `"pawsh.mux"`.
pub struct MuxUiPlugin {
    shared: Arc<RwLock<MuxSharedState>>,
    ui_state: MuxUiState,
}

impl MuxUiPlugin {
    pub fn new(shared: Arc<RwLock<MuxSharedState>>) -> Self {
        Self {
            shared,
            ui_state: MuxUiState {
                draft: MuxPanelDraft::default(),
                focused_field: Some(MuxDraftField::SessionName),
                last_active_session: None,
            },
        }
    }

    pub fn ui_state(&self) -> &MuxUiState {
        &self.ui_state
    }

    /// Headless-testable message processor.
    pub fn process_message(&mut self, msg: MuxUiMsg) -> Vec<HostAction> {
        match msg {
            MuxUiMsg::OpenPanel(mode) => {
                if let Some(m) = mode {
                    self.ui_state.draft.mode = m;
                }
                self.ui_state.draft.validation_error = None;
                self.ui_state.focused_field = Some(MuxDraftField::SessionName);
                vec![
                    ACTIONS.open_overlay(OVERLAY_MUX_PANEL),
                    HostAction::NotifyPluginUi,
                ]
            }
            MuxUiMsg::ClosePanel => {
                self.ui_state.focused_field = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            MuxUiMsg::SetMode(mode) => {
                self.ui_state.draft.mode = mode;
                self.ui_state.draft.validation_error = None;
                self.ui_state.focused_field = Some(MuxDraftField::SessionName);
                vec![HostAction::NotifyPluginUi]
            }
            MuxUiMsg::FocusField(field) => {
                self.ui_state.focused_field = Some(field);
                vec![HostAction::NotifyPluginUi]
            }
            MuxUiMsg::SetFieldText { field, text } => {
                self.ui_state.draft.field_state_mut(field).set_text(text);
                self.ui_state.focused_field = Some(field);
                self.ui_state.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            MuxUiMsg::SetFieldSelection {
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
            MuxUiMsg::AttachDraft => match self.ui_state.draft.build_target() {
                Ok(target) => {
                    self.ui_state.draft.validation_error = None;
                    self.ui_state.focused_field = None;
                    vec![
                        HostAction::CloseOverlay,
                        HostAction::OpenTab(target),
                        HostAction::NotifyPluginUi,
                    ]
                }
                Err(err) => {
                    self.ui_state.draft.validation_error = Some(err);
                    vec![HostAction::NotifyPluginUi]
                }
            },
            MuxUiMsg::DetachActive => {
                let target_sid = self
                    .ui_state
                    .last_active_session
                    .or_else(|| self.shared.read().active_sessions.keys().next().copied());
                if let Some(session_id) = target_sid {
                    vec![
                        HostAction::SendTransportControl {
                            session_id,
                            control: TransportControl::new(CONTROL_MUX_DETACH, ()),
                        },
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    Vec::new()
                }
            }
            MuxUiMsg::ToggleNativeLayoutSync => {
                {
                    let mut st = self.shared.write();
                    st.config.native_layout_sync = !st.config.native_layout_sync;
                    st.bump_revision();
                }
                ACTIONS.save_config_and_notify(self.shared.read().config.to_toml())
            }
        }
    }
}

impl UiPlugin for MuxUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        mux_capabilities()
    }

    fn priority(&self) -> i32 {
        118
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.map(OverlayId::as_str) == Some(OVERLAY_MUX_PANEL)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<MuxUiMsg>() else {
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
        if let Some(sess) = view.active_session
            && (sess.target.transport_id == SCHEME_TMUX_CC
                || sess.target.transport_id == SCHEME_MUX)
        {
            self.ui_state.last_active_session = Some(sess.id);
        }
        match command_id.as_str() {
            CMD_OPEN_PANEL => self.process_message(MuxUiMsg::OpenPanel(None)),
            CMD_ATTACH_TMUX_CC => self.process_message(MuxUiMsg::OpenPanel(Some(MuxMode::TmuxCc))),
            CMD_DETACH => self.process_message(MuxUiMsg::DetachActive),
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MUX_PANEL) {
            return None;
        }
        let mode = self.ui_state.draft.mode;
        let fields = match mode {
            MuxMode::TmuxCc => TMUX_DRAFT_FIELDS,
            MuxMode::PawshMux => MUX_DRAFT_FIELDS,
        };
        let edit = self
            .ui_state
            .focused_field
            .map(|field| self.ui_state.draft.field_state_mut(field));
        match FormKeyDispatch::dispatch_keystroke(keystroke, edit, false, cx) {
            FormKeyAction::Dismiss => Some(self.process_message(MuxUiMsg::ClosePanel)),
            FormKeyAction::Submit => Some(self.process_message(MuxUiMsg::AttachDraft)),
            FormKeyAction::FocusNext => {
                self.ui_state.focused_field =
                    FormKeyDispatch::cycle_focus(fields, self.ui_state.focused_field, false);
                Some(vec![HostAction::NotifyPluginUi])
            }
            FormKeyAction::FocusPrev => {
                self.ui_state.focused_field =
                    FormKeyDispatch::cycle_focus(fields, self.ui_state.focused_field, true);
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
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MUX_PANEL) {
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
        if view.active_overlay.map(OverlayId::as_str) != Some(OVERLAY_MUX_PANEL) {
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
        if overlay_id.as_str() != OVERLAY_MUX_PANEL {
            return None;
        }
        let active: Vec<_> = self
            .shared
            .read()
            .active_sessions
            .values()
            .cloned()
            .collect();
        Some(render_mux_panel_modal(&active, &self.ui_state, view, sink))
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Left {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        let is_tmux = session.target.transport_id == SCHEME_TMUX_CC;
        let is_mux = session.target.transport_id == SCHEME_MUX;
        if !is_tmux && !is_mux {
            return Vec::new();
        }

        let maybe_info = self.shared.read().active_sessions.get(&session.id).cloned();

        let label = match &maybe_info {
            Some(info) if info.mode == MuxMode::TmuxCc => view.fmt(MuxKey::status_tmux_badge(
                &info.mux_session_name,
                info.window_count,
                info.pane_count,
            )),
            Some(info) => view.fmt(MuxKey::status_mux_badge(
                &info.mux_session_name,
                info.attached_clients,
            )),
            None if is_tmux => view.fmt(MuxKey::status_tmux_badge_short(&session.target.label)),
            None => view.fmt(MuxKey::status_mux_badge_short(&session.target.label)),
        };

        let theme = view.theme;
        let ct = &theme.components;
        let motion = view.effective_motion();
        let paused = maybe_info.as_ref().is_some_and(|i| i.paused);
        let tone = if paused { Tone::Warning } else { Tone::Accent };
        let click_sink = Rc::clone(sink);

        let display_label = if paused {
            format!("{label} · {}", view.msg(MuxKey::StatusPaused))
        } else {
            label.to_string()
        };

        let mut pill = div()
            .id("mux-status-badge")
            .h(ui_rem(view.chrome_metrics().status_segment_h))
            .px(ui_rem(7.0))
            .rounded(ui_rem(ct.radius_sm))
            .bg(theme.control_bg)
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(5.0))
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(ui_rem(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if paused {
                ct.tone_colors(Tone::Warning).1
            } else {
                theme.text
            })
            .on_click(move |_ev, window, cx| {
                click_sink(ACTIONS.message(MuxUiMsg::OpenPanel(None)), window, cx);
            });

        if paused {
            pill = pill.child(
                StatusDot::from_tone(tone, ct)
                    .size(6.0)
                    .pulsing("mux-status-dot", true)
                    .motion(motion),
            );
        }
        pill = pill.child(display_label);

        vec![pill.into_any_element()]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_MUX.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: MuxKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::LayoutGrid.asset_path().to_string()),
            priority: 47,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_MUX, MuxKey::SettingsTmuxBinaryTitle.key())
                .with_section(MuxKey::SettingsSecTmux.key())
                .with_keywords([
                    MuxKey::SettingsSyncLayoutTitle.key(),
                    MuxKey::SettingsScrollbackTitle.key(),
                    "tmux",
                    "zellij",
                    "screen",
                    "multiplexer",
                ]),
            SettingsSearchItem::new(TAB_MUX, MuxKey::SettingsSecDaemon.key())
                .with_keywords([MuxKey::SettingsSavedProfiles.key(), "session daemon"]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MUX {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        Some(render_mux_settings_tab(&cfg, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn mux_ui_draft_validates_and_opens_tmux_cc_and_mux_tabs() {
        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let mut ui = MuxUiPlugin::new(shared);

        // Empty session name rejected
        ui.ui_state.draft.session_name.set_text("");
        let _ = ui.process_message(MuxUiMsg::AttachDraft);
        assert_eq!(
            ui.ui_state().draft.validation_error.as_deref(),
            Some("mux.panel.error_session_required")
        );

        // Valid tmux -CC attach emits OpenTab(tmux-cc)
        ui.ui_state.draft.session_name.set_text("dev");
        let actions = ui.process_message(MuxUiMsg::AttachDraft);
        assert!(actions.iter().any(|a| matches!(
            a,
            HostAction::OpenTab(t) if t.transport_id == SCHEME_TMUX_CC
        )));

        // Switch to Pawsh Mux daemon mode -> emits OpenTab(mux)
        ui.process_message(MuxUiMsg::SetMode(MuxMode::PawshMux));
        ui.ui_state.draft.session_name.set_text("persist");
        let actions2 = ui.process_message(MuxUiMsg::AttachDraft);
        assert!(actions2.iter().any(|a| matches!(
            a,
            HostAction::OpenTab(t) if t.transport_id == SCHEME_MUX
        )));

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_MUX);
        assert_eq!(tabs[0].label, "mux.settings.tab_label");
        assert_eq!(ui.subscribed_events(), HookFlags::empty());
    }

    #[test]
    fn wants_input_only_when_mux_panel_overlay_is_active() {
        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let ui = MuxUiPlugin::new(shared);

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::MotionPolicy::instant();
        let mux_overlay = OverlayId::new(OVERLAY_MUX_PANEL);
        let other_overlay = OverlayId::new("pawsh.other.overlay");

        let mut view = WorkspaceRenderView {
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
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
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

        assert!(!ui.wants_input(&view));
        view.active_overlay = Some(&other_overlay);
        assert!(!ui.wants_input(&view));
        view.active_overlay = Some(&mux_overlay);
        assert!(ui.wants_input(&view));
    }

    #[test]
    fn set_field_text_updates_endpoint_and_clears_validation_error() {
        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let mut ui = MuxUiPlugin::new(shared);
        ui.ui_state.draft.validation_error = Some("mux.panel.error_endpoint_invalid".to_string());

        let actions = ui.process_message(MuxUiMsg::SetFieldText {
            field: MuxDraftField::Endpoint,
            text: "/tmp/pawsh-mux.sock".to_string(),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(ui.ui_state.draft.endpoint.text(), "/tmp/pawsh-mux.sock");
        assert_eq!(ui.ui_state.focused_field, Some(MuxDraftField::Endpoint));
        assert!(ui.ui_state.draft.validation_error.is_none());
    }
}
