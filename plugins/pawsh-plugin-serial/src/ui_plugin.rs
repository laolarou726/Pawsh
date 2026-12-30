//! GPUI 0.3 [`UiPlugin`] companion for `pawsh.serial`:
//! - Frosted Z5 Serial Connection & Profiles modal (`pawsh.serial.panel`)
//! - Live Serial session bottom accessory bar (Hex View, DTR/RTS toggles, Local Echo, Break,
//!   and validated Hex Send input bar)
//! - Status bar indicators (`COM3 · 115200 8N1`, `HEX`, `DTR`, `RTS`)
//! - Preferences tab (`serial`) for default baud/framing/signal preferences

use crate::config::{
    DataBits, FlowControl, LineEnding, Parity, SERIAL_TRANSPORT_ID, STANDARD_BAUD_RATES,
    SerialProfile, StopBits, normalize_port_name, validate_baud_rate,
};
use crate::hex::{HexParseError, parse_hex_send};
use crate::i18n::SerialKey;
use crate::plugin::{SerialSharedState, serial_capabilities};
use crate::transport::{SerialPluginEvent, SerialTransportControl};
use crate::xymodem::XyModemProtocol;
use crate::{
    CMD_CANCEL_TRANSFER, CMD_CONFIGURE_PORT_PREFIX, CMD_DELETE_PROFILE_PREFIX,
    CMD_EDIT_PROFILE_PREFIX, CMD_OPEN_PANEL, CMD_REFRESH_PORTS, CMD_TOGGLE_DTR,
    CMD_TOGGLE_HEX_MODE, CMD_TOGGLE_RTS, ICON_SERIAL_PATH, OVERLAY_SERIAL_PANEL, PLUGIN_ID,
    TAB_SERIAL,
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
    TextEditOutcome, TextEditState, TextInput, ToggleRow, Tone,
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

const DRAFT_FIELDS: &[SerialInputFocus] = &[
    SerialInputFocus::DraftPort,
    SerialInputFocus::DraftBaud,
    SerialInputFocus::DraftName,
];

/// Identifies which text input inside `pawsh.serial` owns keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SerialInputFocus {
    DraftName,
    DraftPort,
    DraftBaud,
    HexSend,
}

/// Editable draft state backing the Serial Connection modal.
#[derive(Clone, Debug)]
pub struct SerialDraftState {
    pub editing_id: Option<String>,
    pub name: TextEditState,
    pub port: TextEditState,
    pub baud: TextEditState,
    pub data_bits: DataBits,
    pub stop_bits: StopBits,
    pub parity: Parity,
    pub flow_control: FlowControl,
    pub line_ending: LineEnding,
    pub dtr_on_open: bool,
    pub rts_on_open: bool,
    pub hex_view: bool,
    pub local_echo: bool,
    pub validation_error: Option<&'static str>,
}

impl Default for SerialDraftState {
    fn default() -> Self {
        Self {
            editing_id: None,
            name: TextEditState::default(),
            port: TextEditState::default(),
            baud: TextEditState::new("115200"),
            data_bits: DataBits::Eight,
            stop_bits: StopBits::One,
            parity: Parity::None,
            flow_control: FlowControl::None,
            line_ending: LineEnding::CrLf,
            dtr_on_open: true,
            rts_on_open: true,
            hex_view: false,
            local_echo: false,
            validation_error: None,
        }
    }
}

impl SerialDraftState {
    pub fn from_defaults(cfg: &crate::config::SerialPluginConfig) -> Self {
        Self {
            editing_id: None,
            name: TextEditState::default(),
            port: TextEditState::default(),
            baud: TextEditState::new(cfg.default_baud_rate.to_string()),
            data_bits: cfg.default_data_bits,
            stop_bits: cfg.default_stop_bits,
            parity: cfg.default_parity,
            flow_control: cfg.default_flow_control,
            line_ending: cfg.default_line_ending,
            dtr_on_open: cfg.default_dtr_on_open,
            rts_on_open: cfg.default_rts_on_open,
            hex_view: cfg.default_hex_view,
            local_echo: cfg.default_local_echo,
            validation_error: None,
        }
    }

    pub fn load_profile(&mut self, profile: &SerialProfile) {
        self.editing_id = Some(profile.id.clone());
        self.name.set_text(profile.name.clone());
        self.port.set_text(profile.port.clone());
        self.baud.set_text(profile.baud_rate.to_string());
        self.data_bits = profile.data_bits;
        self.stop_bits = profile.stop_bits;
        self.parity = profile.parity;
        self.flow_control = profile.flow_control;
        self.line_ending = profile.line_ending;
        self.dtr_on_open = profile.dtr_on_open;
        self.rts_on_open = profile.rts_on_open;
        self.hex_view = profile.hex_view;
        self.local_echo = profile.local_echo;
        self.validation_error = None;
    }

    pub fn build_profile(&mut self) -> Result<SerialProfile, &'static str> {
        self.build_profile_with_existing(None)
    }

    pub fn build_profile_with_existing(
        &mut self,
        existing: Option<&SerialProfile>,
    ) -> Result<SerialProfile, &'static str> {
        let port = normalize_port_name(self.port.text());
        if port.is_empty() {
            let key = SerialKey::PanelErrPortRequired.key();
            self.validation_error = Some(key);
            return Err(key);
        }
        let baud = self
            .baud
            .text()
            .trim()
            .parse::<u32>()
            .ok()
            .and_then(|b| validate_baud_rate(b).ok())
            .ok_or(SerialKey::PanelErrBaudInvalid.key())
            .inspect_err(|err| {
                self.validation_error = Some(*err);
            })?;

        self.validation_error = None;
        Ok(SerialProfile {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: self.name.text().trim().to_string(),
            port,
            baud_rate: baud,
            data_bits: self.data_bits,
            stop_bits: self.stop_bits,
            parity: self.parity,
            flow_control: self.flow_control,
            dtr_on_open: self.dtr_on_open,
            rts_on_open: self.rts_on_open,
            hex_view: self.hex_view,
            local_echo: self.local_echo,
            line_ending: self.line_ending,
            favorite: existing.is_some_and(|p| p.favorite),
            color_tag: existing.and_then(|p| p.color_tag.clone()),
        })
    }
}

/// Plugin-private UI messages dispatched via [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum SerialUiMsg {
    OpenPanel,
    OpenEditPanel(String),
    OpenConfigurePort(String),
    ResetDraft,
    ClosePanel,
    RefreshPorts,
    PickDiscoveredPort(String),
    FocusInput(Option<SerialInputFocus>),
    SetSelection {
        focus: SerialInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetDraftBaud(u32),
    SetDraftDataBits(DataBits),
    SetDraftStopBits(StopBits),
    SetDraftParity(Parity),
    SetDraftFlow(FlowControl),
    SetDraftLineEnding(LineEnding),
    ToggleDraftDtr,
    ToggleDraftRts,
    ToggleDraftHexView,
    ToggleDraftLocalEcho,
    SaveDraft,
    ConnectDraft,
    ConnectProfile(SerialProfile),
    EditProfile(SerialProfile),
    DeleteProfile(String),
    // Live session toolbar actions
    SendControl {
        session_id: SessionId,
        control: SerialTransportControl,
    },
    SubmitHexSend {
        session_id: SessionId,
    },
    ClearHexSend,
    SetTransferProtocol(XyModemProtocol),
    // Settings tab actions
    SetDefaultBaud(u32),
    SetDefaultDataBits(DataBits),
    SetDefaultParity(Parity),
    SetDefaultStopBits(StopBits),
    SetDefaultFlow(FlowControl),
    SetDefaultDtr(bool),
    SetDefaultRts(bool),
    SetDefaultHexView(bool),
}

