//! Host events, modal/input outcomes, profile persistence, and deactivation for `SshUiPlugin`.

use super::ACTIONS;
use super::SshUiPlugin;
use crate::CLI_NO_SIDEBAR;
use crate::CLI_OPEN_SIDEBAR;
use crate::OVERLAY_AUTH;
use crate::OVERLAY_HARDWARE_TOUCH;
use crate::OVERLAY_HOST_KEY;
use crate::folders::collect_all_folder_paths;
use crate::latency::ensure_ssh_latency_monitor_task;
use crate::quick_connect::build_quick_connect_profile;
use crate::state::HardwareKeyTouchPrompt;
use crate::state::HostCredentialEdit;
use crate::state::InputOutcome;
use crate::state::SshInputFocus;
use crate::state::SshUiMessage;
use pawsh_core::ConnectionState;
use pawsh_core::SessionId;
use pawsh_core::SessionReconnectUpdate;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::HostEvent;
use pawsh_plugin_api::OverlayId;
use pawsh_ssh::AuthResponse;
use pawsh_ssh::HostKeyDecision;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ssh::SshPluginEvent;
use pawsh_ssh::SshProfile;
use pawsh_ssh::SshTransportControl;
use pawsh_ui::WorkspaceRenderView;
use std::path::Path;

impl SshUiPlugin {
    pub(super) fn is_session_legacy(
        &self,
        session_id: SessionId,
        view: &WorkspaceRenderView<'_>,
    ) -> bool {
        if self.ui_state.legacy_sessions.contains(&session_id) {
            return true;
        }
        if let Some(active) = view.active_session
            && active.id == session_id
            && active.target.transport_id == SSH_TRANSPORT_ID
            && SshProfile::from_session_target(&active.target).is_ok_and(|p| p.legacy_compatibility)
        {
            return true;
        }
        self.shared
            .read()
            .session_registry
            .get(session_id)
            .is_some_and(|live| live.profile().legacy_compatibility)
    }

    pub(super) fn save_by_default(&self) -> bool {
        self.shared.read().credentials_settings.save_by_default
    }

    pub(super) fn vault_label(&self) -> String {
        self.shared.read().vault_status.display_name.clone()
    }

