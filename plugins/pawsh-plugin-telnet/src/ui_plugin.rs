//! GPUI 0.3 [`UiPlugin`] companion for `pawsh.telnet`:
//! - Frosted Z5 Telnet & Raw TCP Connection + Saved Hosts modal (`pawsh.telnet.connect`)
//! - Live bottom accessory bar (protocol badge, Local Echo cycle, Line Ending cycle,
//!   Telnet BRK/AYT controls, Hex View toggle & validated Hex Send input bar)
//! - Status bar negotiated-capability indicators (`NAWS`, `SGA`, `R-ECHO`, `HEX`)
//! - Preferences tab (`telnet`) for terminal type, timeout, keepalive, echo & EOL defaults

use crate::config::{
    DEFAULT_TELNET_PORT, DEFAULT_TERM_TYPE, LineEnding, LocalEchoMode, TCP_TRANSPORT_ID,
    TELNET_TRANSPORT_ID, TelnetPluginConfig, TelnetProfile, TransportMode,
};
use crate::hex::{HexParseError, parse_hex_send};
use crate::i18n::TelnetKey;
use crate::plugin::{TelnetSharedState, telnet_capabilities};
use crate::transport::{TelnetPluginEvent, TelnetTransportControl};
use crate::{
    CMD_CONNECT, CMD_CONNECT_RAW_TCP, CMD_DELETE_HOST_PREFIX, CMD_EDIT_HOST_PREFIX,
    CMD_TOGGLE_HEX_MODE, CMD_TOGGLE_LOCAL_ECHO, ICON_TELNET_PATH, OVERLAY_TELNET_CONNECT,
    PLUGIN_ID, TAB_TELNET,
};
use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, MouseButton, ParentElement,
    SharedString, Styled, Window, div, px,
};
use parking_lot::RwLock;
use pawsh_core::{CoreKey, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, OverlayId, PluginActions, PluginCapabilities,
    SettingsSearchItem, SettingsTabDescriptor, StatusAlign, TerminalBarDock,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, ControlSize, Divider, IconButton,
    ListRow, Modal, SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup,
    TextEditOutcome, TextEditState, TextInput, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormField, FormKeyAction, FormKeyDispatch, HostActionSink, IconName, UiPlugin,
    WorkspaceRenderView, labeled_field, labeled_input,
};
use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;
use uuid::Uuid;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

const TELNET_DRAFT_FIELDS: &[TelnetInputFocus] = &[
    TelnetInputFocus::DraftHost,
    TelnetInputFocus::DraftPort,
    TelnetInputFocus::DraftName,
    TelnetInputFocus::DraftTermType,
    TelnetInputFocus::DraftTimeout,
    TelnetInputFocus::DraftKeepalive,
];

const RAW_TCP_DRAFT_FIELDS: &[TelnetInputFocus] = &[
    TelnetInputFocus::DraftHost,
    TelnetInputFocus::DraftPort,
    TelnetInputFocus::DraftName,
    TelnetInputFocus::DraftTimeout,
];

const TIMEOUT_OPTIONS: [(u64, &str); 5] = [
    (5, "5s"),
    (10, "10s"),
    (15, "15s"),
    (30, "30s"),
    (60, "60s"),
];
const KEEPALIVE_OPTIONS: [(u64, Option<&str>); 5] = [
    (0, None),
    (15, Some("15s")),
    (30, Some("30s")),
    (60, Some("60s")),
    (120, Some("120s")),
];

/// Identifies which text input inside `pawsh.telnet` owns keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TelnetInputFocus {
    DraftName,
    DraftHost,
    DraftPort,
    DraftTermType,
    DraftTimeout,
    DraftKeepalive,
    HexSend,
}

/// Editable draft state backing the Telnet / Raw TCP Connection dialog.
#[derive(Clone, Debug)]
pub struct TelnetDraftState {
    pub editing_id: Option<String>,
    pub mode: TransportMode,
    pub name: TextEditState,
    pub host: TextEditState,
    pub port: TextEditState,
    pub term_type: TextEditState,
    pub timeout_secs: TextEditState,
    pub keepalive_secs: TextEditState,
    pub local_echo: LocalEchoMode,
    pub line_ending: LineEnding,
    pub hex_view: bool,
    pub validation_error: Option<&'static str>,
}

impl TelnetDraftState {
    pub fn from_defaults(cfg: &TelnetPluginConfig, mode: TransportMode) -> Self {
        let default_port = match mode {
            TransportMode::Telnet => DEFAULT_TELNET_PORT.to_string(),
            TransportMode::RawTcp => "6379".to_string(),
        };
        let keepalive = match mode {
            TransportMode::Telnet => cfg.default_keepalive_secs.to_string(),
            TransportMode::RawTcp => "0".to_string(),
        };
        Self {
            editing_id: None,
            mode,
            name: TextEditState::default(),
            host: TextEditState::default(),
            port: TextEditState::new(default_port),
            term_type: TextEditState::new(cfg.default_term_type.clone()),
            timeout_secs: TextEditState::new(cfg.default_connect_timeout_secs.to_string()),
            keepalive_secs: TextEditState::new(keepalive),
            local_echo: cfg.default_local_echo,
            line_ending: cfg.default_line_ending,
            hex_view: false,
            validation_error: None,
        }
    }

    pub fn load_profile(&mut self, profile: &TelnetProfile) {
        self.editing_id = Some(profile.id.clone());
        self.mode = profile.mode;
        self.name.set_text(profile.name.clone());
        self.host.set_text(profile.host.clone());
        self.port.set_text(profile.port.to_string());
        self.term_type.set_text(profile.term_type.clone());
        self.timeout_secs
            .set_text(profile.connect_timeout_secs.to_string());
        self.keepalive_secs
            .set_text(profile.keepalive_secs.to_string());
        self.local_echo = profile.local_echo;
        self.line_ending = profile.line_ending;
        self.hex_view = profile.hex_view;
        self.validation_error = None;
    }