/// GPUI foreground-thread UI plugin companion to [`crate::SerialPlugin`].
pub struct SerialUiPlugin {
    shared: Arc<RwLock<SerialSharedState>>,
    draft: SerialDraftState,
    hex_send_input: TextEditState,
    hex_send_error: Option<HexParseError>,
    hex_last_sent: Option<usize>,
    focused_input: Option<SerialInputFocus>,
    transfer_protocol: XyModemProtocol,
}

impl SerialUiPlugin {
    pub fn new(shared: Arc<RwLock<SerialSharedState>>) -> Self {
        let draft = SerialDraftState::from_defaults(&shared.read().config);
        Self {
            shared,
            draft,
            hex_send_input: TextEditState::default(),
            hex_send_error: None,
            hex_last_sent: None,
            focused_input: None,
            transfer_protocol: XyModemProtocol::XmodemCrc,
        }
    }

    fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().config.clone();
        ACTIONS.save_config(cfg.to_toml_value())
    }

    fn focused_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focused_input? {
            SerialInputFocus::DraftName => Some(&mut self.draft.name),
            SerialInputFocus::DraftPort => Some(&mut self.draft.port),
            SerialInputFocus::DraftBaud => Some(&mut self.draft.baud),
            SerialInputFocus::HexSend => Some(&mut self.hex_send_input),
        }
    }

    fn focused_edit(&self) -> Option<&TextEditState> {
        match self.focused_input? {
            SerialInputFocus::DraftName => Some(&self.draft.name),
            SerialInputFocus::DraftPort => Some(&self.draft.port),
            SerialInputFocus::DraftBaud => Some(&self.draft.baud),
            SerialInputFocus::HexSend => Some(&self.hex_send_input),
        }
    }

    fn handle_ui_msg(&mut self, msg: SerialUiMsg) -> Vec<HostAction> {
        match msg {
            SerialUiMsg::OpenPanel => {
                {
                    let mut st = self.shared.write();
                    st.refresh_ports();
                    self.draft = SerialDraftState::from_defaults(&st.config);
                    if let Some(first) = st.discovered_ports.first() {
                        self.draft.port.set_text(first.port.clone());
                    }
                }
                self.focused_input = Some(SerialInputFocus::DraftPort);
                vec![
                    ACTIONS.open_overlay(OVERLAY_SERIAL_PANEL),
                    HostAction::NotifyPluginUi,
                ]
            }
            SerialUiMsg::OpenEditPanel(id) => {
                let found = {
                    let mut st = self.shared.write();
                    st.refresh_ports();
                    st.config.profiles.iter().find(|p| p.id == id).cloned()
                };
                if let Some(profile) = found {
                    self.draft.load_profile(&profile);
                    self.focused_input = Some(SerialInputFocus::DraftName);
                    vec![
                        ACTIONS.open_overlay(OVERLAY_SERIAL_PANEL),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    self.handle_ui_msg(SerialUiMsg::OpenPanel)
                }
            }
            SerialUiMsg::OpenConfigurePort(port) => {
                {
                    let mut st = self.shared.write();
                    st.refresh_ports();
                    let cfg = st.config.clone();
                    self.draft = SerialDraftState::from_defaults(&cfg);
                    self.draft.port.set_text(port);
                }
                self.focused_input = Some(SerialInputFocus::DraftName);
                vec![
                    ACTIONS.open_overlay(OVERLAY_SERIAL_PANEL),
                    HostAction::NotifyPluginUi,
                ]
            }
            SerialUiMsg::ResetDraft => {
                let cfg = self.shared.read().config.clone();
                self.draft = SerialDraftState::from_defaults(&cfg);
                self.focused_input = Some(SerialInputFocus::DraftPort);
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::ClosePanel => {
                self.focused_input = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SerialUiMsg::RefreshPorts => {
                self.shared.write().refresh_ports();
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::PickDiscoveredPort(port) => {
                self.draft.port.set_text(port);
                self.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::FocusInput(focus) => {
                self.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetSelection {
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
            SerialUiMsg::SetDraftBaud(baud) => {
                self.draft.baud.set_text(baud.to_string());
                self.draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDraftDataBits(db) => {
                self.draft.data_bits = db;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDraftStopBits(sb) => {
                self.draft.stop_bits = sb;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDraftParity(parity) => {
                self.draft.parity = parity;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDraftFlow(flow) => {
                self.draft.flow_control = flow;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDraftLineEnding(eol) => {
                self.draft.line_ending = eol;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::ToggleDraftDtr => {
                self.draft.dtr_on_open = !self.draft.dtr_on_open;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::ToggleDraftRts => {
                self.draft.rts_on_open = !self.draft.rts_on_open;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::ToggleDraftHexView => {
                self.draft.hex_view = !self.draft.hex_view;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::ToggleDraftLocalEcho => {
                self.draft.local_echo = !self.draft.local_echo;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SaveDraft => {
                let existing = self.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .profiles
                        .iter()
                        .find(|p| p.id == id)
                        .cloned()
                });
                match self.draft.build_profile_with_existing(existing.as_ref()) {
                    Ok(profile) => {
                        let saved_id = profile.id.clone();
                        self.shared.write().upsert_profile(profile);
                        self.draft.editing_id = Some(saved_id);
                        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                    }
                    Err(_) => vec![HostAction::NotifyPluginUi],
                }
            }
            SerialUiMsg::ConnectDraft => {
                let existing = self.draft.editing_id.as_deref().and_then(|id| {
                    self.shared
                        .read()
                        .config
                        .profiles
                        .iter()
                        .find(|p| p.id == id)
                        .cloned()
                });
                match self.draft.build_profile_with_existing(existing.as_ref()) {
                    Ok(profile) => {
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
            SerialUiMsg::ConnectProfile(profile) => {
                self.focused_input = None;
                vec![
                    HostAction::CloseOverlay,
                    HostAction::CloseSettings,
                    HostAction::OpenTab(profile.to_session_target()),
                    HostAction::NotifyPluginUi,
                ]
            }
            SerialUiMsg::EditProfile(profile) => {
                self.draft.load_profile(&profile);
                self.focused_input = Some(SerialInputFocus::DraftName);
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::DeleteProfile(id) => {
                let removed = self.shared.write().delete_profile(&id);
                if self.draft.editing_id.as_deref() == Some(id.as_str()) {
                    let cfg = self.shared.read().config.clone();
                    self.draft = SerialDraftState::from_defaults(&cfg);
                }
                if removed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SerialUiMsg::SendControl {
                session_id,
                control,
            } => vec![
                HostAction::SendTransportControl {
                    session_id,
                    control: control.into_transport_control(),
                },
                HostAction::NotifyPluginUi,
            ],
            SerialUiMsg::SubmitHexSend { session_id } => {
                match parse_hex_send(self.hex_send_input.text()) {
                    Ok(bytes) => {
                        let count = bytes.len();
                        self.hex_send_error = None;
                        self.hex_last_sent = Some(count);
                        vec![
                            HostAction::SendTransportControl {
                                session_id,
                                control: SerialTransportControl::SendRawHexBytes(bytes)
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
            SerialUiMsg::ClearHexSend => {
                self.hex_send_input.clear();
                self.hex_send_error = None;
                self.hex_last_sent = None;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetTransferProtocol(proto) => {
                self.transfer_protocol = proto;
                vec![HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultBaud(baud) => {
                self.shared.write().config.default_baud_rate = baud;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultDataBits(db) => {
                self.shared.write().config.default_data_bits = db;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultParity(p) => {
                self.shared.write().config.default_parity = p;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultStopBits(sb) => {
                self.shared.write().config.default_stop_bits = sb;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultFlow(flow) => {
                self.shared.write().config.default_flow_control = flow;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultDtr(v) => {
                self.shared.write().config.default_dtr_on_open = v;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultRts(v) => {
                self.shared.write().config.default_rts_on_open = v;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SerialUiMsg::SetDefaultHexView(v) => {
                self.shared.write().config.default_hex_view = v;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
        }
    }

    fn active_serial_session_id(view: &WorkspaceRenderView<'_>) -> Option<SessionId> {
        view.active_session
            .filter(|s| s.target.transport_id == SERIAL_TRANSPORT_ID)
            .map(|s| s.id)
    }

    fn hex_send_bar_interactive(&self, view: &WorkspaceRenderView<'_>) -> bool {
        !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
            && self.focused_input == Some(SerialInputFocus::HexSend)
            && Self::active_serial_session_id(view).is_some()
    }

    pub(crate) fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_)
                if self.focused_input == Some(SerialInputFocus::HexSend) =>
            {
                self.focused_input = None;
                self.hex_send_input.collapse_selection();
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionTransportEvent(ev) => {
                if let Some(serial_ev) = SerialPluginEvent::from_plugin_event(ev) {
                    let mut st = self.shared.write();
                    if !st.active {
                        return Vec::new();
                    }
                    match serial_ev {
                        SerialPluginEvent::StatusUpdated(status) => {
                            st.live_sessions.insert(ev.session_id, status);
                        }
                        SerialPluginEvent::TransferProgress(prog) => {
                            st.active_transfers.insert(ev.session_id, prog);
                        }
                        SerialPluginEvent::TransferFinished(outcome) => {
                            st.active_transfers.remove(&ev.session_id);
                            st.last_transfer_outcomes.insert(ev.session_id, outcome);
                        }
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn render_panel_modal(
        &self,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> AnyElement {
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let (discovered, saved) = {
            let st = self.shared.read();
            (st.discovered_ports.clone(), st.config.profiles.clone())
        };

        let card_w = 580.0_f32;
        let modal_max_h = 680.0_f32;

        let dismiss_sink = Rc::clone(sink);
        let cancel_sink = Rc::clone(sink);
        let save_sink = Rc::clone(sink);
        let connect_sink = Rc::clone(sink);
        let refresh_sink = Rc::clone(sink);

        // Discovered OS ports row
        let mut ports_wrap = div().w_full().flex().flex_wrap().gap(px(6.0));
        if discovered.is_empty() {
            ports_wrap = ports_wrap.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(SerialKey::PanelNoPorts)),
            );
        } else {
            for (idx, item) in discovered.iter().enumerate() {
                let port_name = item.port.clone();
                let is_selected = self
                    .draft
                    .port
                    .text()
                    .trim()
                    .eq_ignore_ascii_case(&port_name);
                let label = if let Some(ref desc) = item.description {
                    format!("{port_name} ({desc})")
                } else {
                    port_name.clone()
                };
                let pick_sink = Rc::clone(sink);
                ports_wrap = ports_wrap.child(
                    Chip::new(("serial-disc-port", idx), label, ct)
                        .active(is_selected)
                        .bordered(true)
                        .max_width(240.0)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            pick_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SerialUiMsg::PickDiscoveredPort(port_name.clone()),
                                ),
                                w,
                                cx,
                            );
                        }),
                );
            }
        }

        // Baud rate preset chips
        let current_baud = self.draft.baud.text().trim().parse::<u32>().ok();
        let mut baud_chips = div().w_full().flex().flex_wrap().gap(px(5.0));
        for &rate in STANDARD_BAUD_RATES {
            let pick_sink = Rc::clone(sink);
            baud_chips = baud_chips.child(
                Chip::new(("serial-baud-preset", rate as usize), rate.to_string(), ct)
                    .active(current_baud == Some(rate))
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        pick_sink(
                            HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::SetDraftBaud(rate)),
                            w,
                            cx,
                        );
                    }),
            );
        }

        // Framing controls
        let db_sink = Rc::clone(sink);
        let data_bits_seg = SegmentedControl::new(
            "serial-draft-databits",
            DataBits::ALL
                .iter()
                .map(|d| SegmentedItem::new(d.label()))
                .collect(),
            self.draft.data_bits.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            db_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SerialUiMsg::SetDraftDataBits(DataBits::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let sb_sink = Rc::clone(sink);
        let stop_bits_seg = SegmentedControl::new(
            "serial-draft-stopbits",
            StopBits::ALL
                .iter()
                .map(|s| SegmentedItem::new(s.label()))
                .collect(),
            self.draft.stop_bits.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            sb_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SerialUiMsg::SetDraftStopBits(StopBits::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let parity_sink = Rc::clone(sink);
        let parity_seg = SegmentedControl::new(
            "serial-draft-parity",
            vec![
                SegmentedItem::new(view.msg(CoreKey::CommonNone)),
                SegmentedItem::new(view.msg(SerialKey::PanelParityOdd)),
                SegmentedItem::new(view.msg(SerialKey::PanelParityEven)),
            ],
            self.draft.parity.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            parity_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SerialUiMsg::SetDraftParity(Parity::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let flow_sink = Rc::clone(sink);
        let flow_seg = SegmentedControl::new(
            "serial-draft-flow",
            vec![
                SegmentedItem::new(view.msg(CoreKey::CommonNone)),
                SegmentedItem::new(view.msg(SerialKey::PanelFlowHardware)),
                SegmentedItem::new(view.msg(SerialKey::PanelFlowSoftware)),
            ],
            self.draft.flow_control.index(),
            ct,
        )
        .size(ControlSize::Xs)
        .motion(motion)
        .on_change(move |idx, w, cx| {
            flow_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SerialUiMsg::SetDraftFlow(FlowControl::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        let eol_sink = Rc::clone(sink);
        let eol_seg = SegmentedControl::new(
            "serial-draft-eol",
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
                    SerialUiMsg::SetDraftLineEnding(LineEnding::from_index(idx)),
                ),
                w,
                cx,
            );
        });

        // Saved profiles section
        let mut saved_col = div().w_full().flex().flex_col().gap(px(4.0));
        if saved.is_empty() {
            saved_col = saved_col.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(SerialKey::PanelNoSaved)),
            );
        } else {
            for (idx, prof) in saved.into_iter().enumerate() {
                let p_conn = prof.clone();
                let p_edit = prof.clone();
                let p_del = prof.id.clone();
                let c_sink = Rc::clone(sink);
                let e_sink = Rc::clone(sink);
                let d_sink = Rc::clone(sink);
                let is_row_editing = self.draft.editing_id.as_deref() == Some(prof.id.as_str());
                saved_col = saved_col.child(
                    ListRow::new(("serial-saved-row", idx), prof.display_name(), ct)
                        .subtitle(prof.display_subtitle())
                        .icon(ICON_SERIAL_PATH)
                        .selected(is_row_editing)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            c_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SerialUiMsg::ConnectProfile(p_conn.clone()),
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
                                .child(
                                    IconButton::new(("serial-edit-btn", idx), IconName::Edit, ct)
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
                                                    SerialUiMsg::EditProfile(p_edit.clone()),
                                                ),
                                                w,
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    IconButton::new(("serial-del-btn", idx), IconName::Trash, ct)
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
                                                    SerialUiMsg::DeleteProfile(p_del.clone()),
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

        let editing_profile_id = self.draft.editing_id.clone();
        let is_editing = editing_profile_id.is_some();
        let editing_subtitle = editing_profile_id.as_deref().map(|id| {
            let name = self.draft.name.text().trim();
            if name.is_empty() {
                let port = self.draft.port.text().trim();
                SharedString::from(if port.is_empty() {
                    id.to_string()
                } else {
                    port.to_string()
                })
            } else {
                SharedString::from(name.to_string())
            }
        });
        let new_sink = Rc::clone(sink);

        let dtr_sink = Rc::clone(sink);
        let rts_sink = Rc::clone(sink);
        let hex_sink = Rc::clone(sink);
        let echo_sink = Rc::clone(sink);

        let mut footer_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(8.0));
        if let Some(edit_id) = editing_profile_id {
            let del_sink = Rc::clone(sink);
            footer_row = footer_row.justify_between().child(
                Button::new("serial-modal-delete", view.msg(CoreKey::CommonDelete), ct)
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        del_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SerialUiMsg::DeleteProfile(edit_id.clone()),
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
                    Button::new("serial-modal-cancel", view.msg(CoreKey::CommonCancel), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            cancel_sink(
                                HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::ClosePanel),
                                w,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new(
                        "serial-modal-save",
                        view.msg(if is_editing {
                            SerialKey::PanelBtnUpdate
                        } else {
                            SerialKey::PanelBtnSave
                        }),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        save_sink(
                            HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::SaveDraft),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "serial-modal-connect",
                        view.msg(SerialKey::PanelBtnConnect),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Plug)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        connect_sink(
                            HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::ConnectDraft),
                            w,
                            cx,
                        );
                    }),
                ),
        );

        let mut modal = Modal::new("serial-connection-modal", ct)
            .width(card_w)
            .max_height(modal_max_h)
            .scrollable(true)
            .icon(ICON_SERIAL_PATH)
            .title(view.msg(if is_editing {
                SerialKey::PanelTitleEdit
            } else {
                SerialKey::PanelTitle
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
                    HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::ClosePanel),
                    w,
                    cx,
                );
            })
            .footer(footer_row);
        if is_editing {
            modal = modal.child(
                div().w_full().flex().justify_end().child(
                    Button::new("serial-draft-new", view.msg(SerialKey::PanelBtnNew), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            new_sink(
                                HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::ResetDraft),
                                w,
                                cx,
                            );
                        }),
                ),
            );
        }
        modal = modal
            // Discovered ports header + refresh
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(SectionHeader::new(
                        view.msg(SerialKey::PanelSecDiscovered),
                        ct,
                    ))
                    .child(
                        Button::new(
                            "serial-refresh-ports",
                            view.msg(SerialKey::PanelRefresh),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon(IconName::RefreshCw)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            refresh_sink(
                                HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::RefreshPorts),
                                w,
                                cx,
                            );
                        }),
                    ),
            )
            .child(ports_wrap)
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(
                view.msg(SerialKey::PanelSecConnection),
                ct,
            ))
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
                                "serial-input-port",
                                view.msg(SerialKey::PanelFieldPort),
                                &self.draft.port,
                                view.msg(SerialKey::PanelPlaceholderPort),
                                SerialInputFocus::DraftPort,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(SerialKey::PanelErrPortRequired.key()),
                                view,
                                sink,
                            )),
                    )
                    .child(
                        div()
                            .w(ui_rem(136.0))
                            .flex_shrink_0()
                            .child(render_labeled_input(
                                "serial-input-baud",
                                view.msg(SerialKey::PanelFieldBaud),
                                &self.draft.baud,
                                view.msg(SerialKey::PanelPlaceholderBaud),
                                SerialInputFocus::DraftBaud,
                                self.focused_input,
                                true,
                                self.draft.validation_error
                                    == Some(SerialKey::PanelErrBaudInvalid.key()),
                                view,
                                sink,
                            )),
                    ),
            )
            .child(baud_chips)
            .child(render_labeled_input(
                "serial-input-name",
                view.msg(SerialKey::PanelFieldName),
                &self.draft.name,
                view.msg(SerialKey::PanelPlaceholderName),
                SerialInputFocus::DraftName,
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
                    .child(div().flex_1().min_w(ui_rem(180.0)).child(labeled_field(
                        view.msg(SerialKey::PanelFieldDataBits),
                        data_bits_seg,
                        ct,
                    )))
                    .child(div().flex_1().min_w(ui_rem(140.0)).child(labeled_field(
                        view.msg(SerialKey::PanelFieldStopBits),
                        stop_bits_seg,
                        ct,
                    ))),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(div().flex_1().min_w(ui_rem(200.0)).child(labeled_field(
                        view.msg(SerialKey::PanelFieldParity),
                        parity_seg,
                        ct,
                    )))
                    .child(div().flex_1().min_w(ui_rem(220.0)).child(labeled_field(
                        view.msg(SerialKey::PanelFieldLineEnding),
                        eol_seg,
                        ct,
                    ))),
            )
            .child(labeled_field(
                view.msg(SerialKey::PanelFieldFlow),
                flow_seg,
                ct,
            ))
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(view.msg(SerialKey::PanelSecSignals), ct))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(ui_rem(16.0))
                            .child(
                                Checkbox::new(
                                    "serial-draft-dtr",
                                    self.draft.dtr_on_open,
                                    IconName::Check,
                                    ct,
                                )
                                .label(view.msg(SerialKey::PanelDtrOnOpen))
                                .motion(motion)
                                .on_toggle(move |w, cx| {
                                    dtr_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SerialUiMsg::ToggleDraftDtr,
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                Checkbox::new(
                                    "serial-draft-rts",
                                    self.draft.rts_on_open,
                                    IconName::Check,
                                    ct,
                                )
                                .label(view.msg(SerialKey::PanelRtsOnOpen))
                                .motion(motion)
                                .on_toggle(move |w, cx| {
                                    rts_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SerialUiMsg::ToggleDraftRts,
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .child(
                        Checkbox::new("serial-draft-hex", self.draft.hex_view, IconName::Check, ct)
                            .label(view.msg(SerialKey::PanelHexView))
                            .motion(motion)
                            .on_toggle(move |w, cx| {
                                hex_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::ToggleDraftHexView,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Checkbox::new(
                            "serial-draft-echo",
                            self.draft.local_echo,
                            IconName::Check,
                            ct,
                        )
                        .label(view.msg(SerialKey::PanelLocalEcho))
                        .motion(motion)
                        .on_toggle(move |w, cx| {
                            echo_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SerialUiMsg::ToggleDraftLocalEcho,
                                ),
                                w,
                                cx,
                            );
                        }),
                    ),
            );

        if let Some(err_key) = self.draft.validation_error {
            modal = modal.child(
                Banner::new("serial-draft-err", view.tr(err_key), ct)
                    .tone(Tone::Danger)
                    .motion(motion),
            );
        }

        modal = modal
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(view.msg(SerialKey::PanelSecSaved), ct))
            .child(saved_col);

        modal.into_any_element()
    }
}

impl UiPlugin for SerialUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        serial_capabilities()
    }

    fn priority(&self) -> i32 {
        55
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_TRANSPORT_INTERACTION
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay
            .is_some_and(|id| id.as_str() == OVERLAY_SERIAL_PANEL)
            || self.hex_send_bar_interactive(view)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.read().active {
            return Vec::new();
        }
        if let Ok(serial_msg) = msg.downcast::<SerialUiMsg>() {
            return self.handle_ui_msg(*serial_msg);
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
            CMD_OPEN_PANEL => self.handle_ui_msg(SerialUiMsg::OpenPanel),
            CMD_REFRESH_PORTS => self.handle_ui_msg(SerialUiMsg::RefreshPorts),
            CMD_TOGGLE_HEX_MODE => {
                if let Some(session_id) = Self::active_serial_session_id(view) {
                    self.handle_ui_msg(SerialUiMsg::SendControl {
                        session_id,
                        control: SerialTransportControl::ToggleHexView,
                    })
                } else {
                    let next = !self.shared.read().config.default_hex_view;
                    self.handle_ui_msg(SerialUiMsg::SetDefaultHexView(next))
                }
            }
            CMD_TOGGLE_DTR => {
                if let Some(session_id) = Self::active_serial_session_id(view) {
                    self.handle_ui_msg(SerialUiMsg::SendControl {
                        session_id,
                        control: SerialTransportControl::ToggleDtr,
                    })
                } else {
                    Vec::new()
                }
            }
            CMD_TOGGLE_RTS => {
                if let Some(session_id) = Self::active_serial_session_id(view) {
                    self.handle_ui_msg(SerialUiMsg::SendControl {
                        session_id,
                        control: SerialTransportControl::ToggleRts,
                    })
                } else {
                    Vec::new()
                }
            }
            CMD_CANCEL_TRANSFER => {
                if let Some(session_id) = Self::active_serial_session_id(view) {
                    self.handle_ui_msg(SerialUiMsg::SendControl {
                        session_id,
                        control: SerialTransportControl::CancelTransfer,
                    })
                } else {
                    Vec::new()
                }
            }
            other => {
                if let Some(id) = other.strip_prefix(CMD_EDIT_PROFILE_PREFIX) {
                    self.handle_ui_msg(SerialUiMsg::OpenEditPanel(id.to_string()))
                } else if let Some(id) = other.strip_prefix(CMD_DELETE_PROFILE_PREFIX) {
                    self.handle_ui_msg(SerialUiMsg::DeleteProfile(id.to_string()))
                } else if let Some(port) = other.strip_prefix(CMD_CONFIGURE_PORT_PREFIX) {
                    self.handle_ui_msg(SerialUiMsg::OpenConfigurePort(port.to_string()))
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
            .is_some_and(|id| id.as_str() == OVERLAY_SERIAL_PANEL);

        if modal_open {
            return match FormKeyDispatch::dispatch_keystroke(
                keystroke,
                self.focused_edit_mut(),
                false,
                cx,
            ) {
                FormKeyAction::Dismiss => Some(self.handle_ui_msg(SerialUiMsg::ClosePanel)),
                FormKeyAction::Submit => Some(self.handle_ui_msg(SerialUiMsg::ConnectDraft)),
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
            };
        }

        // Bottom Hex Send bar keyboard handling when focused
        if self.hex_send_bar_interactive(view)
            && let Some(session_id) = Self::active_serial_session_id(view)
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
                    Some(self.handle_ui_msg(SerialUiMsg::SubmitHexSend { session_id }))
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
            .is_some_and(|id| id.as_str() == OVERLAY_SERIAL_PANEL);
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
            .is_some_and(|id| id.as_str() == OVERLAY_SERIAL_PANEL);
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
        if overlay_id.as_str() != OVERLAY_SERIAL_PANEL {
            return None;
        }
        Some(self.render_panel_modal(view, sink))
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
        let Some(session_id) = Self::active_serial_session_id(view) else {
            return Vec::new();
        };

        let (status, active_xfer, last_outcome) = {
            let st = self.shared.read();
            (
                st.live_sessions.get(&session_id).cloned(),
                st.active_transfers.get(&session_id).cloned(),
                st.last_transfer_outcomes.get(&session_id).cloned(),
            )
        };
        let ct = &view.theme.components;
        let motion = view.effective_motion();

        let (hex_on, dtr_on, rts_on, echo_on, eol) = status
            .as_ref()
            .map_or((false, true, true, false, LineEnding::CrLf), |s| {
                (s.hex_view, s.dtr, s.rts, s.local_echo, s.line_ending)
            });

        let hex_sink = Rc::clone(sink);
        let dtr_sink = Rc::clone(sink);
        let rts_sink = Rc::clone(sink);
        let echo_sink = Rc::clone(sink);
        let eol_sink = Rc::clone(sink);
        let brk_sink = Rc::clone(sink);
        let send_sink = Rc::clone(sink);
        let focus_sink = Rc::clone(sink);
        let sel_sink = Rc::clone(sink);
        let clear_sink = Rc::clone(sink);

        let mut bar = div()
            .id("serial-live-toolbar")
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
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Chip::new("serial-bar-hex", view.msg(SerialKey::BarHexView), ct)
                            .active(hex_on)
                            .tone(if hex_on { Tone::Accent } else { Tone::Neutral })
                            .size(ControlSize::Xs)
                            .bordered(true)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                hex_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::ToggleHexView,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Chip::new("serial-bar-dtr", view.msg(SerialKey::BarDtr), ct)
                            .active(dtr_on)
                            .tone(if dtr_on { Tone::Success } else { Tone::Neutral })
                            .size(ControlSize::Xs)
                            .bordered(true)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                dtr_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::ToggleDtr,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Chip::new("serial-bar-rts", view.msg(SerialKey::BarRts), ct)
                            .active(rts_on)
                            .tone(if rts_on { Tone::Success } else { Tone::Neutral })
                            .size(ControlSize::Xs)
                            .bordered(true)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                rts_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::ToggleRts,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Chip::new("serial-bar-echo", view.msg(SerialKey::BarEcho), ct)
                            .active(echo_on)
                            .size(ControlSize::Xs)
                            .bordered(true)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                echo_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::ToggleLocalEcho,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Chip::new("serial-bar-eol", eol.label(), ct)
                            .size(ControlSize::Xs)
                            .bordered(true)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                eol_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::SetLineEnding(
                                                eol.next(),
                                            ),
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        Button::new("serial-bar-break", view.msg(SerialKey::BarBreak), ct)
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                brk_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SendControl {
                                            session_id,
                                            control: SerialTransportControl::SendBreak,
                                        },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        div().flex_1().min_w(px(140.0)).child(
                            TextInput::from_state(
                                "serial-hex-send-input",
                                &self.hex_send_input,
                                ct,
                            )
                            .size(ControlSize::Xs)
                            .monospace(true)
                            .focused(self.hex_send_bar_interactive(view))
                            .invalid(self.hex_send_error.is_some())
                            .placeholder(view.msg(SerialKey::BarHexPlaceholder))
                            .clear_icon(IconName::Close)
                            .motion(motion)
                            .on_focus(move |w, cx| {
                                focus_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::FocusInput(Some(SerialInputFocus::HexSend)),
                                    ),
                                    w,
                                    cx,
                                );
                            })
                            .on_selection_change(move |anchor, cursor, w, cx| {
                                sel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SetSelection {
                                            focus: SerialInputFocus::HexSend,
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
                                        SerialUiMsg::ClearHexSend,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        Button::new("serial-bar-send-hex", view.msg(SerialKey::BarSendHex), ct)
                            .variant(ButtonVariant::Subtle)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                send_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SerialUiMsg::SubmitHexSend { session_id },
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                    ),
            );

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
                    .child(view.fmt(SerialKey::bar_hex_sent(count))),
            );
        }

        bar = bar.child(crate::transfer_ui::render_serial_transfer_row(
            session_id,
            self.transfer_protocol,
            active_xfer.as_ref(),
            last_outcome.as_ref(),
            view,
            sink,
        ));

        vec![bar.into_any_element()]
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
        let Some(session_id) = Self::active_serial_session_id(view) else {
            return Vec::new();
        };
        let Some(status) = self.shared.read().live_sessions.get(&session_id).cloned() else {
            return Vec::new();
        };

        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let mut segments = Vec::new();

        segments.push(
            Badge::new(
                format!("{} · {} {}", status.port, status.baud_rate, status.framing),
                ct,
            )
            .tone(Tone::Accent)
            .into_any_element(),
        );

        if status.hex_view {
            let hex_sink = Rc::clone(sink);
            segments.push(
                Chip::new("serial-status-hex", view.msg(SerialKey::StatusHexBadge), ct)
                    .active(true)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        hex_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SerialUiMsg::SendControl {
                                    session_id,
                                    control: SerialTransportControl::ToggleHexView,
                                },
                            ),
                            w,
                            cx,
                        );
                    })
                    .into_any_element(),
            );
        }

        let dtr_sink = Rc::clone(sink);
        segments.push(
            Chip::new(
                "serial-status-dtr",
                view.msg(if status.dtr {
                    SerialKey::StatusDtrOn
                } else {
                    SerialKey::StatusDtrOff
                }),
                ct,
            )
            .active(status.dtr)
            .tone(if status.dtr {
                Tone::Success
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |w, cx| {
                dtr_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SerialUiMsg::SendControl {
                            session_id,
                            control: SerialTransportControl::ToggleDtr,
                        },
                    ),
                    w,
                    cx,
                );
            })
            .into_any_element(),
        );

        let rts_sink = Rc::clone(sink);
        segments.push(
            Chip::new(
                "serial-status-rts",
                view.msg(if status.rts {
                    SerialKey::StatusRtsOn
                } else {
                    SerialKey::StatusRtsOff
                }),
                ct,
            )
            .active(status.rts)
            .tone(if status.rts {
                Tone::Success
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |w, cx| {
                rts_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SerialUiMsg::SendControl {
                            session_id,
                            control: SerialTransportControl::ToggleRts,
                        },
                    ),
                    w,
                    cx,
                );
            })
            .into_any_element(),
        );

        segments
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SERIAL.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: SerialKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(ICON_SERIAL_PATH.to_string()),
            priority: 46,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_SERIAL, SerialKey::SettingsDefaultBaud.key())
                .with_section(SerialKey::SettingsSecDefaults.key())
                .with_keywords([
                    "9600", "19200", "38400", "57600", "115200", "230400", "460800", "921600",
                    "baud", "uart", "com port",
                ]),
            SettingsSearchItem::new(TAB_SERIAL, SerialKey::PanelFieldDataBits.key())
                .with_section(SerialKey::SettingsSecDefaults.key())
                .with_keywords([
                    SerialKey::PanelFieldParity.key(),
                    SerialKey::PanelFieldStopBits.key(),
                    SerialKey::SettingsDefaultFlow.key(),
                    "rts/cts",
                    "xon/xoff",
                    "odd",
                    "even",
                ]),
            SettingsSearchItem::new(TAB_SERIAL, SerialKey::SettingsDefaultDtrTitle.key())
                .with_section(SerialKey::SettingsSecDefaults.key())
                .with_keywords([
                    SerialKey::SettingsDefaultRtsTitle.key(),
                    SerialKey::SettingsDefaultHexTitle.key(),
                    "dtr",
                    "rts",
                    "hex",
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SERIAL {
            return None;
        }
        let cfg = self.shared.read().config.clone();
        let ct = &view.theme.components;
        let motion = view.effective_motion();

        let mut baud_row = div().w_full().flex().flex_wrap().gap(px(5.0));
        for &rate in STANDARD_BAUD_RATES {
            let b_sink = Rc::clone(sink);
            baud_row = baud_row.child(
                Chip::new(("serial-set-baud", rate as usize), rate.to_string(), ct)
                    .active(cfg.default_baud_rate == rate)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        b_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SerialUiMsg::SetDefaultBaud(rate),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }

        let db_sink = Rc::clone(sink);
        let p_sink = Rc::clone(sink);
        let sb_sink = Rc::clone(sink);
        let fl_sink = Rc::clone(sink);
        let dtr_sink = Rc::clone(sink);
        let rts_sink = Rc::clone(sink);
        let hex_sink = Rc::clone(sink);
        let open_sink = Rc::clone(sink);

        let mut profiles_col = div().w_full().flex().flex_col().gap(px(4.0));
        if cfg.profiles.is_empty() {
            profiles_col = profiles_col.child(
                div()
                    .text_size(ui_rem(11.5))
                    .text_color(ct.text_muted)
                    .child(view.msg(SerialKey::PanelNoSaved)),
            );
        } else {
            for (idx, prof) in cfg.profiles.iter().enumerate() {
                let p_row = prof.id.clone();
                let p_edit = prof.id.clone();
                let p_del = prof.id.clone();
                let r_sink = Rc::clone(sink);
                let e_sink = Rc::clone(sink);
                let d_sink = Rc::clone(sink);
                profiles_col = profiles_col.child(
                    ListRow::new(
                        ("serial-settings-profile-row", idx),
                        prof.display_name(),
                        ct,
                    )
                    .subtitle(prof.display_subtitle())
                    .icon(ICON_SERIAL_PATH)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        r_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SerialUiMsg::OpenEditPanel(p_row.clone()),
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
                            .child(
                                IconButton::new(
                                    ("serial-settings-profile-edit", idx),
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
                                            SerialUiMsg::OpenEditPanel(p_edit.clone()),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(
                                    ("serial-settings-profile-del", idx),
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
                                            SerialUiMsg::DeleteProfile(p_del.clone()),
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
                        SectionHeader::new(view.msg(SerialKey::PanelSecSaved), ct)
                            .trailing(cfg.profiles.len().to_string()),
                    )
                    .child(profiles_col),
            )
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(SectionHeader::new(
                        view.msg(SerialKey::SettingsSecDefaults),
                        ct,
                    ))
                    .child(
                        SettingsGroup::new(ct)
                            .motion(motion)
                            .child(
                                SettingRow::new(
                                    "serial-set-baud-row",
                                    view.msg(SerialKey::SettingsDefaultBaud),
                                    ct,
                                )
                                .stacked(true)
                                .control(baud_row)
                                .motion(motion),
                            )
                            .child(
                                SettingRow::new(
                                    "serial-set-db-row",
                                    view.msg(SerialKey::PanelFieldDataBits),
                                    ct,
                                )
                                .control(
                                    SegmentedControl::new(
                                        "serial-set-db",
                                        DataBits::ALL
                                            .iter()
                                            .map(|d| SegmentedItem::new(d.label()))
                                            .collect(),
                                        cfg.default_data_bits.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .compact()
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            db_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    SerialUiMsg::SetDefaultDataBits(
                                                        DataBits::from_index(idx),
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
                                    "serial-set-parity-row",
                                    view.msg(SerialKey::PanelFieldParity),
                                    ct,
                                )
                                .control(
                                    SegmentedControl::new(
                                        "serial-set-parity",
                                        vec![
                                            SegmentedItem::new(view.msg(CoreKey::CommonNone)),
                                            SegmentedItem::new(view.msg(SerialKey::PanelParityOdd)),
                                            SegmentedItem::new(
                                                view.msg(SerialKey::PanelParityEven),
                                            ),
                                        ],
                                        cfg.default_parity.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .compact()
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            p_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    SerialUiMsg::SetDefaultParity(
                                                        Parity::from_index(idx),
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
                                    "serial-set-sb-row",
                                    view.msg(SerialKey::PanelFieldStopBits),
                                    ct,
                                )
                                .control(
                                    SegmentedControl::new(
                                        "serial-set-sb",
                                        StopBits::ALL
                                            .iter()
                                            .map(|s| SegmentedItem::new(s.label()))
                                            .collect(),
                                        cfg.default_stop_bits.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .compact()
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            sb_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    SerialUiMsg::SetDefaultStopBits(
                                                        StopBits::from_index(idx),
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
                                    "serial-set-flow-row",
                                    view.msg(SerialKey::SettingsDefaultFlow),
                                    ct,
                                )
                                .stacked(true)
                                .control(
                                    SegmentedControl::new(
                                        "serial-set-flow",
                                        vec![
                                            SegmentedItem::new(view.msg(CoreKey::CommonNone)),
                                            SegmentedItem::new(
                                                view.msg(SerialKey::PanelFlowHardware),
                                            ),
                                            SegmentedItem::new(
                                                view.msg(SerialKey::PanelFlowSoftware),
                                            ),
                                        ],
                                        cfg.default_flow_control.index(),
                                        ct,
                                    )
                                    .size(ControlSize::Xs)
                                    .motion(motion)
                                    .on_change(
                                        move |idx, w, cx| {
                                            fl_sink(
                                                HostAction::plugin_message(
                                                    PLUGIN_ID,
                                                    SerialUiMsg::SetDefaultFlow(
                                                        FlowControl::from_index(idx),
                                                    ),
                                                ),
                                                w,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .motion(motion),
                            ),
                    )
                    .child(
                        SettingsGroup::new(ct)
                            .motion(motion)
                            .child(
                                ToggleRow::new(
                                    "serial-set-dtr",
                                    view.msg(SerialKey::SettingsDefaultDtrTitle),
                                    cfg.default_dtr_on_open,
                                    ct,
                                )
                                .motion(motion)
                                .on_toggle(move |w, cx| {
                                    dtr_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SerialUiMsg::SetDefaultDtr(!cfg.default_dtr_on_open),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                ToggleRow::new(
                                    "serial-set-rts",
                                    view.msg(SerialKey::SettingsDefaultRtsTitle),
                                    cfg.default_rts_on_open,
                                    ct,
                                )
                                .subtitle(view.msg(SerialKey::SettingsDefaultRtsDesc))
                                .motion(motion)
                                .on_toggle(move |w, cx| {
                                    rts_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SerialUiMsg::SetDefaultRts(!cfg.default_rts_on_open),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                ToggleRow::new(
                                    "serial-set-hex",
                                    view.msg(SerialKey::SettingsDefaultHexTitle),
                                    cfg.default_hex_view,
                                    ct,
                                )
                                .motion(motion)
                                .on_toggle(move |w, cx| {
                                    hex_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SerialUiMsg::SetDefaultHexView(!cfg.default_hex_view),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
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
                        view.msg(SerialKey::SettingsSecActions),
                        ct,
                    ))
                    .child(
                        Button::new(
                            "serial-settings-open-panel",
                            view.msg(SerialKey::SettingsOpenPanel),
                            ct,
                        )
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon(ICON_SERIAL_PATH)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            open_sink(
                                HostAction::plugin_message(PLUGIN_ID, SerialUiMsg::OpenPanel),
                                w,
                                cx,
                            );
                        }),
                    ),
            );

        Some(page.into_any_element())
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal serial form helper binds label, edit state, focus, validation, render view, and action sink"
)]
fn render_labeled_input(
    id: &'static str,
    label: impl Into<SharedString>,
    state: &TextEditState,
    placeholder: impl Into<SharedString>,
    focus: SerialInputFocus,
    active_focus: Option<SerialInputFocus>,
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
                focus_sink(ACTIONS.message(SerialUiMsg::FocusInput(Some(focus))), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                sel_sink(
                    ACTIONS.message(SerialUiMsg::SetSelection {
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
    fn serial_draft_validation_save_and_hex_send_messages_work() {
        let (_domain, mut ui) = crate::create_plugin_pair();

        // Empty port fails validation
        let actions = ui.handle_ui_msg(SerialUiMsg::ConnectDraft);
        assert_eq!(
            ui.draft.validation_error,
            Some("serial.panel.err_port_required")
        );
        assert!(!actions.iter().any(|a| matches!(a, HostAction::OpenTab(_))));

        // Set valid port & baud, save profile, then connect
        ui.handle_ui_msg(SerialUiMsg::PickDiscoveredPort("COM4".to_string()));
        ui.handle_ui_msg(SerialUiMsg::SetDraftBaud(230_400));
        ui.handle_ui_msg(SerialUiMsg::ToggleDraftHexView);
        let save_actions = ui.handle_ui_msg(SerialUiMsg::SaveDraft);
        assert!(
            save_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.shared.read().config.profiles.len(), 1);

        let conn_actions = ui.handle_ui_msg(SerialUiMsg::ConnectDraft);
        assert!(
            conn_actions.iter().any(
                |a| matches!(a, HostAction::OpenTab(t) if t.transport_id == SERIAL_TRANSPORT_ID)
            )
        );

        // Valid & invalid Hex Send submission
        let sid = SessionId::new();
        ui.hex_send_input.set_text("AA 55 01");
        let send_ok = ui.handle_ui_msg(SerialUiMsg::SubmitHexSend { session_id: sid });
        assert!(ui.hex_send_error.is_none());
        assert_eq!(ui.hex_last_sent, Some(3));
        assert!(
            send_ok
                .iter()
                .any(|a| matches!(a, HostAction::SendTransportControl { .. }))
        );

        ui.hex_send_input.set_text("ZZ");
        let send_err = ui.handle_ui_msg(SerialUiMsg::SubmitHexSend { session_id: sid });
        assert!(ui.hex_send_error.is_some());
        assert!(
            !send_err
                .iter()
                .any(|a| matches!(a, HostAction::SendTransportControl { .. }))
        );

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_SERIAL);
        assert_eq!(tabs[0].label, SerialKey::SettingsTabLabel.key());
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
        );

        let reg = pawsh_core::I18nRegistry::with_locale(pawsh_core::Locale::ZhCn);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        assert_eq!(
            pawsh_ui::I18nUiExt::resolve_settings_tab_label(reg.snapshot().as_ref(), &tabs[0])
                .as_str(),
            "串口"
        );
    }

    #[test]
    fn serial_edit_delete_and_configure_port_commands_work() {
        use crate::config::DiscoveredSerialPort;
        use crate::quick_connect::SerialQuickConnectProvider;
        use pawsh_plugin_api::QuickConnectProvider;

        let (_domain, mut ui) = crate::create_plugin_pair();
        let mut prof = SerialProfile::new("COM9", 115_200);
        prof.name = "UART Debug".to_string();
        prof.favorite = true;
        prof.color_tag = Some("#10B981".to_string());
        let pid = prof.id.clone();
        {
            let mut st = ui.shared.write();
            st.active = true;
            st.ports_discovered = true;
            st.upsert_profile(prof);
            st.discovered_ports.push(DiscoveredSerialPort {
                port: "COM12".to_string(),
                description: Some("USB Serial".to_string()),
            });
        }

        let qc = SerialQuickConnectProvider::new(Arc::clone(&ui.shared));
        let direct = qc
            .parse_direct_target("serial://COM5?baud=9600")
            .expect("direct serial");
        assert!(direct.edit_command.is_none());
        assert!(direct.delete_command.is_none());

        let entries = qc.search_entries("");
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0].edit_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_EDIT_PROFILE_PREFIX}{pid}").as_str())
        );
        assert_eq!(
            entries[0].delete_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_DELETE_PROFILE_PREFIX}{pid}").as_str())
        );
        assert_eq!(
            entries[1].edit_command.as_ref().map(CommandId::as_str),
            Some(format!("{CMD_CONFIGURE_PORT_PREFIX}COM12").as_str())
        );
        assert!(entries[1].delete_command.is_none());

        let open_actions = ui.handle_ui_msg(SerialUiMsg::OpenEditPanel(pid.clone()));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_SERIAL_PANEL
        )));
        assert_eq!(ui.draft.editing_id.as_deref(), Some(pid.as_str()));
        assert_eq!(ui.draft.name.text(), "UART Debug");
        assert_eq!(ui.draft.port.text(), "COM9");
        assert_eq!(ui.draft.baud.text(), "115200");

        ui.draft.name.set_text("UART Debug v2".to_string());
        let _ = ui.handle_ui_msg(SerialUiMsg::SaveDraft);
        let _ = ui.handle_ui_msg(SerialUiMsg::SaveDraft);
        assert_eq!(ui.shared.read().config.profiles.len(), 1);
        let updated = ui.shared.read().config.profiles[0].clone();
        assert_eq!(updated.id, pid);
        assert_eq!(updated.name, "UART Debug v2");
        assert!(updated.favorite);
        assert_eq!(updated.color_tag.as_deref(), Some("#10B981"));

        let del_actions = ui.handle_ui_msg(SerialUiMsg::DeleteProfile(pid));
        assert!(
            del_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.shared.read().config.profiles.len(), 0);
        assert!(ui.draft.editing_id.is_none());

        let cfg_actions = ui.handle_ui_msg(SerialUiMsg::OpenConfigurePort("COM12".to_string()));
        assert!(cfg_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_SERIAL_PANEL
        )));
        assert!(ui.draft.editing_id.is_none());
        assert_eq!(ui.draft.port.text(), "COM12");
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
            title: "COM3".to_string(),
            target: pawsh_core::SessionTarget::custom(SERIAL_TRANSPORT_ID, "COM3", &())
                .expect("serial session target"),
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
        ui.focused_input = Some(SerialInputFocus::HexSend);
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
        ui.focused_input = Some(SerialInputFocus::HexSend);
        let tab_actions =
            ui.process_host_event(&HostEvent::ActiveTabChanged(pawsh_core::TabId::new()));
        assert_eq!(ui.focused_input, None);
        assert!(
            tab_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        // Modal draft field focus is NOT disturbed by pane/tab change
        ui.focused_input = Some(SerialInputFocus::DraftPort);
        let modal_actions =
            ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
        assert_eq!(ui.focused_input, Some(SerialInputFocus::DraftPort));
        assert!(modal_actions.is_empty());
    }
}
