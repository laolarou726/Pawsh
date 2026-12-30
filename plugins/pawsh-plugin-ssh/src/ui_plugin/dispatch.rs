//! `SshUiMessage` state-transition dispatcher for `SshUiPlugin`.

use super::SshUiPlugin;
use super::tasks::SshBgTask;
use super::tasks::VaultTask;
use super::tasks::profile_credential_key;
use super::tasks::profile_proxy_credential_key;
use crate::OVERLAY_HOST_EDITOR;
use crate::OVERLAY_IMPORT_HOSTS;
use crate::OVERLAY_KEY_MANAGER;
use crate::OVERLAY_MOVE_TO_FOLDER;
use crate::OVERLAY_NEW_CONNECTION_MENU;
use crate::OVERLAY_TOTP_CODE;
use crate::OVERLAY_TYPE_FILTER_MENU;
use crate::PEER_SFTP_PLUGIN_ID;
use crate::PEER_TUNNELS_PLUGIN_ID;
use crate::folders::folder_ancestors;
use crate::host_importer::ImportHostsField;
use crate::i18n::SshKey;
use crate::i18n::localize;
use crate::key_manager::KeyManagerBanner;
use crate::key_manager::KeyManagerBannerTone;
use crate::key_manager::KeyManagerField;
use crate::key_manager::KeyManagerTab;
use crate::latency::ensure_ssh_latency_monitor_task;
use crate::plugin::ensure_agents_probed_async;
use crate::quick_connect::build_quick_connect_profile;
use crate::state::HostAuthChoice;
use crate::state::HostDraftField;
use crate::state::HostProxyChoice;
use crate::state::SshInputFocus;
use crate::state::SshUiMessage;
use pawsh_core::PluginId;
use pawsh_core::SplitDirection;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::OverlayId;
use pawsh_ssh::AuthResponse;
use pawsh_ssh::CredentialKey;
use pawsh_ssh::SshTransportControl;
use pawsh_ssh::totp_credential_key;
use pawsh_ui::IconName;
use std::sync::atomic::Ordering;
use zeroize::Zeroize;