    pub fn build_profile(&mut self) -> Result<TelnetProfile, &'static str> {
        self.build_profile_with_existing(None)
    }

    pub fn build_profile_with_existing(
        &mut self,
        existing: Option<&TelnetProfile>,
    ) -> Result<TelnetProfile, &'static str> {
        let host = self.host.text().trim().to_string();
        if host.is_empty() {
            let key = TelnetKey::DialogErrHostRequired.key();
            self.validation_error = Some(key);
            return Err(key);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            let key = TelnetKey::DialogErrHostInvalid.key();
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
            .ok_or(TelnetKey::DialogErrPortInvalid.key())
            .inspect_err(|err| {
                self.validation_error = Some(*err);
            })?;

        let term_type = {
            let t = self.term_type.text().trim();
            if t.is_empty() {
                DEFAULT_TERM_TYPE.to_string()
            } else {
                t.to_string()
            }
        };
        let timeout = self
            .timeout_secs
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or(10)
            .clamp(1, 300);
        let keepalive = self
            .keepalive_secs
            .text()
            .trim()
            .parse::<u64>()
            .unwrap_or(0)
            .min(3600);

        self.validation_error = None;
        Ok(TelnetProfile {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: self.name.text().trim().to_string(),
            host,
            port,
            mode: self.mode,
            term_type,
            local_echo: self.local_echo,
            line_ending: self.line_ending,
            hex_view: self.hex_view,
            connect_timeout_secs: timeout,
            keepalive_secs: if self.mode == TransportMode::Telnet {
                keepalive
            } else {
                0
            },
            favorite: existing.is_some_and(|p| p.favorite),
            color_tag: existing.and_then(|p| p.color_tag.clone()),
        })
    }
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum TelnetUiMsg {
    OpenDialog(TransportMode),
    OpenEditDialog(String),
    ResetDraft,
    CloseDialog,
    FocusInput(Option<TelnetInputFocus>),
    SetSelection {
        focus: TelnetInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetDraftMode(TransportMode),
    SetDraftLocalEcho(LocalEchoMode),
    SetDraftLineEnding(LineEnding),
    ToggleDraftHexView,
    SaveDraft,
    ConnectDraft,
    ConnectHost(TelnetProfile),
    EditHost(TelnetProfile),
    DeleteHost(String),
    SendControl {
        session_id: SessionId,
        control: TelnetTransportControl,
    },
    SubmitHexSend {
        session_id: SessionId,
    },
    ClearHexSend,
    // Settings actions
    SetDefaultTermType(String),
    SetDefaultLocalEcho(LocalEchoMode),
    SetDefaultLineEnding(LineEnding),
    SetDefaultTimeout(u64),
    SetDefaultKeepalive(u64),
}

/// GPUI foreground-thread UI plugin companion to [`crate::TelnetPlugin`].
pub struct TelnetUiPlugin {
    shared: Arc<RwLock<TelnetSharedState>>,
    draft: TelnetDraftState,
    hex_send_input: TextEditState,
    hex_send_error: Option<HexParseError>,
    hex_last_sent: Option<usize>,
    focused_input: Option<TelnetInputFocus>,
}

impl TelnetUiPlugin {
    pub fn new(shared: Arc<RwLock<TelnetSharedState>>) -> Self {
        let draft = TelnetDraftState::from_defaults(&shared.read().config, TransportMode::Telnet);
        Self {
            shared,
            draft,
            hex_send_input: TextEditState::default(),
            hex_send_error: None,
            hex_last_sent: None,
            focused_input: None,
        }
    }

    fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().config.clone();
        ACTIONS.save_config(cfg.to_toml_value())
    }

    fn focused_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focused_input? {
            TelnetInputFocus::DraftName => Some(&mut self.draft.name),
            TelnetInputFocus::DraftHost => Some(&mut self.draft.host),
            TelnetInputFocus::DraftPort => Some(&mut self.draft.port),
            TelnetInputFocus::DraftTermType => Some(&mut self.draft.term_type),
            TelnetInputFocus::DraftTimeout => Some(&mut self.draft.timeout_secs),
            TelnetInputFocus::DraftKeepalive => Some(&mut self.draft.keepalive_secs),
            TelnetInputFocus::HexSend => Some(&mut self.hex_send_input),
        }
    }

    fn focused_edit(&self) -> Option<&TextEditState> {
        match self.focused_input? {
            TelnetInputFocus::DraftName => Some(&self.draft.name),
            TelnetInputFocus::DraftHost => Some(&self.draft.host),
            TelnetInputFocus::DraftPort => Some(&self.draft.port),
            TelnetInputFocus::DraftTermType => Some(&self.draft.term_type),
            TelnetInputFocus::DraftTimeout => Some(&self.draft.timeout_secs),
            TelnetInputFocus::DraftKeepalive => Some(&self.draft.keepalive_secs),
            TelnetInputFocus::HexSend => Some(&self.hex_send_input),
        }
    }

    fn active_session(view: &WorkspaceRenderView<'_>) -> Option<(SessionId, TransportMode)> {
        let session = view.active_session?;
        match session.target.transport_id.as_str() {
            TELNET_TRANSPORT_ID => Some((session.id, TransportMode::Telnet)),
            TCP_TRANSPORT_ID => Some((session.id, TransportMode::RawTcp)),
            _ => None,
        }
    }

    fn hex_send_bar_interactive(&self, view: &WorkspaceRenderView<'_>) -> bool {
        !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
            && self.focused_input == Some(TelnetInputFocus::HexSend)
            && Self::active_session(view).is_some()
    }

    pub(crate) fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_)
                if self.focused_input == Some(TelnetInputFocus::HexSend) =>
            {
                self.focused_input = None;
                self.hex_send_input.collapse_selection();
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionTransportEvent(ev) => {
                if let Some(TelnetPluginEvent::StatusUpdated(status)) =
                    TelnetPluginEvent::from_plugin_event(ev)
                {
                    self.shared
                        .write()
                        .live_sessions
                        .insert(ev.session_id, status);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn handle_ui_msg(&mut self, msg: TelnetUiMsg) -> Vec<HostAction> {
        match msg {
            TelnetUiMsg::OpenDialog(mode) => {
                let cfg = self.shared.read().config.clone();
                self.draft = TelnetDraftState::from_defaults(&cfg, mode);
                self.focused_input = Some(TelnetInputFocus::DraftHost);
                vec![
                    ACTIONS.open_overlay(OVERLAY_TELNET_CONNECT),
                    HostAction::NotifyPluginUi,
                ]
            }
            TelnetUiMsg::OpenEditDialog(id) => {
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
                    self.focused_input = Some(TelnetInputFocus::DraftHost);
                    vec![
                        ACTIONS.open_overlay(OVERLAY_TELNET_CONNECT),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    self.handle_ui_msg(TelnetUiMsg::OpenDialog(TransportMode::Telnet))
                }
            }
            TelnetUiMsg::ResetDraft => {
                let cfg = self.shared.read().config.clone();
                let mode = self.draft.mode;
                self.draft = TelnetDraftState::from_defaults(&cfg, mode);
                self.focused_input = Some(TelnetInputFocus::DraftHost);
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::CloseDialog => {
                self.focused_input = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::FocusInput(focus) => {
                self.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetSelection {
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
            TelnetUiMsg::SetDraftMode(mode) => {
                let prev = self.draft.mode;
                self.draft.mode = mode;
                if prev != mode {
                    if mode == TransportMode::Telnet && self.draft.port.text() == "6379" {
                        self.draft.port.set_text(DEFAULT_TELNET_PORT.to_string());
                    } else if mode == TransportMode::RawTcp && self.draft.port.text() == "23" {
                        self.draft.port.set_text("6379");
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDraftLocalEcho(echo) => {
                self.draft.local_echo = echo;
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDraftLineEnding(eol) => {
                self.draft.line_ending = eol;
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::ToggleDraftHexView => {
                self.draft.hex_view = !self.draft.hex_view;
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SaveDraft => {
                let existing = self.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .hosts
                        .iter()
                        .find(|h| h.id == id)
                        .cloned()
                });
                match self.draft.build_profile_with_existing(existing.as_ref()) {
                    Ok(host) => {
                        let saved_id = host.id.clone();
                        self.shared.write().upsert_host(host);
                        self.draft.editing_id = Some(saved_id);
                        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            TelnetUiMsg::ConnectDraft => {
                let existing = self.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .hosts
                        .iter()
                        .find(|h| h.id == id)
                        .cloned()
                });
                match self.draft.build_profile_with_existing(existing.as_ref()) {
                    Ok(host) => {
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
            TelnetUiMsg::ConnectHost(host) => {
                self.focused_input = None;
                vec![
                    HostAction::CloseOverlay,
                    HostAction::CloseSettings,
                    HostAction::OpenTab(host.to_session_target()),
                    HostAction::NotifyPluginUi,
                ]
            }
            TelnetUiMsg::EditHost(host) => {
                self.draft.load_profile(&host);
                self.focused_input = Some(TelnetInputFocus::DraftHost);
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::DeleteHost(id) => {
                let removed = self.shared.write().delete_host(&id);
                if self.draft.editing_id.as_deref() == Some(id.as_str()) {
                    let cfg = self.shared.read().config.clone();
                    let mode = self.draft.mode;
                    self.draft = TelnetDraftState::from_defaults(&cfg, mode);
                }
                if removed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            TelnetUiMsg::SendControl {
                session_id,
                control,
            } => vec![
                HostAction::SendTransportControl {
                    session_id,
                    control: control.into_transport_control(),
                },
                HostAction::NotifyPluginUi,
            ],
            TelnetUiMsg::SubmitHexSend { session_id } => {
                match parse_hex_send(self.hex_send_input.text()) {
                    Ok(bytes) => {
                        let count = bytes.len();
                        self.hex_send_error = None;
                        self.hex_last_sent = Some(count);
                        vec![
                            HostAction::SendTransportControl {
                                session_id,
                                control: TelnetTransportControl::SendRawHexBytes(bytes)
                                    .into_transport_control(),
                            },
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        self.hex_send_error = Some(err);
                        self.hex_last_sent = None;
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            TelnetUiMsg::ClearHexSend => {
                self.hex_send_input.clear();
                self.hex_send_error = None;
                self.hex_last_sent = None;
                vec![HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDefaultTermType(tt) => {
                self.shared.write().config.default_term_type = tt;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDefaultLocalEcho(echo) => {
                self.shared.write().config.default_local_echo = echo;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDefaultLineEnding(eol) => {
                self.shared.write().config.default_line_ending = eol;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDefaultTimeout(secs) => {
                self.shared.write().config.default_connect_timeout_secs = secs.clamp(1, 300);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            TelnetUiMsg::SetDefaultKeepalive(secs) => {
                self.shared.write().config.default_keepalive_secs = secs.min(3600);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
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

        let card_w = 560.0_f32;
        let modal_max_h = 680.0_f32;

        let dismiss_sink = Rc::clone(sink);
        let cancel_sink = Rc::clone(sink);
        let save_sink = Rc::clone(sink);
        let connect_sink = Rc::clone(sink);
        let mode_sink = Rc::clone(sink);
        let echo_sink = Rc::clone(sink);
        let eol_sink = Rc::clone(sink);
        let hex_sink = Rc::clone(sink);

        let mode_seg = SegmentedControl::new(
            "telnet-draft-mode",
            vec![
                SegmentedItem::new(view.msg(TelnetKey::DialogModeTelnet)),
                SegmentedItem::new(view.msg(TelnetKey::DialogModeRawTcp)),
            ],
            self.draft.mode.index(),
            ct,
        )
        .size(ControlSize::Sm)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            mode_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    TelnetUiMsg::SetDraftMode(TransportMode::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let echo_seg = SegmentedControl::new(
            "telnet-draft-echo",
            vec![
                SegmentedItem::new(view.msg(CoreKey::CommonAuto)),
                SegmentedItem::new(view.msg(TelnetKey::DialogEchoOn)),
                SegmentedItem::new(view.msg(TelnetKey::DialogEchoOff)),
            ],
            self.draft.local_echo.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            echo_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    TelnetUiMsg::SetDraftLocalEcho(LocalEchoMode::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let eol_seg = SegmentedControl::new(
            "telnet-draft-eol",
            LineEnding::ALL
                .iter()
                .map(|e| SegmentedItem::new(e.label()))
                .collect(),
            self.draft.line_ending.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            eol_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    TelnetUiMsg::SetDraftLineEnding(LineEnding::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let mut saved_col = div().w_full().flex().flex_col().gap(px(4.0));
        if saved_hosts.is_empty() {
            saved_col = saved_col.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(TelnetKey::DialogNoSaved)),
            );
        } else {
            for (idx, host) in saved_hosts.into_iter().enumerate() {
                let h_conn = host.clone();
                let h_edit = host.clone();
                let h_del = host.id.clone();
                let c_sink = Rc::clone(sink);
                let e_sink = Rc::clone(sink);
                let d_sink = Rc::clone(sink);
                let badge = match host.mode {
                    TransportMode::Telnet => view.msg(TelnetKey::QcBadgeTelnet),
                    TransportMode::RawTcp => view.msg(TelnetKey::QcBadgeRawTcp),
                };
                let is_row_editing = self.draft.editing_id.as_deref() == Some(host.id.as_str());
                saved_col = saved_col.child(
                    ListRow::new(("telnet-saved-row", idx), host.display_name(), ct)
                        .subtitle(host.display_subtitle())
                        .icon(ICON_TELNET_PATH)
                        .selected(is_row_editing)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            c_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TelnetUiMsg::ConnectHost(h_conn.clone()),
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
                                .child(Badge::new(badge, ct).tone(Tone::Neutral))
                                .child(
                                    IconButton::new(("telnet-edit-btn", idx), IconName::Edit, ct)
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
                                                    TelnetUiMsg::EditHost(h_edit.clone()),
                                                ),
                                                w,
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    IconButton::new(("telnet-del-btn", idx), IconName::Trash, ct)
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
                                                    TelnetUiMsg::DeleteHost(h_del.clone()),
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
        let mut target_header = SectionHeader::new(view.msg(TelnetKey::DialogSecTarget), ct);
        if is_editing {
            target_header = target_header.trailing_element(
                Button::new("telnet-draft-new", view.msg(TelnetKey::DialogBtnNew), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        new_sink(
                            HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::ResetDraft),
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
                Button::new("telnet-modal-delete", view.msg(CoreKey::CommonDelete), ct)
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        del_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::DeleteHost(edit_id.clone()),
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
                    Button::new("telnet-modal-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            cancel_sink(
                                HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::CloseDialog),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new(
                        "telnet-modal-save",
                        view.msg(if is_editing {
                            TelnetKey::DialogBtnUpdate
                        } else {
                            TelnetKey::DialogBtnSave
                        }),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        save_sink(
                            HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::SaveDraft),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "telnet-modal-connect",
                        view.msg(TelnetKey::DialogBtnConnect),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Plug)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        connect_sink(
                            HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::ConnectDraft),
                            w,
                            cx,
                        );
                    }),
                ),
        );

        let mut modal = Modal::new("telnet-connect-modal", ct)
            .width(card_w)
            .max_height(modal_max_h)
            .scrollable(true)
            .icon(ICON_TELNET_PATH)
            .title(view.msg(if is_editing {
                TelnetKey::DialogTitleEdit
            } else {
                TelnetKey::DialogTitle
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
                    HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::CloseDialog),
                    w,
                    cx,
                );
            })
            .footer(footer_row)
            .child(mode_seg)
            .child(target_header)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(200.0))
                            .child(render_labeled_input(
                                "telnet-input-host",
                                view.msg(TelnetKey::DialogFieldHost),
                                &self.draft.host,
                                view.msg(TelnetKey::DialogPlaceholderHost),
                                TelnetInputFocus::DraftHost,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(TelnetKey::DialogErrHostRequired.key())
                                    || self.draft.validation_error
                                        == Some(TelnetKey::DialogErrHostInvalid.key()),
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .w(ui_rem(104.0))
                            .flex_shrink_0()
                            .child(render_labeled_input(
                                "telnet-input-port",
                                view.msg(TelnetKey::DialogFieldPort),
                                &self.draft.port,
                                "23",
                                TelnetInputFocus::DraftPort,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(TelnetKey::DialogErrPortInvalid.key()),
                                view,
                                sink,
                            )),
                    ),
            )
            .child(render_labeled_input(
                "telnet-input-name",
                view.msg(TelnetKey::DialogFieldName),
                &self.draft.name,
                view.msg(TelnetKey::DialogPlaceholderName),
                TelnetInputFocus::DraftName,
                self.focused_input,
                false,
                false,
                view,
                sink,
            ))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(div().flex_1().min_w(ui_rem(196.0)).child(labeled_field(
                        view.msg(TelnetKey::DialogFieldLocalEcho),
                        echo_seg,
                        ct,
                    )))
                    .child(div().flex_1().min_w(ui_rem(196.0)).child(labeled_field(
                        view.msg(TelnetKey::DialogFieldEol),
                        eol_seg,
                        ct,
                    ))),
            );

        if self.draft.mode == TransportMode::Telnet {
            modal = modal.child(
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
                                "telnet-input-ttype",
                                view.msg(TelnetKey::DialogFieldTermType),
                                &self.draft.term_type,
                                DEFAULT_TERM_TYPE,
                                TelnetInputFocus::DraftTermType,
                                self.focused_input,
                                true,
                                false,
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .w(ui_rem(108.0))
                            .flex_shrink_0()
                            .child(render_labeled_input(
                                "telnet-input-timeout",
                                view.msg(TelnetKey::DialogFieldTimeout),
                                &self.draft.timeout_secs,
                                "10",
                                TelnetInputFocus::DraftTimeout,
                                self.focused_input,
                                true,
                                false,
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .w(ui_rem(128.0))
                            .flex_shrink_0()
                            .child(render_labeled_input(
                                "telnet-input-keepalive",
                                view.msg(TelnetKey::DialogFieldKeepalive),
                                &self.draft.keepalive_secs,
                                "30",
                                TelnetInputFocus::DraftKeepalive,
                                self.focused_input,
                                true,
                                false,
                                view,
                                sink,
                            )),
                    ),
            );
        } else {
            modal = modal.child(div().w(ui_rem(140.0)).child(render_labeled_input(
                "telnet-input-timeout-raw",
                view.msg(TelnetKey::DialogFieldTimeout),
                &self.draft.timeout_secs,
                "10",
                TelnetInputFocus::DraftTimeout,
                self.focused_input,
                true,
                false,
                view,
                sink,
            )));
        }

        modal = modal.child(
            Checkbox::new("telnet-draft-hex", self.draft.hex_view, IconName::Check, ct)
                .label(view.msg(TelnetKey::DialogHexView))
                .motion(motion)
                .on_toggle(move |w, cx| {
                    hex_sink(
                        HostAction::plugin_message(PLUGIN_ID, TelnetUiMsg::ToggleDraftHexView),
                        w,
                        cx,
                    );
                }),
        );

        if let Some(err_key) = self.draft.validation_error {
            modal = modal.child(
                Banner::new("telnet-draft-err", view.tr(err_key), ct)
                    .tone(Tone::Danger)
                    .motion(motion),
            );
        }

        modal = modal
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(view.msg(TelnetKey::DialogSecSaved), ct))
            .child(saved_col);

        modal.into_any_element()
    }
}

impl UiPlugin for TelnetUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        telnet_capabilities()
    }

    fn priority(&self) -> i32 {
        56
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_TRANSPORT_INTERACTION
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay
            .is_some_and(|id| id.as_str() == OVERLAY_TELNET_CONNECT)
            || self.hex_send_bar_interactive(view)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(telnet_msg) = msg.downcast::<TelnetUiMsg>() {
            return self.handle_ui_msg(*telnet_msg);
        }
        Vec::new()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.process_host_event(event)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_CONNECT => self.handle_ui_msg(TelnetUiMsg::OpenDialog(TransportMode::Telnet)),
            CMD_CONNECT_RAW_TCP => {
                self.handle_ui_msg(TelnetUiMsg::OpenDialog(TransportMode::RawTcp))
            }
            CMD_TOGGLE_LOCAL_ECHO => {
                if let Some((session_id, _)) = Self::active_session(view) {
                    self.handle_ui_msg(TelnetUiMsg::SendControl {
                        session_id,
                        control: TelnetTransportControl::CycleLocalEcho,
                    })
                } else {
                    Vec::new()
                }
            }
            CMD_TOGGLE_HEX_MODE => {
                if let Some((session_id, _)) = Self::active_session(view) {
                    self.handle_ui_msg(TelnetUiMsg::SendControl {
                        session_id,
                        control: TelnetTransportControl::ToggleHexView,
                    })
                } else {
                    Vec::new()
                }
            }
            other => {
                if let Some(id) = other.strip_prefix(CMD_EDIT_HOST_PREFIX) {
                    self.handle_ui_msg(TelnetUiMsg::OpenEditDialog(id.to_string()))
                } else if let Some(id) = other.strip_prefix(CMD_DELETE_HOST_PREFIX) {
                    self.handle_ui_msg(TelnetUiMsg::DeleteHost(id.to_string()))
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
        let modal_open = view
            .active_overlay
            .is_some_and(|id| id.as_str() == OVERLAY_TELNET_CONNECT);

        if modal_open {
            let fields = match self.draft.mode {
                TransportMode::Telnet => TELNET_DRAFT_FIELDS,
                TransportMode::RawTcp => RAW_TCP_DRAFT_FIELDS,
            };
            return match FormKeyDispatch::dispatch_keystroke(
                keystroke,
                self.focused_edit_mut(),
                false,
                cx,
            ) {
                FormKeyAction::Dismiss => Some(self.handle_ui_msg(TelnetUiMsg::CloseDialog)),
                FormKeyAction::Submit => Some(self.handle_ui_msg(TelnetUiMsg::ConnectDraft)),
                FormKeyAction::FocusNext => {
                    self.focused_input =
                        FormKeyDispatch::cycle_focus(fields, self.focused_input, false);
                    Some(vec![HostAction::NotifyPluginUi])
                }
                FormKeyAction::FocusPrev => {
                    self.focused_input =
                        FormKeyDispatch::cycle_focus(fields, self.focused_input, true);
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

        if self.hex_send_bar_interactive(view)
            && let Some((session_id, _)) = Self::active_session(view)
        {
            return match FormKeyDispatch::dispatch_keystroke(
                keystroke,
                Some(&mut self.hex_send_input),
                false,
                cx,
            ) {
                FormKeyAction::Dismiss => {
                    self.focused_input = None;
                    Some(vec![HostAction::NotifyPluginUi])
                }
                FormKeyAction::Submit => {
                    Some(self.handle_ui_msg(TelnetUiMsg::SubmitHexSend { session_id }))
                }
                FormKeyAction::Edited(
                    TextEditOutcome::SelectionChanged | TextEditOutcome::TextChanged,
                ) => {
                    self.hex_send_error = None;
                    Some(vec![HostAction::NotifyPluginUi])
                }
                FormKeyAction::FocusNext
                | FormKeyAction::FocusPrev
                | FormKeyAction::Edited(TextEditOutcome::Ignored)
                | FormKeyAction::Consumed => None,
            };
        }

        None
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let modal_open = view
            .active_overlay
            .is_some_and(|id| id.as_str() == OVERLAY_TELNET_CONNECT);
        let hex_focused = self.hex_send_bar_interactive(view);
        if !modal_open && !hex_focused {
            return None;
        }
        let edit = self.focused_edit_mut()?;
        if FormKeyDispatch::handle_paste(edit, text) {
            self.draft.validation_error = None;
            self.hex_send_error = None;
            Some(vec![HostAction::NotifyPluginUi])
        } else {
            Some(Vec::new())
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let modal_open = view
            .active_overlay
            .is_some_and(|id| id.as_str() == OVERLAY_TELNET_CONNECT);
        let hex_focused = self.hex_send_bar_interactive(view);
        if !modal_open && !hex_focused {
            return None;
        }
        let edit = self.focused_edit()?;
        Some(FormKeyDispatch::handle_copy(edit, false))
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_TELNET_CONNECT {
            return None;
        }
        Some(self.render_connect_modal(view, sink))
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if dock != TerminalBarDock::Bottom {
            return Vec::new();
        }
        let Some((session_id, mode)) = Self::active_session(view) else {
            return Vec::new();
        };

        let status = self.shared.read().live_sessions.get(&session_id).cloned();
        let ct = &view.theme.components;
        let motion = view.effective_motion();

        let (local_echo, eol, hex_on) = status
            .as_ref()
            .map_or((LocalEchoMode::Auto, LineEnding::CrLf, false), |s| {
                (s.local_echo, s.line_ending, s.hex_view)
            });

        let echo_label = match local_echo {
            LocalEchoMode::Auto => view.msg(TelnetKey::BarEchoAuto),
            LocalEchoMode::On => view.msg(TelnetKey::BarEchoOn),
            LocalEchoMode::Off => view.msg(TelnetKey::BarEchoOff),
        };

        let echo_sink = Rc::clone(sink);
        let eol_sink = Rc::clone(sink);
        let hex_sink = Rc::clone(sink);

        let mut row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                Badge::new(
                    view.msg(if mode == TransportMode::Telnet {
                        TelnetKey::BarModeTelnet
                    } else {
                        TelnetKey::BarModeRawTcp
                    }),
                    ct,
                )
                .tone(Tone::Accent),
            )
            .child(
                Chip::new("telnet-bar-echo", echo_label, ct)
                    .active(local_echo == LocalEchoMode::On)
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        echo_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SendControl {
                                    session_id,
                                    control: TelnetTransportControl::CycleLocalEcho,
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
            )
            .child(
                Chip::new("telnet-bar-eol", eol.label(), ct)
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        eol_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SendControl {
                                    session_id,
                                    control: TelnetTransportControl::CycleLineEnding,
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
            )
            .child(
                Chip::new("telnet-bar-hex", view.msg(TelnetKey::BarHexView), ct)
                    .active(hex_on)
                    .tone(if hex_on { Tone::Warning } else { Tone::Neutral })
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        hex_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SendControl {
                                    session_id,
                                    control: TelnetTransportControl::ToggleHexView,
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
            );

        if mode == TransportMode::Telnet {
            let brk_sink = Rc::clone(sink);
            let ayt_sink = Rc::clone(sink);
            row = row
                .child(
                    Button::new("telnet-bar-brk", view.msg(TelnetKey::BarSendBreak), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            brk_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TelnetUiMsg::SendControl {
                                        session_id,
                                        control: TelnetTransportControl::SendBreak,
                                    },
                                ),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new("telnet-bar-ayt", view.msg(TelnetKey::BarSendAyt), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            ayt_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TelnetUiMsg::SendControl {
                                        session_id,
                                        control: TelnetTransportControl::SendAyt,
                                    },
                                ),
                                w,
                                cx,
                            );
                        }),
                );
        }

        // Show inline Hex Send bar in Raw TCP mode OR whenever Hex View is enabled
        if mode == TransportMode::RawTcp || hex_on {
            let focus_sink = Rc::clone(sink);
            let sel_sink = Rc::clone(sink);
            let clear_sink = Rc::clone(sink);
            let send_sink = Rc::clone(sink);
            row = row
                .child(
                    div().flex_1().min_w(ui_rem(140.0)).child(
                        TextInput::from_state("telnet-hex-send-input", &self.hex_send_input, ct)
                            .size(ControlSize::Xs)
                            .monospace(true)
                            .focused(self.hex_send_bar_interactive(view))
                            .invalid(self.hex_send_error.is_some())
                            .placeholder(view.msg(TelnetKey::BarHexPlaceholder))
                            .clear_icon(IconName::Close)
                            .motion(motion)
                            .on_focus(move |w, cx| {
                                focus_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        TelnetUiMsg::FocusInput(Some(TelnetInputFocus::HexSend)),
                                    ),
                                    w,
                                    cx,
                                );
                            })
                            .on_selection_change(move |anchor, cursor, w, cx| {
                                sel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        TelnetUiMsg::SetSelection {
                                            focus: TelnetInputFocus::HexSend,
                                            anchor,
                                            cursor,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            })
                            .on_clear(move |w, cx| {
                                clear_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        TelnetUiMsg::ClearHexSend,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
                )
                .child(
                    Button::new("telnet-bar-send-hex", view.msg(TelnetKey::BarSendHex), ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            send_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TelnetUiMsg::SubmitHexSend { session_id },
                                ),
                                w,
                                cx,
                            );
                        }),
                );
        }

        let mut bar = div()
            .id("telnet-live-toolbar")
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .bg(ct.surface)
            .border_t_1()
            .border_color(ct.border_divider)
            .flex()
            .flex_col()
            .gap(px(5.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(row);

        if let Some(ref err) = self.hex_send_error {
            bar = bar.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.danger)
                    .child(view.msg(err.message_key())),
            );
        } else if let Some(count) = self.hex_last_sent {
            bar = bar.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.fmt(TelnetKey::bar_hex_sent(count))),
            );
        }

        vec![bar.into_any_element()]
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
        let Some((session_id, _)) = Self::active_session(view) else {
            return Vec::new();
        };
        let Some(status) = self.shared.read().live_sessions.get(&session_id).cloned() else {
            return Vec::new();
        };

        let ct = &view.theme.components;
        let mut segments = Vec::new();
        segments.push(
            Badge::new(
                format!(
                    "{} · {}",
                    if status.mode == TransportMode::Telnet {
                        "TELNET"
                    } else {
                        "TCP"
                    },
                    status.endpoint
                ),
                ct,
            )
            .tone(Tone::Accent)
            .into_any_element(),
        );

        if status.mode == TransportMode::Telnet {
            if status.negotiated.naws_enabled {
                segments.push(
                    Badge::new(view.msg(TelnetKey::StatusNaws), ct)
                        .tone(Tone::Success)
                        .into_any_element(),
                );
            }
            if status.negotiated.remote_sga || status.negotiated.local_sga {
                segments.push(
                    Badge::new(view.msg(TelnetKey::StatusSga), ct)
                        .tone(Tone::Neutral)
                        .into_any_element(),
                );
            }
            if status.negotiated.remote_echo {
                segments.push(
                    Badge::new(view.msg(TelnetKey::StatusRemoteEcho), ct)
                        .tone(Tone::Neutral)
                        .into_any_element(),
                );
            }
        }
        if status.hex_view {
            segments.push(
                Badge::new(view.msg(TelnetKey::StatusHex), ct)
                    .tone(Tone::Warning)
                    .into_any_element(),
            );
        }

        segments
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_TELNET.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: TelnetKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::MonitorTerminal.asset_path().to_string()),
            priority: 47,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_TELNET, TelnetKey::SettingsTermType.key())
                .with_section(TelnetKey::SettingsSecDefaults.key())
                .with_keywords([
                    "xterm-256color",
                    "xterm",
                    "vt100",
                    "vt220",
                    "ansi",
                    "telnet",
                    "raw tcp",
                ]),
            SettingsSearchItem::new(TAB_TELNET, TelnetKey::SettingsLocalEcho.key())
                .with_section(TelnetKey::SettingsSecDefaults.key())
                .with_keywords([
                    TelnetKey::SettingsLineEnding.key(),
                    TelnetKey::SettingsTimeout.key(),
                    TelnetKey::SettingsKeepalive.key(),
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TELNET {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        let ct = &view.theme.components;
        let motion = view.effective_motion();

        let mut term_row = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, tt) in ["xterm-256color", "xterm", "vt100", "vt220", "ansi"]
            .into_iter()
            .enumerate()
        {
            let t_sink = Rc::clone(sink);
            term_row = term_row.child(
                Chip::new(("telnet-set-tt", idx), tt, ct)
                    .active(cfg.default_term_type == tt)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        t_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SetDefaultTermType(tt.to_string()),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let mut timeout_row = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (secs, label) in TIMEOUT_OPTIONS {
            let to_sink = Rc::clone(sink);
            timeout_row = timeout_row.child(
                Chip::new(("telnet-set-to", secs), label, ct)
                    .active(cfg.default_connect_timeout_secs == secs)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        to_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SetDefaultTimeout(secs),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let mut ka_row = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (secs, static_label) in KEEPALIVE_OPTIONS {
            let ka_sink = Rc::clone(sink);
            let label = match static_label {
                Some(s) => SharedString::new_static(s),
                None => view.msg(TelnetKey::SettingsKeepaliveOff),
            };
            ka_row = ka_row.child(
                Chip::new(("telnet-set-ka", secs), label, ct)
                    .active(cfg.default_keepalive_secs == secs)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        ka_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TelnetUiMsg::SetDefaultKeepalive(secs),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let echo_sink = Rc::clone(sink);
        let eol_sink = Rc::clone(sink);
        let open_t_sink = Rc::clone(sink);
        let open_r_sink = Rc::clone(sink);

        let mut hosts_col = div().w_full().flex().flex_col().gap(px(4.0));
        if cfg.hosts.is_empty() {
            hosts_col = hosts_col.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(TelnetKey::DialogNoSaved)),
            );
        } else {
            for (idx, host) in cfg.hosts.iter().enumerate() {
                let h_row = host.id.clone();
                let h_edit = host.id.clone();
                let h_del = host.id.clone();
                let r_sink = Rc::clone(sink);
                let e_sink = Rc::clone(sink);
                let d_sink = Rc::clone(sink);
                let badge = match host.mode {
                    TransportMode::Telnet => view.msg(TelnetKey::QcBadgeTelnet),
                    TransportMode::RawTcp => view.msg(TelnetKey::QcBadgeRawTcp),
                };
                hosts_col = hosts_col.child(
                    ListRow::new(("telnet-settings-host-row", idx), host.display_name(), ct)
                        .subtitle(host.display_subtitle())
                        .icon(ICON_TELNET_PATH)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            r_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    TelnetUiMsg::OpenEditDialog(h_row.clone()),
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
                                .child(Badge::new(badge, ct).tone(Tone::Neutral))
                                .child(
                                    IconButton::new(
                                        ("telnet-settings-host-edit", idx),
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
                                                TelnetUiMsg::OpenEditDialog(h_edit.clone()),
                                            ),
                                            w,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    IconButton::new(
                                        ("telnet-settings-host-del", idx),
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
                                                TelnetUiMsg::DeleteHost(h_del.clone()),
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

        let page = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(14.0))
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(
                        SectionHeader::new(view.msg(TelnetKey::DialogSecSaved), ct)
                            .trailing(cfg.hosts.len().to_string()),
                    )
                    .child(hosts_col),
            )
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(SectionHeader::new(
                        view.msg(TelnetKey::SettingsSecDefaults),
                        ct,
                    ))
                    .child(
                        SettingsGroup::new(ct)
                            .motion(motion)
                            .child(
                                SettingRow::new(
                                    "telnet-set-term-row",
                                    view.msg(TelnetKey::SettingsTermType),
                                    ct,
                                )
                                .stacked(true)
                                .control(term_row)
                                .motion(motion),
                            )
                            .child(
                                SettingRow::new(
                                    "telnet-set-echo-row",
                                    view.msg(TelnetKey::SettingsLocalEcho),
                                    ct,
                                )
                                .control(
                                    SegmentedControl::new(
                                        "telnet-set-echo",
                                        vec![
                                            SegmentedItem::new(view.msg(CoreKey::CommonAuto)),
                                            SegmentedItem::new(view.msg(TelnetKey::DialogEchoOn)),
                                            SegmentedItem::new(view.msg(TelnetKey::DialogEchoOff)),
                                        ],
                                        cfg.default_local_echo.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .compact()
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            echo_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    TelnetUiMsg::SetDefaultLocalEcho(
                                                        LocalEchoMode::from_index(idx),
                                                    ),
                                                ),
                                                w,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .motion(motion),
                            )
                            .child(
                                SettingRow::new(
                                    "telnet-set-eol-row",
                                    view.msg(TelnetKey::SettingsLineEnding),
                                    ct,
                                )
                                .control(
                                    SegmentedControl::new(
                                        "telnet-set-eol",
                                        LineEnding::ALL
                                            .iter()
                                            .map(|e| SegmentedItem::new(e.label()))
                                            .collect(),
                                        cfg.default_line_ending.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .compact()
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            eol_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    TelnetUiMsg::SetDefaultLineEnding(
                                                        LineEnding::from_index(idx),
                                                    ),
                                                ),
                                                w,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .motion(motion),
                            )
                            .child(
                                SettingRow::new(
                                    "telnet-set-timeout-row",
                                    view.msg(TelnetKey::SettingsTimeout),
                                    ct,
                                )
                                .stacked(true)
                                .control(timeout_row)
                                .motion(motion),
                            )
                            .child(
                                SettingRow::new(
                                    "telnet-set-keepalive-row",
                                    view.msg(TelnetKey::SettingsKeepalive),
                                    ct,
                                )
                                .stacked(true)
                                .control(ka_row)
                                .motion(motion),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(SectionHeader::new(
                        view.msg(TelnetKey::SettingsSecActions),
                        ct,
                    ))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(ui_rem(8.0))
                            .child(
                                Button::new(
                                    "telnet-settings-open-telnet",
                                    view.msg(TelnetKey::SettingsOpenTelnet),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Sm)
                                .icon(ICON_TELNET_PATH)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    open_t_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            TelnetUiMsg::OpenDialog(TransportMode::Telnet),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                Button::new(
                                    "telnet-settings-open-tcp",
                                    view.msg(TelnetKey::SettingsOpenRawTcp),
                                    ct,
                                )
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .icon(IconName::Plug)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    open_r_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            TelnetUiMsg::OpenDialog(TransportMode::RawTcp),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            );

        Some(page.into_any_element())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "labeled text input helper takes id, label, edit state, placeholder, focus state, style flags, view, and action sink"
)]
fn render_labeled_input(
    id: &'static str,
    label: impl Into<SharedString>,
    state: &TextEditState,
    placeholder: impl Into<SharedString>,
    focus: TelnetInputFocus,
    active_focus: Option<TelnetInputFocus>,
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
                focus_sink(ACTIONS.message(TelnetUiMsg::FocusInput(Some(focus))), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                sel_sink(
                    ACTIONS.message(TelnetUiMsg::SetSelection {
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
    fn telnet_draft_validation_mode_switching_and_hex_send_work() {
        let (_domain, mut ui) = crate::create_plugin_pair();

        // Empty host fails validation
        let actions = ui.handle_ui_msg(TelnetUiMsg::ConnectDraft);
        assert_eq!(
            ui.draft.validation_error,
            Some("telnet.dialog.err_host_required")
        );
        assert!(!actions.iter().any(|a| matches!(a, HostAction::OpenTab(_))));

        // Switch mode to Raw TCP -> default port switches 23 -> 6379
        ui.handle_ui_msg(TelnetUiMsg::SetDraftMode(TransportMode::RawTcp));
        assert_eq!(ui.draft.port.text(), "6379");

        ui.draft.host.set_text("127.0.0.1");
        let save_actions = ui.handle_ui_msg(TelnetUiMsg::SaveDraft);
        assert!(
            save_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.shared.read().config.hosts.len(), 1);

        let conn_actions = ui.handle_ui_msg(TelnetUiMsg::ConnectDraft);
        assert!(
            conn_actions
                .iter()
                .any(|a| matches!(a, HostAction::OpenTab(t) if t.transport_id == TCP_TRANSPORT_ID))
        );

        // Hex send validation
        let sid = SessionId::new();
        ui.hex_send_input.set_text("50 49 4E 47 0D 0A");
        let ok_actions = ui.handle_ui_msg(TelnetUiMsg::SubmitHexSend { session_id: sid });
        assert!(ui.hex_send_error.is_none());
        assert_eq!(ui.hex_last_sent, Some(6));
        assert!(
            ok_actions
                .iter()
                .any(|a| matches!(a, HostAction::SendTransportControl { .. }))
        );

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_TELNET);
        assert_eq!(tabs[0].label, TelnetKey::SettingsTabLabel.key());
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
        );

        let reg = pawsh_core::I18nRegistry::with_locale(pawsh_core::Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        assert_eq!(
            pawsh_ui::I18nUiExt::resolve_settings_tab_label(reg.snapshot().as_ref(), &tabs[0])
                .as_str(),
            "Telnet / TCP"
        );
    }

    #[test]
    fn telnet_edit_delete_commands_preserve_metadata_and_reset_draft() {
        use crate::quick_connect::TelnetQuickConnectProvider;
        use pawsh_plugin_api::QuickConnectProvider;

        let (_domain, mut ui) = crate::create_plugin_pair();
        let mut host = TelnetProfile::telnet("sw-core.lan", 2323);
        host.name = "Core Switch".to_string();
        host.favorite = true;
        host.color_tag = Some("#F59E0B".to_string());
        let hid = host.id.clone();
        {
            let mut st = ui.shared.write();
            st.active = true;
            st.upsert_host(host);
        }

        let qc = TelnetQuickConnectProvider::new(Arc::clone(&ui.shared));
        let direct = qc
            .parse_direct_target("telnet://10.0.0.5:23")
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

        let open_actions = ui.handle_ui_msg(TelnetUiMsg::OpenEditDialog(hid.clone()));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_TELNET_CONNECT
        )));
        assert_eq!(ui.draft.editing_id.as_deref(), Some(hid.as_str()));
        assert_eq!(ui.draft.name.text(), "Core Switch");
        assert_eq!(ui.draft.host.text(), "sw-core.lan");
        assert_eq!(ui.draft.port.text(), "2323");

        ui.draft.name.set_text("Core Switch v2".to_string());
        let _ = ui.handle_ui_msg(TelnetUiMsg::SaveDraft);
        let _ = ui.handle_ui_msg(TelnetUiMsg::SaveDraft);
        assert_eq!(ui.shared.read().config.hosts.len(), 1);
        let updated = ui.shared.read().config.hosts[0].clone();
        assert_eq!(updated.id, hid);
        assert_eq!(updated.name, "Core Switch v2");
        assert!(updated.favorite);
        assert_eq!(updated.color_tag.as_deref(), Some("#F59E0B"));

        let del_actions = ui.handle_ui_msg(TelnetUiMsg::DeleteHost(hid));
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.shared.read().config.hosts.len(), 0);
        assert!(ui.draft.editing_id.is_none());
    }

    #[test]
    fn hex_send_blurs_on_pane_and_tab_change_and_gates_on_overlays() {
        let (_domain, mut ui) = crate::create_plugin_pair();
        ui.shared.write().active = true;

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::motion::MotionPolicy::instant();
        let session = pawsh_ui::SessionSummary {
            id: SessionId::new(),
            title: "10.0.0.1:23".to_string(),
            target: pawsh_core::SessionTarget::custom(TELNET_TRANSPORT_ID, "10.0.0.1:23", &())
                .expect("telnet session target"),
            detail_text: None,
            connection_state: pawsh_core::ConnectionState::Connected,
            size: pawsh_core::TerminalSize::default(),
        };
        let other_overlay = OverlayId::from("pawsh.command_palette.modal");
        let popover_id = OverlayId::from("pawsh.themes.popover");

        let make_view =
            |settings_open: bool, overlay_open: bool, popover_open: bool| WorkspaceRenderView {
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
                active_session: Some(&session),
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
                active_overlay: overlay_open.then_some(&other_overlay),
                active_popover: popover_open.then_some(&popover_id),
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

        // Focus HexSend bar input
        ui.focused_input = Some(TelnetInputFocus::HexSend);
        assert!(ui.wants_input(&make_view(false, false, false)));
        assert!(!ui.wants_input(&make_view(true, false, false)));
        assert!(!ui.wants_input(&make_view(false, true, false)));
        assert!(!ui.wants_input(&make_view(false, false, true)));

        // ActivePaneChanged blurs HexSend and notifies UI
        let pane_actions =
            ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
        assert_eq!(ui.focused_input, None);
        assert!(
            pane_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert!(!ui.wants_input(&make_view(false, false, false)));

        // ActiveTabChanged blurs HexSend and notifies UI
        ui.focused_input = Some(TelnetInputFocus::HexSend);
        let tab_actions =
            ui.process_host_event(&HostEvent::ActiveTabChanged(pawsh_core::TabId::new()));
        assert_eq!(ui.focused_input, None);
        assert!(
            tab_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        // Modal draft field focus is NOT disturbed by pane/tab change
        ui.focused_input = Some(TelnetInputFocus::DraftHost);
        let modal_actions =
            ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
        assert_eq!(ui.focused_input, Some(TelnetInputFocus::DraftHost));
        assert!(modal_actions.is_empty());
    }
}