    pub(super) fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().to_config();
        ACTIONS.save_config(cfg.to_toml_value())
    }

    pub(super) fn toggle_sidebar(&mut self) -> Vec<HostAction> {
        let now_open = {
            let mut st = self.shared.write();
            st.sidebar_open = !st.sidebar_open;
            st.sidebar_open
        };
        self.sidebar_presence.set_open(now_open);
        if !now_open
            && matches!(
                self.ui_state.focused_input,
                Some(SshInputFocus::SidebarFilter)
            )
        {
            self.ui_state.focused_input = None;
        }
        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
    }

    pub(super) fn resolve_host_key(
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
        } else if self.ui_state.active_hardware_touch.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(
                OVERLAY_HARDWARE_TOUCH,
            )));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    pub(super) fn resolve_auth(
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

        let save_default = self.save_by_default();
        if self.ui_state.advance_auth_queue(save_default) {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
        } else if self.ui_state.active_host_key.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
        } else if self.ui_state.active_hardware_touch.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(
                OVERLAY_HARDWARE_TOUCH,
            )));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    pub(super) fn save_host_profile(
        &mut self,
        profile: SshProfile,
        credential_edit: Option<HostCredentialEdit>,
        proxy_credential_edit: Option<HostCredentialEdit>,
        totp_credential_edit: Option<HostCredentialEdit>,
        original_ssh_alias: Option<&str>,
        original_ssh_file: Option<&Path>,
    ) -> Vec<HostAction> {
        self.shared.write().upsert_profile_with_sync(
            profile,
            original_ssh_alias,
            original_ssh_file,
        );
        if let Some(edit) = credential_edit {
            self.queue_credential_edit(edit);
        }
        if let Some(edit) = proxy_credential_edit {
            self.queue_credential_edit(edit);
        }
        if let Some(edit) = totp_credential_edit {
            self.queue_credential_edit(edit);
        }
        vec![
            HostAction::CloseOverlay,
            self.persist_config_action(),
            HostAction::NotifyAppearanceChanged,
            HostAction::NotifyPluginUi,
        ]
    }

    pub(super) fn apply_input_outcome(&mut self, outcome: InputOutcome) -> Vec<HostAction> {
        match outcome {
            InputOutcome::Repaint => vec![HostAction::NotifyPluginUi],
            InputOutcome::SaveHostDraft(payload) => {
                let crate::state::HostDraftSavePayload {
                    profile,
                    credential_edit,
                    proxy_credential_edit,
                    totp_credential_edit,
                    original_ssh_alias,
                    original_ssh_file,
                } = *payload;
                self.save_host_profile(
                    profile,
                    credential_edit,
                    proxy_credential_edit,
                    totp_credential_edit,
                    original_ssh_alias.as_deref(),
                    original_ssh_file.as_deref(),
                )
            }
            InputOutcome::CloseTotpViewer => {
                self.invalidate_totp_viewer_session();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            InputOutcome::CancelHostEditor
            | InputOutcome::CloseKeyManager
            | InputOutcome::CloseHostImporter
            | InputOutcome::CloseMoveToFolder => {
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
                remember,
            } => {
                let response = if remember {
                    AuthResponse::SubmitAndSave(secret)
                } else {
                    AuthResponse::Submit(secret)
                };
                self.resolve_auth(session_id, request_id, response)
            }
            InputOutcome::CancelAuth {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            InputOutcome::RejectHostKey {
                session_id,
                request_id,
            } => self.resolve_host_key(session_id, request_id, HostKeyDecision::Reject),
            InputOutcome::SubmitGenerateKeyPair => {
                self.handle_ssh_message(SshUiMessage::SubmitGenerateKeyPair)
            }
            InputOutcome::PreviewImport => self.handle_ssh_message(SshUiMessage::PreviewImport),
            InputOutcome::ConfirmMoveToFolder => {
                self.handle_ssh_message(SshUiMessage::ConfirmMoveToFolder)
            }
            InputOutcome::StepMoveFolderSuggestion(delta) => {
                let folders = {
                    let st = self.shared.read();
                    collect_all_folder_paths(&st.saved_profiles)
                };
                let total = folders.len() + 1; // index 0 = Root, 1..=len = existing folders
                let next_idx = match self.ui_state.move_to_folder.selected_index {
                    None => {
                        if delta < 0 {
                            total.saturating_sub(1)
                        } else {
                            0
                        }
                    }
                    Some(cur) => {
                        if delta < 0 {
                            if cur == 0 {
                                total.saturating_sub(1)
                            } else {
                                cur - 1
                            }
                        } else {
                            (cur + 1) % total
                        }
                    }
                };
                self.ui_state.move_to_folder.selected_index = Some(next_idx);
                self.ui_state.move_to_folder.path_input = if next_idx == 0 {
                    String::new()
                } else {
                    folders.get(next_idx - 1).cloned().unwrap_or_default()
                };
                self.ui_state.clear_selection(SshInputFocus::MoveFolderPath);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    pub(crate) fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(transport_event) => {
                if let Some(reconn) = SessionReconnectUpdate::from_plugin_event(transport_event) {
                    if let SessionReconnectUpdate::Reconnecting {
                        max_attempts: Some(max),
                        ..
                    } = reconn
                    {
                        self.ui_state
                            .reconnect_max_attempts
                            .insert(transport_event.session_id, max);
                        return vec![HostAction::NotifyPluginUi];
                    }
                    return Vec::new();
                }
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
                        let save_default = self.save_by_default();
                        if self.ui_state.enqueue_auth(prompt, save_default) {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            Vec::new()
                        }
                    }
                    SshPluginEvent::HardwareKeyTouchRequired {
                        session_id,
                        host,
                        key_type,
                        application,
                        fingerprint,
                    } => {
                        self.ui_state.set_hardware_touch(HardwareKeyTouchPrompt {
                            session_id,
                            host,
                            key_type,
                            application,
                            fingerprint,
                        });
                        if self.ui_state.active_host_key.is_none()
                            && self.ui_state.active_auth.is_none()
                        {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_HARDWARE_TOUCH)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            vec![HostAction::NotifyPluginUi]
                        }
                    }
                    SshPluginEvent::HardwareKeyTouchCleared { session_id } => {
                        let matched = self
                            .ui_state
                            .active_hardware_touch
                            .as_ref()
                            .is_some_and(|p| p.session_id == session_id);
                        if !matched {
                            return Vec::new();
                        }
                        self.ui_state.active_hardware_touch = None;
                        if self.ui_state.active_host_key.is_none()
                            && self.ui_state.active_auth.is_none()
                        {
                            vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
                        } else {
                            vec![HostAction::NotifyPluginUi]
                        }
                    }
                    SshPluginEvent::ReconnectNotice(notice) => {
                        if matches!(
                            notice.state,
                            pawsh_ssh::ReconnectNoticeState::Reconnected { .. }
                        ) {
                            self.ui_state
                                .reconnected_notice_at
                                .insert(notice.session_id, std::time::Instant::now());
                        } else {
                            self.ui_state
                                .reconnected_notice_at
                                .remove(&notice.session_id);
                        }
                        self.ui_state
                            .reconnect_notices
                            .insert(notice.session_id, notice);
                        vec![HostAction::NotifyPluginUi]
                    }
                    SshPluginEvent::SessionWarning(warning) => {
                        self.ui_state.push_session_warning(warning);
                        vec![HostAction::NotifyPluginUi]
                    }
                    SshPluginEvent::PromptExpired {
                        session_id,
                        request_id,
                    } => {
                        let save_default = self.save_by_default();
                        if !self.ui_state.dismiss_expired_prompt(
                            session_id,
                            request_id,
                            save_default,
                        ) {
                            return Vec::new();
                        }
                        let mut actions = Vec::new();
                        if self.ui_state.active_host_key.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
                        } else if self.ui_state.active_auth.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
                        } else if self.ui_state.active_hardware_touch.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(
                                OVERLAY_HARDWARE_TOUCH,
                            )));
                        } else {
                            actions.push(HostAction::CloseOverlay);
                        }
                        actions.push(HostAction::NotifyPluginUi);
                        actions
                    }
                    SshPluginEvent::ConnectionInfoUpdated(_) => Vec::new(),
                }
            }
            HostEvent::SessionClosed { session_id } => {
                let had_legacy = self.ui_state.legacy_sessions.remove(session_id);
                let had_latency = self.shared.write().latency_tracker.remove(*session_id);
                let had_notice = had_legacy
                    || had_latency
                    || self.ui_state.reconnect_notices.contains_key(session_id)
                    || self.ui_state.session_warnings.contains_key(session_id);
                let save_default = self.save_by_default();
                let (hk_changed, auth_changed, touch_cleared) = self
                    .ui_state
                    .purge_session_prompts(*session_id, save_default);
                if !hk_changed && !auth_changed && !touch_cleared {
                    return if had_notice {
                        vec![HostAction::NotifyPluginUi]
                    } else {
                        Vec::new()
                    };
                }
                let mut actions = Vec::new();
                if self.ui_state.active_host_key.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
                } else if self.ui_state.active_auth.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
                } else if self.ui_state.active_hardware_touch.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(
                        OVERLAY_HARDWARE_TOUCH,
                    )));
                } else {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                match state {
                    ConnectionState::Connected => {
                        self.shared.read().latency_wake.notify_waiters();
                        ensure_ssh_latency_monitor_task(&self.shared);
                    }
                    ConnectionState::Disconnected { .. }
                    | ConnectionState::Failed { .. }
                    | ConnectionState::Reconnecting { .. } => {
                        let removed = self.shared.write().latency_tracker.remove(*session_id);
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
                        if removed {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    ConnectionState::Connecting | ConnectionState::Authenticating => {
                        let cleared = self.ui_state.reconnect_notices.remove(session_id).is_some()
                            | self
                                .ui_state
                                .reconnect_max_attempts
                                .remove(session_id)
                                .is_some()
                            | self
                                .ui_state
                                .reconnected_notice_at
                                .remove(session_id)
                                .is_some();
                        if cleared {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                }
                Vec::new()
            }
            HostEvent::SessionOpened { session_id, target } => {
                let mut changed = false;
                if target.transport_id == SSH_TRANSPORT_ID
                    && SshProfile::from_session_target(target).is_ok_and(|p| p.legacy_compatibility)
                {
                    changed |= self.ui_state.legacy_sessions.insert(*session_id);
                }
                if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::SidebarFilter)
                ) {
                    self.ui_state.focused_input = None;
                    changed = true;
                }
                if changed {
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                // Release non-modal sidebar filter focus when the user focuses or opens a
                // terminal pane so terminal keyboard input and copy/paste are never hijacked.
                if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::SidebarFilter)
                ) {
                    self.ui_state.focused_input = None;
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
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

    pub(super) fn perform_deactivate(&mut self) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let had_modal = self.ui_state.active_host_key.is_some()
            || self.ui_state.active_auth.is_some()
            || self.ui_state.active_hardware_touch.is_some()
            || self.ui_state.totp_viewer.is_open()
            || self.ui_state.move_to_folder.profile_id.is_some()
            || matches!(
                self.ui_state.focused_input,
                Some(
                    SshInputFocus::HostDraft(_)
                        | SshInputFocus::KeyManager(_)
                        | SshInputFocus::ImportHosts(_)
                        | SshInputFocus::MoveFolderPath
                )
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

        self.ui_refresh_task = None;
        self.invalidate_totp_viewer_session();
        self.shared.read().notify_watcher();
        self.shared.read().latency_wake.notify_waiters();
        self.ui_state.reset_all();
        self.pending_vault_tasks.clear();
        self.pending_bg_tasks.clear();
        self.filter_cache.clear();
        self.sidebar_presence.set_immediate(false);
        actions
    }
}