impl SshUiPlugin {
    pub(super) fn handle_ssh_message(&mut self, msg: SshUiMessage) -> Vec<HostAction> {
        match msg {
            SshUiMessage::ToggleSidebar => self.toggle_sidebar(),
            SshUiMessage::ToggleNewConnectionMenu => {
                vec![HostAction::TogglePopover(OverlayId::new(
                    OVERLAY_NEW_CONNECTION_MENU,
                ))]
            }
            SshUiMessage::ToggleTypeFilterMenu => {
                vec![HostAction::TogglePopover(OverlayId::new(
                    OVERLAY_TYPE_FILTER_MENU,
                ))]
            }
            SshUiMessage::InvokeConnectionAction(command_id) => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::InvokeCommand(command_id),
                ]
            }
            SshUiMessage::ConnectProfile(profile) => {
                vec![HostAction::OpenTab(profile.to_session_target())]
            }
            SshUiMessage::ConnectProfileInSplit(profile) => {
                vec![HostAction::SplitActive {
                    direction: SplitDirection::Vertical,
                    target: Some(profile.to_session_target()),
                }]
            }
            SshUiMessage::ConnectSessionTarget(target) => {
                vec![HostAction::OpenTab(target)]
            }
            SshUiMessage::ConnectSessionTargetInSplit(target) => {
                vec![HostAction::SplitActive {
                    direction: SplitDirection::Vertical,
                    target: Some(target),
                }]
            }
            SshUiMessage::ConnectQuickTarget(raw) => {
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    vec![HostAction::OpenTab(profile.to_session_target())]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::SetSidebarTypeFilter(filter) => {
                self.ui_state.sidebar_type_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleSidebarSection(section_id) => {
                if !self.ui_state.collapsed_sections.remove(&section_id) {
                    self.ui_state.collapsed_sections.insert(section_id);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenNewHostModal => {
                let sync_default = self.shared.read().should_sync_new_hosts();
                self.ui_state.open_new_host_with_sync(sync_default);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::OpenEditHostModal(profile) => {
                let sync_enabled = self.shared.read().ssh_config_sync.enabled;
                self.ui_state
                    .open_edit_host_with_sync(&profile, sync_enabled);
                if let Some(key) = profile_credential_key(&profile) {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                }
                if let Some(proxy_key) = profile_proxy_credential_key(&profile) {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&proxy_key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_proxy_password = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(proxy_key));
                    }
                }
                if let Some(totp_key) = self.ui_state.host_draft.active_totp_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&totp_key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_totp_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(totp_key));
                    }
                }
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::DeleteProfile(profile_id) => {
                let (deleted, maybe_orphan_key, maybe_totp_key) = {
                    let mut st = self.shared.write();
                    let deleted_target = st
                        .saved_profiles
                        .iter()
                        .find(|p| p.id == profile_id)
                        .map(|p| (p.host.clone(), p.port, p.username.clone(), p.totp.is_some()));
                    let deleted = st.delete_profile_with_sync(&profile_id);
                    let orphan_key = if deleted
                        && st.credentials_settings.use_system_store
                        && let Some((host, port, username, _)) = deleted_target.as_ref()
                        && !st.has_other_profile_sharing_password(
                            &profile_id,
                            host,
                            *port,
                            username,
                        ) {
                        let key = CredentialKey::password(host, *port, username);
                        st.saved_credential_hints.insert(key.account_key(), false);
                        Some(key)
                    } else {
                        None
                    };
                    let totp_key = if deleted
                        && st.credentials_settings.use_system_store
                        && deleted_target
                            .as_ref()
                            .is_some_and(|(_, _, _, has_totp)| *has_totp)
                    {
                        let key = totp_credential_key(&profile_id);
                        st.saved_credential_hints.insert(key.account_key(), false);
                        Some(key)
                    } else {
                        None
                    };
                    (deleted, orphan_key, totp_key)
                };
                if let Some(key) = maybe_orphan_key {
                    self.queue_vault_task(VaultTask::Delete(key));
                }
                if let Some(key) = maybe_totp_key {
                    self.queue_vault_task(VaultTask::Delete(key));
                }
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
                let prev_alias = profile.ssh_config_alias.clone();
                let prev_file = profile.ssh_config_file.clone();
                self.ui_state.close_host_editor();
                self.save_host_profile(
                    *profile,
                    None,
                    None,
                    None,
                    prev_alias.as_deref(),
                    prev_file.as_deref(),
                )
            }
            SshUiMessage::SubmitHostEditor => match self.ui_state.host_draft.validate_and_build() {
                Ok(profile) => {
                    let credential_edit =
                        self.ui_state.host_draft.pending_credential_action(&profile);
                    let proxy_credential_edit = self
                        .ui_state
                        .host_draft
                        .pending_proxy_credential_action(&profile);
                    let totp_credential_edit = self
                        .ui_state
                        .host_draft
                        .pending_totp_credential_action(&profile);
                    let original_ssh_alias = self.ui_state.host_draft.original_ssh_alias.clone();
                    let original_ssh_file = self.ui_state.host_draft.ssh_config_file.clone();
                    self.ui_state.close_host_editor();
                    self.save_host_profile(
                        profile,
                        credential_edit,
                        proxy_credential_edit,
                        totp_credential_edit,
                        original_ssh_alias.as_deref(),
                        original_ssh_file.as_deref(),
                    )
                }
                Err(err) => {
                    self.ui_state.host_draft.validation_error = Some(err);
                    vec![HostAction::NotifyPluginUi]
                }
            },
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
            SshUiMessage::SubmitActiveAuthPrompt {
                session_id,
                request_id,
            } => {
                let remember = self
                    .ui_state
                    .active_auth
                    .as_ref()
                    .is_some_and(|p| p.can_save && self.ui_state.auth_remember_credential);
                let secret = std::mem::take(&mut self.ui_state.auth_input);
                self.ui_state.auth_input.zeroize();
                self.ui_state.clear_selection(SshInputFocus::AuthSecret);
                let response = if remember {
                    AuthResponse::SubmitAndSave(secret)
                } else {
                    AuthResponse::Submit(secret)
                };
                self.resolve_auth(session_id, request_id, response)
            }
            SshUiMessage::CancelAuthPrompt {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            SshUiMessage::UpdateSidebarFilter(q) => {
                self.ui_state.sidebar_filter = q;
                self.ui_state.clear_selection(SshInputFocus::SidebarFilter);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleAuthVisibility => {
                self.ui_state.auth_secret_visible = !self.ui_state.auth_secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleAuthRemember => {
                if self
                    .ui_state
                    .active_auth
                    .as_ref()
                    .is_some_and(|p| p.can_save)
                {
                    self.ui_state.auth_remember_credential =
                        !self.ui_state.auth_remember_credential;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleProfileFavorite(profile_id) => {
                if self.shared.write().toggle_favorite(&profile_id) {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::ReloadSshConfig | SshUiMessage::SyncSshConfigNow => {
                let saved_changed = self.shared.write().reconcile_from_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::ToggleHostDraftSyncSshConfig => {
                self.ui_state.host_draft.sync_with_ssh_config =
                    !self.ui_state.host_draft.sync_with_ssh_config;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PushAllSavedToSshConfig => {
                let saved_changed = self.shared.write().push_all_saved_to_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::SetSshConfigSyncEnabled(enabled) => {
                let mut st = self.shared.write();
                st.ssh_config_sync.enabled = enabled;
                let _ = st.reconcile_from_ssh_config();
                drop(st);
                self.sync_ssh_config_watcher();
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSshConfigAutoWatch(auto_watch) => {
                self.shared.write().ssh_config_sync.auto_watch = auto_watch;
                self.sync_ssh_config_watcher();
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSshConfigSyncNewHosts(sync_new_hosts) => {
                self.shared.write().ssh_config_sync.sync_new_hosts = sync_new_hosts;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissSshSyncError => {
                self.shared.write().ssh_config_sync_status.last_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::FocusInput(focus) => {
                self.ui_state.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetInputSelection {
                focus,
                anchor,
                cursor,
            } => {
                self.ui_state.set_input_selection(focus, anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftField { field, value } => {
                let focus = SshInputFocus::HostDraft(field);
                self.ui_state.host_draft.set_field_value(field, value);
                self.ui_state.host_draft.validation_error = None;
                self.ui_state.focused_input = Some(focus);
                self.ui_state.clear_selection(focus);
                if field == HostDraftField::IdentityFile
                    && self.ui_state.host_draft.auth == HostAuthChoice::PrivateKey
                {
                    if let Some(key) = self.ui_state.host_draft.active_credential_key() {
                        let cached = self
                            .shared
                            .read()
                            .saved_credential_hints
                            .get(&key.account_key())
                            .copied()
                            .unwrap_or(false);
                        self.ui_state.host_draft.has_saved_secret = cached;
                        if self.shared.read().credentials_settings.use_system_store {
                            self.queue_vault_task(VaultTask::ProbeExists(key));
                        }
                    } else {
                        self.ui_state.host_draft.has_saved_secret = false;
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftAuth(choice) => {
                self.ui_state.host_draft.auth = choice;
                self.ui_state.host_draft.secret_input.zeroize();
                self.ui_state.host_draft.secret_input.shrink_to_fit();
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::Secret));
                self.ui_state.host_draft.secret_visible = false;
                self.ui_state.host_draft.clear_saved_secret = false;
                self.ui_state.host_draft.validation_error = None;
                if let Some(key) = self.ui_state.host_draft.active_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                } else {
                    self.ui_state.host_draft.has_saved_secret = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftFavorite => {
                self.ui_state.host_draft.favorite = !self.ui_state.host_draft.favorite;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftSecretVisibility => {
                self.ui_state.host_draft.secret_visible = !self.ui_state.host_draft.secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedSecret => {
                self.ui_state.host_draft.clear_saved_secret =
                    !self.ui_state.host_draft.clear_saved_secret;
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
            SshUiMessage::SetUseSystemCredentialStore(enabled) => {
                self.shared.write().credentials_settings.use_system_store = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSaveCredentialsByDefault(enabled) => {
                self.shared.write().credentials_settings.save_by_default = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetRequireOsVerification(enabled) => {
                self.shared
                    .write()
                    .credentials_settings
                    .require_os_verification = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshVaultStatus => {
                self.queue_vault_task(VaultTask::ProbeStatus);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftAgent(choice) => {
                self.ui_state.host_draft.agent_choice = choice;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftRemoteShellIntegration(mode) => {
                self.ui_state.host_draft.remote_shell_integration = mode;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftHardwareResident => {
                self.ui_state.host_draft.hardware_key_resident =
                    !self.ui_state.host_draft.hardware_key_resident;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftProxy(choice) => {
                self.ui_state.host_draft.proxy_choice = choice;
                self.ui_state.host_draft.proxy_password.zeroize();
                self.ui_state.host_draft.proxy_password.shrink_to_fit();
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::ProxyPassword));
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::ProxyPort));
                self.ui_state.host_draft.proxy_password_visible = false;
                self.ui_state.host_draft.clear_saved_proxy_password = false;
                self.ui_state.host_draft.validation_error = None;
                match choice {
                    HostProxyChoice::HttpConnect => {
                        let p = self.ui_state.host_draft.proxy_port.trim();
                        if p.is_empty() || p == "1080" {
                            self.ui_state.host_draft.proxy_port = "8080".to_string();
                        }
                    }
                    HostProxyChoice::Socks5 => {
                        let p = self.ui_state.host_draft.proxy_port.trim();
                        if p.is_empty() || p == "8080" {
                            self.ui_state.host_draft.proxy_port = "1080".to_string();
                        }
                    }
                    HostProxyChoice::None => {}
                }
                if let Some(key) = self.ui_state.host_draft.active_proxy_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_proxy_password = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                } else {
                    self.ui_state.host_draft.has_saved_proxy_password = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftProxyPasswordVisibility => {
                self.ui_state.host_draft.proxy_password_visible =
                    !self.ui_state.host_draft.proxy_password_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedProxyPassword => {
                self.ui_state.host_draft.clear_saved_proxy_password =
                    !self.ui_state.host_draft.clear_saved_proxy_password;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshDiscoveredAgents => {
                ensure_agents_probed_async(&self.shared, None, true);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissHardwareTouch => {
                let cancelled_sid = self
                    .ui_state
                    .active_hardware_touch
                    .take()
                    .map(|p| p.session_id);
                let mut actions = Vec::new();
                if let Some(session_id) = cancelled_sid {
                    actions.push(HostAction::SendTransportControl {
                        session_id,
                        control: SshTransportControl::CancelHardwareTouch.into_transport_control(),
                    });
                }
                if self.ui_state.active_host_key.is_none() && self.ui_state.active_auth.is_none() {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::SetHostDraftEnvironment(choice) => {
                self.ui_state.host_draft.env_choice = choice;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::AppearanceAction {
                action,
                global_terminal,
            } => {
                match &action {
                    pawsh_ui::AppearanceEditorAction::FocusField(field) => {
                        let draft_field = match field {
                            pawsh_ui::AppearanceDraftField::FontFamily => {
                                HostDraftField::AppearanceFontFamily
                            }
                            pawsh_ui::AppearanceDraftField::BackgroundImage => {
                                HostDraftField::AppearanceBackgroundImage
                            }
                        };
                        self.ui_state.focused_input = Some(SshInputFocus::HostDraft(draft_field));
                    }
                    pawsh_ui::AppearanceEditorAction::SetFieldSelection {
                        field,
                        anchor,
                        cursor,
                    } => {
                        let draft_field = match field {
                            pawsh_ui::AppearanceDraftField::FontFamily => {
                                HostDraftField::AppearanceFontFamily
                            }
                            pawsh_ui::AppearanceDraftField::BackgroundImage => {
                                HostDraftField::AppearanceBackgroundImage
                            }
                        };
                        self.ui_state.set_input_selection(
                            SshInputFocus::HostDraft(draft_field),
                            *anchor,
                            *cursor,
                        );
                    }
                    _ => {
                        let _ = self
                            .ui_state
                            .host_draft
                            .appearance
                            .apply_action(&action, &global_terminal);
                        self.ui_state.clear_selection(SshInputFocus::HostDraft(
                            HostDraftField::AppearanceFontFamily,
                        ));
                        self.ui_state.clear_selection(SshInputFocus::HostDraft(
                            HostDraftField::AppearanceBackgroundImage,
                        ));
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftBackgroundImage(path) => {
                self.ui_state
                    .host_draft
                    .appearance
                    .background_image
                    .set_text(path);
                self.ui_state.clear_selection(SshInputFocus::HostDraft(
                    HostDraftField::AppearanceBackgroundImage,
                ));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectEnabled(enabled) => {
                self.shared.write().reconnect_policy.enabled = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectOnWake(enabled) => {
                self.shared.write().reconnect_policy.reconnect_on_wake = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectOnNetworkChange(enabled) => {
                self.shared
                    .write()
                    .reconnect_policy
                    .reconnect_on_network_change = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectMaxAttempts(max_attempts) => {
                self.shared.write().reconnect_policy.max_attempts = max_attempts;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::TriggerReconnectNow(session_id) => {
                vec![HostAction::SendTransportControl {
                    session_id,
                    control: SshTransportControl::ReconnectNow.into_transport_control(),
                }]
            }
            SshUiMessage::CancelSessionReconnect(session_id) => {
                vec![HostAction::SendTransportControl {
                    session_id,
                    control: SshTransportControl::CancelReconnect.into_transport_control(),
                }]
            }
            SshUiMessage::DismissReconnectNotice(session_id) => {
                self.ui_state.reconnect_notices.remove(&session_id);
                self.ui_state.reconnect_max_attempts.remove(&session_id);
                self.ui_state.reconnected_notice_at.remove(&session_id);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissSessionWarnings(session_id) => {
                self.ui_state.session_warnings.remove(&session_id);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenSftpForSession { session_id, title } => {
                vec![HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PEER_SFTP_PLUGIN_ID),
                    view_id: "sftp".to_string(),
                    title,
                    icon_path: Some(IconName::FolderSync.asset_path().to_string()),
                    bound_session: session_id,
                }]
            }
            SshUiMessage::OpenTunnelsView { session_id } => {
                let lbl = localize(SshKey::SidebarQuickTunnels);
                let title = format!("SSH {lbl}");
                vec![HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PEER_TUNNELS_PLUGIN_ID),
                    view_id: "tunnels".to_string(),
                    title,
                    icon_path: Some(IconName::Route.asset_path().to_string()),
                    bound_session: session_id,
                }]
            }
            // P1.4 OpenSSH Parity toggles
            SshUiMessage::ToggleHostDraftForwardAgent => {
                self.ui_state.host_draft.forward_agent = !self.ui_state.host_draft.forward_agent;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftForwardX11 => {
                self.ui_state.host_draft.forward_x11 = !self.ui_state.host_draft.forward_x11;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftForwardX11Trusted => {
                self.ui_state.host_draft.forward_x11_trusted =
                    !self.ui_state.host_draft.forward_x11_trusted;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftGssapiAuth => {
                self.ui_state.host_draft.gssapi_authentication =
                    !self.ui_state.host_draft.gssapi_authentication;
                if !self.ui_state.host_draft.gssapi_authentication {
                    self.ui_state.host_draft.gssapi_delegate_credentials = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftGssapiDelegate => {
                self.ui_state.host_draft.gssapi_delegate_credentials =
                    !self.ui_state.host_draft.gssapi_delegate_credentials;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftLegacyCompatibility => {
                self.ui_state.host_draft.legacy_compatibility =
                    !self.ui_state.host_draft.legacy_compatibility;
                vec![HostAction::NotifyPluginUi]
            }
            // P4.5 Per-host TOTP config & live code viewer
            SshUiMessage::ToggleHostDraftTotpEnabled => {
                self.ui_state.host_draft.totp_enabled = !self.ui_state.host_draft.totp_enabled;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftTotpSecretVisibility => {
                self.ui_state.host_draft.totp_secret_visible =
                    !self.ui_state.host_draft.totp_secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedTotpSecret => {
                self.ui_state.host_draft.clear_saved_totp_secret =
                    !self.ui_state.host_draft.clear_saved_totp_secret;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftTotpDigits(digits) => {
                self.ui_state.host_draft.totp_digits = if digits == 8 { 8 } else { 6 };
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftTotpAlgorithm(alg) => {
                self.ui_state.host_draft.totp_algorithm = alg;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenTotpViewer(profile) => {
                let cfg = profile.totp.clone().unwrap_or_default();
                let (require_verify, generation) = {
                    let st = self.shared.read();
                    let next_gen = st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel) + 1;
                    st.totp_viewer_open.store(true, Ordering::Release);
                    *st.totp_loaded_secret.write() = None;
                    (st.credentials_settings.require_os_verification, next_gen)
                };
                self.ui_state.totp_viewer.begin_open(
                    profile.id.clone(),
                    profile.display_name(),
                    profile.display_address(),
                    cfg,
                );
                self.queue_vault_task(VaultTask::LoadTotpForViewer {
                    profile_id: profile.id.clone(),
                    generation,
                    require_os_verification: require_verify,
                });
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_TOTP_CODE)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseTotpViewer => {
                self.invalidate_totp_viewer_session();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::MarkTotpCodeCopied(counter) => {
                self.ui_state.totp_viewer.copied_counter = Some(counter);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SyncTotpTick => Vec::new(),
            // P1.4 Built-in SSH Key Manager
            SshUiMessage::OpenKeyManager => {
                let save_default = self.save_by_default();
                self.ui_state.key_manager.prepare_open(save_default);
                self.ui_state.key_manager.active_tab = KeyManagerTab::Keys;
                self.queue_bg_task(SshBgTask::ScanSshKeys);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_KEY_MANAGER)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseKeyManager => {
                self.ui_state.close_key_manager();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetKeyManagerTab(tab) => {
                self.ui_state.key_manager.active_tab = tab;
                self.ui_state.key_manager.validation_error = None;
                if tab == KeyManagerTab::Generate {
                    self.ui_state.focused_input =
                        Some(SshInputFocus::KeyManager(KeyManagerField::Filename));
                } else if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::KeyManager(_))
                ) {
                    self.ui_state.focused_input = None;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshKeyManagerKeys => {
                self.queue_bg_task(SshBgTask::ScanSshKeys);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SelectKeyManagerKey(path) => {
                self.ui_state.key_manager.selected_key_path = Some(path);
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyManagerShowMd5 => {
                self.ui_state.key_manager.show_md5 = !self.ui_state.key_manager.show_md5;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::CopyKeyPublicKey(public_key) => {
                let msg = localize(SshKey::KeymgrCopiedPublicKey);
                self.shared.read().key_manager_runtime.write().banner = Some(KeyManagerBanner {
                    tone: KeyManagerBannerTone::Success,
                    message: msg,
                });
                vec![
                    HostAction::WriteClipboard(public_key),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::StartCopyIdForKey(path) => {
                self.ui_state.key_manager.selected_key_path = Some(path);
                self.ui_state.key_manager.active_tab = KeyManagerTab::CopyId;
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetKeyGenAlgorithm(spec) => {
                self.ui_state.key_manager.set_algorithm(spec);
                self.ui_state
                    .clear_selection(SshInputFocus::KeyManager(KeyManagerField::Filename));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetKeyGenFilename(path) => {
                let focus = SshInputFocus::KeyManager(KeyManagerField::Filename);
                self.ui_state.key_manager.filename = path;
                self.ui_state.key_manager.filename_customized = true;
                self.ui_state.key_manager.overwrite_confirmed = false;
                self.ui_state.key_manager.validation_error = None;
                self.ui_state.focused_input = Some(focus);
                self.ui_state.clear_selection(focus);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenPassphraseVisibility => {
                self.ui_state.key_manager.passphrase_visible =
                    !self.ui_state.key_manager.passphrase_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenSavePassphrase => {
                self.ui_state.key_manager.save_passphrase_to_vault =
                    !self.ui_state.key_manager.save_passphrase_to_vault;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenOverwriteConfirmed => {
                self.ui_state.key_manager.overwrite_confirmed =
                    !self.ui_state.key_manager.overwrite_confirmed;
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitGenerateKeyPair => {
                let ssh_dir = self
                    .shared
                    .read()
                    .key_manager_runtime
                    .read()
                    .effective_ssh_dir();
                match self.ui_state.key_manager.validate_generate(&ssh_dir) {
                    Ok(request) => {
                        self.ui_state.key_manager.selected_key_path =
                            Some(request.private_key_path.clone());
                        self.ui_state.key_manager.zeroize_secrets();
                        self.ui_state.clear_selection(SshInputFocus::KeyManager(
                            KeyManagerField::Passphrase,
                        ));
                        self.ui_state.clear_selection(SshInputFocus::KeyManager(
                            KeyManagerField::ConfirmPassphrase,
                        ));
                        self.ui_state.key_manager.validation_error = None;
                        self.queue_bg_task(SshBgTask::GenerateKeyPair { request });
                        vec![HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        self.ui_state.key_manager.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SshUiMessage::SelectCopyIdTarget(target) => {
                self.ui_state.key_manager.selected_target = Some(target);
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitCopyId => {
                let keys = self.shared.read().key_manager_runtime.read().keys.clone();
                match self.ui_state.key_manager.validate_copy_id(&keys) {
                    Ok((key_info, target)) => {
                        self.ui_state.key_manager.validation_error = None;
                        self.queue_bg_task(SshBgTask::CopyId {
                            public_key_openssh: key_info.public_key.openssh_public_key.clone(),
                            target,
                        });
                        vec![HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        self.ui_state.key_manager.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SshUiMessage::DismissKeyManagerBanner => {
                self.shared.read().key_manager_runtime.write().banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            // P1.4 Competitor Host Importers
            SshUiMessage::OpenHostImporter => {
                let existing = self.shared.read().saved_profiles.clone();
                self.ui_state
                    .host_importer
                    .refresh_duplicate_flags(&existing);
                self.ui_state.host_importer.error = None;
                self.ui_state.host_importer.banner = None;
                let active_field = self.ui_state.host_importer.active_field();
                self.ui_state.focused_input = Some(SshInputFocus::ImportHosts(active_field));
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_IMPORT_HOSTS)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseHostImporter => {
                self.ui_state.close_host_importer();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportFormat(choice) => {
                self.ui_state.host_importer.format_choice = choice;
                self.ui_state.host_importer.error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportInputMode(mode) => {
                self.ui_state.host_importer.input_mode = mode;
                self.ui_state.host_importer.error = None;
                let active_field = self.ui_state.host_importer.active_field();
                self.ui_state.focused_input = Some(SshInputFocus::ImportHosts(active_field));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportSourcePath(path) => {
                let focus = SshInputFocus::ImportHosts(ImportHostsField::SourcePath);
                self.ui_state.host_importer.source_path = path;
                self.ui_state.host_importer.clear_preview();
                self.ui_state.focused_input = Some(focus);
                self.ui_state.clear_selection(focus);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportPasteContent(content) => {
                let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
                self.ui_state.host_importer.paste_content = normalized;
                self.ui_state.host_importer.error = None;
                self.ui_state
                    .clear_selection(SshInputFocus::ImportHosts(ImportHostsField::PasteContent));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ClearImportPasteContent => {
                self.ui_state.host_importer.paste_content.clear();
                self.ui_state.host_importer.clear_preview();
                self.ui_state
                    .clear_selection(SshInputFocus::ImportHosts(ImportHostsField::PasteContent));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PreviewImport => {
                let existing = self.shared.read().saved_profiles.clone();
                let _ = self.ui_state.host_importer.run_preview(&existing);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PreviewWindowsPuttyRegistry => {
                let existing = self.shared.read().saved_profiles.clone();
                let _ = self
                    .ui_state
                    .host_importer
                    .run_windows_putty_registry_preview(&existing);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleImportHostSelected(idx) => {
                self.ui_state.host_importer.toggle_host_selected(idx);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SelectAllImportHosts(selected) => {
                self.ui_state.host_importer.set_all_selected(selected);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportDuplicatePolicy(policy) => {
                self.ui_state.host_importer.duplicate_policy = policy;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::CommitHostImport => {
                let changed_any = {
                    let mut st = self.shared.write();
                    match self.ui_state.host_importer.commit_import(&mut st) {
                        Ok(summary) => summary.changed_any(),
                        Err(_) => false,
                    }
                };
                if changed_any {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::DismissImportBanner => {
                self.ui_state.host_importer.banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetLatencyEnabled(enabled) => {
                {
                    let mut st = self.shared.write();
                    st.latency_settings.enabled = enabled;
                    if !enabled {
                        st.latency_tracker.clear();
                    }
                    st.bump_ui_revision();
                }
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetLatencyShowInTabTitle(show) => {
                {
                    let mut st = self.shared.write();
                    st.latency_settings.show_in_tab_title = show;
                    st.bump_ui_revision();
                }
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetLatencyIntervalSecs(secs) => {
                {
                    let mut st = self.shared.write();
                    st.latency_settings.interval_secs = secs;
                    st.latency_settings.normalize();
                    st.latency_wake.notify_waiters();
                }
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::ProbeLatencyNow => {
                self.shared.read().latency_wake.notify_waiters();
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleFolderCollapsed(folder_path) => {
                if !self.ui_state.collapsed_folders.remove(&folder_path) {
                    self.ui_state.collapsed_folders.insert(folder_path);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::MoveProfileToFolder { profile_id, folder } => {
                let changed = self
                    .shared
                    .write()
                    .move_profile_to_folder(&profile_id, folder.as_deref());
                if let Some(ref dest) = folder {
                    for ancestor in folder_ancestors(dest) {
                        self.ui_state.collapsed_folders.remove(&ancestor);
                    }
                }
                if changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::OpenMoveToFolderModal(profile) => {
                self.ui_state.open_move_to_folder(&profile);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_MOVE_TO_FOLDER)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::SelectMoveToFolderTarget(target) => {
                self.ui_state.move_to_folder.path_input = target.unwrap_or_default();
                self.ui_state.move_to_folder.selected_index = None;
                self.ui_state.clear_selection(SshInputFocus::MoveFolderPath);
                self.handle_ssh_message(SshUiMessage::ConfirmMoveToFolder)
            }
            SshUiMessage::ConfirmMoveToFolder => {
                let target_folder = self.ui_state.move_to_folder.resolved_target_folder();
                let profile_id = self.ui_state.move_to_folder.profile_id.clone();
                self.ui_state.close_move_to_folder();
                let mut actions = vec![HostAction::CloseOverlay];
                if let Some(pid) = profile_id {
                    let changed = self
                        .shared
                        .write()
                        .move_profile_to_folder(&pid, target_folder.as_deref());
                    if let Some(ref dest) = target_folder {
                        for ancestor in folder_ancestors(dest) {
                            self.ui_state.collapsed_folders.remove(&ancestor);
                        }
                    }
                    if changed {
                        actions.push(self.persist_config_action());
                    }
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::CloseMoveToFolder => {
                self.ui_state.close_move_to_folder();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
        }
    }
}
