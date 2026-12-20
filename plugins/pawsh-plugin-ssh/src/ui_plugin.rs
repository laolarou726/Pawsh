//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.ssh"` contributing:
//! - `TitlebarSlot::Left` sidebar toggle button
//! - Collapsible animated `264px` SSH & Sessions sidebar
//! - `StatusAlign::Left` SSH reconnect chip for errored/disconnected SSH sessions
//! - Z5 modals: Host Editor (`pawsh.ssh.host_editor`), Host Key (`pawsh.ssh.host_key`),
//!   and Interactive Auth (`pawsh.ssh.auth`)
//! - Complete keyboard (`handle_key_down`) & clipboard paste (`handle_paste`) handling

use crate::auth_modals::{render_auth_modal, render_host_key_modal};
use crate::host_editor::render_host_editor_modal;
use crate::plugin::{SshPluginConfig, SshSharedState, ssh_capabilities};
use crate::quick_connect::build_quick_connect_profile;
use crate::sidebar::render_ssh_sidebar;
use crate::state::{InputOutcome, SidebarFilterCache, SshUiMessage, SshUiState};
use crate::{
    CLI_NO_SIDEBAR, CLI_OPEN_SIDEBAR, CMD_NEW_HOST, CMD_RECONNECT, CMD_TOGGLE_SIDEBAR,
    OVERLAY_AUTH, OVERLAY_HOST_EDITOR, OVERLAY_HOST_KEY, PLUGIN_ID,
};
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, px, rgba,
};
use parking_lot::RwLock;
use pawsh_core::{ConnectionState, PluginId, SessionId, SplitDirection};
use pawsh_plugin_api::{
    CommandId, HostAction, HostEvent, OverlayId, PluginCapabilities, StatusAlign, TitlebarSlot,
};
use pawsh_ssh::{
    AuthResponse, HostKeyDecision, SSH_TRANSPORT_ID, SshPluginEvent, SshTransportControl,
};
use pawsh_ui::{
    AnimatedPresence, GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, MotionPolicy,
    SidebarRenderOutput, UiPlugin, WorkspaceRenderView, render_icon,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// GPUI foreground-thread UI plugin companion to [`crate::SshPlugin`].
pub struct SshUiPlugin {
    shared: Arc<RwLock<SshSharedState>>,
    ui_state: SshUiState,
    sidebar_presence: AnimatedPresence,
    filter_cache: SidebarFilterCache,
}

impl SshUiPlugin {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        let initial_open = shared.read().sidebar_open;
        Self {
            shared,
            ui_state: SshUiState::new(),
            sidebar_presence: AnimatedPresence::new(initial_open, &MotionPolicy::instant()),
            filter_cache: SidebarFilterCache::new(),
        }
    }

    pub fn ui_state(&self) -> &SshUiState {
        &self.ui_state
    }

    pub fn filter_cache(&self) -> &SidebarFilterCache {
        &self.filter_cache
    }

    fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().to_config();
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg.to_toml_value(),
        }
    }

    fn toggle_sidebar(&mut self) -> Vec<HostAction> {
        let now_open = {
            let mut st = self.shared.write();
            st.sidebar_open = !st.sidebar_open;
            st.sidebar_open
        };
        self.sidebar_presence.set_open(now_open);
        if !now_open && matches!(self.ui_state.focused_input, Some(crate::SshInputFocus::SidebarFilter)) {
            self.ui_state.focused_input = None;
        }
        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
    }

    fn resolve_host_key(
        &mut self,
        session_id: SessionId,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Vec<HostAction> {
        let mut actions = vec![HostAction::SendTransportControl {
            session_id,
            control: SshTransportControl::HostKeyResponse {
                request_id,
                decision,
            }
            .into_transport_control(),
        }];

        if self.ui_state.advance_host_key_queue() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
        } else if self.ui_state.active_auth.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn resolve_auth(
        &mut self,
        session_id: SessionId,
        request_id: u64,
        response: AuthResponse,
    ) -> Vec<HostAction> {
        let mut actions = vec![HostAction::SendTransportControl {
            session_id,
            control: SshTransportControl::AuthResponse {
                request_id,
                response,
            }
            .into_transport_control(),
        }];

        if self.ui_state.advance_auth_queue() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
        } else if self.ui_state.active_host_key.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn apply_input_outcome(&mut self, outcome: InputOutcome) -> Vec<HostAction> {
        match outcome {
            InputOutcome::Repaint => vec![HostAction::NotifyPluginUi],
            InputOutcome::SaveHostDraft(profile) => {
                self.shared.write().upsert_saved_profile(*profile);
                vec![
                    HostAction::CloseOverlay,
                    self.persist_config_action(),
                    HostAction::NotifyPluginUi,
                ]
            }
            InputOutcome::CancelHostEditor => {
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            InputOutcome::ConnectQuickTarget(raw) => {
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    vec![
                        HostAction::OpenTab(profile.to_session_target()),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            InputOutcome::SubmitAuth {
                session_id,
                request_id,
                secret,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Submit(secret)),
            InputOutcome::CancelAuth {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            InputOutcome::RejectHostKey {
                session_id,
                request_id,
            } => self.resolve_host_key(session_id, request_id, HostKeyDecision::Reject),
        }
    }

    fn handle_ssh_message(&mut self, msg: SshUiMessage) -> Vec<HostAction> {
        match msg {
            SshUiMessage::ToggleSidebar => self.toggle_sidebar(),
            SshUiMessage::ConnectProfile(profile) => {
                vec![HostAction::OpenTab(profile.to_session_target())]
            }
            SshUiMessage::ConnectProfileInSplit(profile) => {
                vec![HostAction::SplitActive {
                    direction: SplitDirection::Vertical,
                    target: Some(profile.to_session_target()),
                }]
            }
            SshUiMessage::ConnectQuickTarget(raw) => {
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    vec![HostAction::OpenTab(profile.to_session_target())]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::OpenNewHostModal => {
                self.ui_state.open_new_host();
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::OpenEditHostModal(profile) => {
                self.ui_state.open_edit_host(&profile);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::DeleteProfile(profile_id) => {
                let deleted = self.shared.write().delete_saved_profile(&profile_id);
                let editing_deleted = self
                    .ui_state
                    .host_draft
                    .editing_profile_id
                    .as_ref()
                    .is_some_and(|id| id == &profile_id);
                let mut actions = Vec::new();
                if editing_deleted {
                    self.ui_state.close_host_editor();
                    actions.push(HostAction::CloseOverlay);
                }
                if deleted {
                    actions.push(self.persist_config_action());
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::SaveHostDraft(profile) => {
                self.shared.write().upsert_saved_profile(*profile);
                self.ui_state.close_host_editor();
                vec![
                    HostAction::CloseOverlay,
                    self.persist_config_action(),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CancelHostEditor => {
                self.ui_state.close_host_editor();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitHostKeyDecision {
                session_id,
                request_id,
                decision,
            } => self.resolve_host_key(session_id, request_id, decision),
            SshUiMessage::SubmitAuthResponse {
                session_id,
                request_id,
                secret,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Submit(secret)),
            SshUiMessage::CancelAuthPrompt {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            SshUiMessage::UpdateSidebarFilter(q) => {
                self.ui_state.sidebar_filter = q;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleAuthVisibility => {
                self.ui_state.auth_secret_visible = !self.ui_state.auth_secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleProfileFavorite(profile_id) => {
                if self.shared.write().toggle_favorite(&profile_id) {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::ReloadSshConfig => {
                self.shared.write().reload_ssh_config();
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::FocusInput(focus) => {
                self.ui_state.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftAuth(choice) => {
                self.ui_state.host_draft.auth = choice;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftFavorite => {
                self.ui_state.host_draft.favorite = !self.ui_state.host_draft.favorite;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftColorTag(tag) => {
                self.ui_state.host_draft.color_tag = tag;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftValidationError(err) => {
                self.ui_state.host_draft.validation_error = Some(err);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    pub(crate) fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(transport_event) => {
                let Some(ssh_event) = SshPluginEvent::from_plugin_event(transport_event) else {
                    return Vec::new();
                };
                match ssh_event {
                    SshPluginEvent::HostKeyChallenge(prompt) => {
                        if self.ui_state.enqueue_host_key(prompt) {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            Vec::new()
                        }
                    }
                    SshPluginEvent::AuthChallenge(prompt) => {
                        if self.ui_state.enqueue_auth(prompt) {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            Vec::new()
                        }
                    }
                }
            }
            HostEvent::SessionClosed { session_id } => {
                let (hk_changed, auth_changed) = self.ui_state.purge_session_prompts(*session_id);
                if !hk_changed && !auth_changed {
                    return Vec::new();
                }
                let mut actions = Vec::new();
                if self.ui_state.active_host_key.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
                } else if self.ui_state.active_auth.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
                } else {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if let ConnectionState::Failed { error } = state
                    && self
                        .ui_state
                        .active_auth
                        .as_ref()
                        .is_some_and(|p| p.session_id == *session_id)
                {
                    self.ui_state.auth_error = Some(error.clone());
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::CliFlag { flag, .. } => match flag.as_str() {
                CLI_OPEN_SIDEBAR => {
                    self.shared.write().sidebar_open = true;
                    self.sidebar_presence.set_immediate(true);
                    vec![HostAction::NotifyPluginUi]
                }
                CLI_NO_SIDEBAR => {
                    self.shared.write().sidebar_open = false;
                    self.sidebar_presence.set_immediate(false);
                    vec![HostAction::NotifyPluginUi]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}

impl UiPlugin for SshUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        ssh_capabilities()
    }

    fn priority(&self) -> i32 {
        10
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let open = {
            let mut st = self.shared.write();
            if !st.active
                && let Some(raw) = config
            {
                st.apply_config(SshPluginConfig::from_toml_value(Some(raw)));
            }
            st.sidebar_open
        };
        self.sidebar_presence.set_immediate(open);
        self.filter_cache.clear();
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let had_modal = self.ui_state.active_host_key.is_some()
            || self.ui_state.active_auth.is_some()
            || matches!(
                self.ui_state.focused_input,
                Some(crate::SshInputFocus::HostDraft(_))
            );

        // Cancel any pending SSH prompts cleanly so background russh handshakes don't stall.
        if let Some(hk) = self.ui_state.active_host_key.take() {
            actions.push(HostAction::SendTransportControl {
                session_id: hk.session_id,
                control: SshTransportControl::HostKeyResponse {
                    request_id: hk.request_id,
                    decision: HostKeyDecision::Reject,
                }
                .into_transport_control(),
            });
        }
        while let Some(hk) = self.ui_state.queued_host_keys.pop_front() {
            actions.push(HostAction::SendTransportControl {
                session_id: hk.session_id,
                control: SshTransportControl::HostKeyResponse {
                    request_id: hk.request_id,
                    decision: HostKeyDecision::Reject,
                }
                .into_transport_control(),
            });
        }

        if let Some(auth) = self.ui_state.active_auth.take() {
            actions.push(HostAction::SendTransportControl {
                session_id: auth.session_id,
                control: SshTransportControl::AuthResponse {
                    request_id: auth.request_id,
                    response: AuthResponse::Cancel,
                }
                .into_transport_control(),
            });
        }
        while let Some(auth) = self.ui_state.queued_auths.pop_front() {
            actions.push(HostAction::SendTransportControl {
                session_id: auth.session_id,
                control: SshTransportControl::AuthResponse {
                    request_id: auth.request_id,
                    response: AuthResponse::Cancel,
                }
                .into_transport_control(),
            });
        }

        if had_modal {
            actions.push(HostAction::CloseOverlay);
        }

        self.ui_state.reset_all();
        self.filter_cache.clear();
        self.sidebar_presence.set_immediate(false);
        actions
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(ssh_msg) = msg.downcast::<SshUiMessage>() else {
            return Vec::new();
        };
        self.handle_ssh_message(*ssh_msg)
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
            CMD_TOGGLE_SIDEBAR => self.toggle_sidebar(),
            CMD_NEW_HOST => {
                self.ui_state.open_new_host();
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_RECONNECT => {
                if let Some(session) = view.active_session
                    && session.target.transport_id == SSH_TRANSPORT_ID
                {
                    vec![HostAction::ReconnectSession(session.id)]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible();
        let outcome = self
            .ui_state
            .handle_key_down(keystroke, active_overlay, sidebar_visible)?;
        Some(self.apply_input_outcome(outcome))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible();
        if self
            .ui_state
            .handle_paste(text, active_overlay, sidebar_visible)
        {
            Some(vec![HostAction::NotifyPluginUi])
        } else {
            None
        }
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Left {
            return Vec::new();
        }
        let theme = view.theme;
        let glass = GlassTokens::from_theme(theme);
        let sidebar_open = self.shared.read().sidebar_open;

        let toggle_sink = Rc::clone(sink);
        let sidebar_bg = if sidebar_open {
            glass.control_active_bg
        } else {
            rgba(0x00000000).into()
        };
        let sidebar_fg = if sidebar_open {
            theme.text
        } else {
            glass.tab_inactive_text
        };
        let hover_bg = glass.control_hover_bg;

        let button = div()
            .id("ssh-titlebar-toggle-sidebar")
            .w(px(28.0))
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .bg(sidebar_bg)
            .hover(move |s| s.bg(hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_ev, window, cx| {
                toggle_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleSidebar),
                    window,
                    cx,
                );
            })
            .child(render_icon(IconName::Sidebar, ICON_TOOLBAR, sidebar_fg))
            .into_any_element();

        let divider = div()
            .w(px(1.0))
            .h(px(16.0))
            .mx(px(4.0))
            .flex_shrink_0()
            .bg(glass.divider)
            .into_any_element();

        vec![button, divider]
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        let target_open = self.shared.read().sidebar_open;
        if self.sidebar_presence.target_open() != target_open {
            self.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.sidebar_presence.is_visible() {
            return None;
        }

        let shared = self.shared.read();
        let target_width = shared.sidebar_width.clamp(210.0, 380.0);
        self.filter_cache.ensure_fresh(
            &self.ui_state.sidebar_filter,
            shared.profiles_version,
            &shared.saved_profiles,
            &shared.imported_profiles,
        );

        let panel = render_ssh_sidebar(
            target_width,
            &shared.saved_profiles,
            &shared.imported_profiles,
            &self.filter_cache,
            &self.ui_state,
            view,
            sink,
        );

        let is_animating = self.sidebar_presence.is_animating();
        let element = if is_animating {
            let current_w = self.sidebar_presence.lerp(0.0, target_width);
            div()
                .w(px(current_w))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden()
                .child(panel)
                .into_any_element()
        } else {
            panel.into_any_element()
        };

        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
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
        let show_reconnect = session.target.transport_id == SSH_TRANSPORT_ID
            && matches!(
                session.connection_state,
                ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
            );
        if !show_reconnect {
            return Vec::new();
        }

        let theme = view.theme;
        let glass = GlassTokens::from_theme(theme);
        let hover_bg = glass.control_hover_bg;
        let reconnect_sink = Rc::clone(sink);
        let session_id = session.id;

        let chip = div()
            .id("ssh-statusbar-reconnect")
            .h(px(20.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.accent)
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                reconnect_sink(HostAction::ReconnectSession(session_id), window, cx);
            })
            .child(render_icon(IconName::RefreshCw, ICON_SM, theme.accent))
            .child("Reconnect")
            .into_any_element();

        vec![chip]
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        match overlay_id.as_str() {
            OVERLAY_HOST_EDITOR => Some(render_host_editor_modal(&self.ui_state, view, sink)),
            OVERLAY_HOST_KEY => self
                .ui_state
                .active_host_key
                .as_ref()
                .map(|prompt| render_host_key_modal(prompt, view, sink)),
            OVERLAY_AUTH => self
                .ui_state
                .active_auth
                .as_ref()
                .map(|prompt| render_auth_modal(prompt, &self.ui_state, view, sink)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::{AuthPrompt, AuthPromptKind, HostKeyPrompt, HostKeyStatus, SshProfile};

    #[test]
    fn transport_interaction_events_queue_modals_and_emit_transport_controls() {
        let (_, mut ui) = crate::create_plugin_pair();
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();

        // 1. Incoming HostKeyChallenge opens OVERLAY_HOST_KEY
        let hk_prompt = HostKeyPrompt {
            request_id: 10,
            session_id: sid_a,
            host: "prod.example.com".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:abc".into(),
            status: HostKeyStatus::Unknown,
        };
        let ev = HostEvent::SessionTransportEvent(
            SshPluginEvent::HostKeyChallenge(hk_prompt).into_plugin_event(sid_a),
        );
        let actions = ui.process_host_event(&ev);
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
        ));

        // 2. Concurrent second host-key prompt queues without overwriting the active one
        let hk_prompt_b = HostKeyPrompt {
            request_id: 11,
            session_id: sid_b,
            host: "staging.example.com".into(),
            port: 2222,
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:def".into(),
            status: HostKeyStatus::Mismatch {
                expected_fingerprint: "SHA256:old".into(),
            },
        };
        let ev_b = HostEvent::SessionTransportEvent(
            SshPluginEvent::HostKeyChallenge(hk_prompt_b).into_plugin_event(sid_b),
        );
        assert!(ui.process_host_event(&ev_b).is_empty());
        assert_eq!(ui.ui_state().active_host_key.as_ref().unwrap().request_id, 10);

        // 3. Submitting decision emits SendTransportControl and advances queue to request 11
        let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostKeyDecision {
            session_id: sid_a,
            request_id: 10,
            decision: HostKeyDecision::AcceptAndSave,
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid_a
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::HostKeyResponse {
                            request_id: 10,
                            decision: HostKeyDecision::AcceptAndSave,
                        })
        ));
        assert!(matches!(
            actions.get(1),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
        ));
        assert_eq!(ui.ui_state().active_host_key.as_ref().unwrap().request_id, 11);

        // 4. Closing session B purges its pending prompt and closes the overlay
        let actions = ui.process_host_event(&HostEvent::SessionClosed { session_id: sid_b });
        assert!(matches!(actions.first(), Some(HostAction::CloseOverlay)));
        assert!(ui.ui_state().active_host_key.is_none());

        // 5. AuthChallenge -> SubmitAuthResponse -> SendTransportControl(AuthResponse::Submit)
        let auth_ev = HostEvent::SessionTransportEvent(
            SshPluginEvent::AuthChallenge(AuthPrompt {
                request_id: 99,
                session_id: sid_a,
                host: "prod.example.com".into(),
                username: "deploy".into(),
                kind: AuthPromptKind::Password,
            })
            .into_plugin_event(sid_a),
        );
        let actions = ui.process_host_event(&auth_ev);
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_AUTH
        ));

        let actions = ui.handle_ssh_message(SshUiMessage::SubmitAuthResponse {
            session_id: sid_a,
            request_id: 99,
            secret: "hunter2".into(),
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid_a
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::AuthResponse {
                            request_id: 99,
                            response: AuthResponse::Submit("hunter2".into()),
                        })
        ));
        assert!(matches!(actions.get(1), Some(HostAction::CloseOverlay)));
    }

    #[test]
    fn ui_messages_manage_saved_hosts_and_cli_sidebar_flags() {
        let (domain, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(domain.shared_state());

        // CLI flag `--no-sidebar` hides sidebar immediately; `--open-sidebar` restores it
        ui.process_host_event(&HostEvent::CliFlag {
            flag: CLI_NO_SIDEBAR.to_string(),
            value: None,
        });
        assert!(!shared.read().sidebar_open);
        assert!(!ui.sidebar_presence.is_visible());

        ui.process_host_event(&HostEvent::CliFlag {
            flag: CLI_OPEN_SIDEBAR.to_string(),
            value: None,
        });
        assert!(shared.read().sidebar_open);
        assert!(ui.sidebar_presence.is_visible());

        // Saving a host draft upserts profile and emits SavePluginConfig
        let profile = SshProfile::new("web-01", "10.0.0.10", "ops");
        let pid = profile.id.clone();
        let actions = ui.handle_ssh_message(SshUiMessage::SaveHostDraft(Box::new(profile)));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().saved_profiles.len(), 1);

        // Toggling favorite updates Arc<SshProfile> and persists
        let actions = ui.handle_ssh_message(SshUiMessage::ToggleProfileFavorite(pid.clone()));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(shared.read().saved_profiles[0].favorite);

        // Deleting removes profile and persists
        let actions = ui.handle_ssh_message(SshUiMessage::DeleteProfile(pid));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(shared.read().saved_profiles.is_empty());
    }
}
