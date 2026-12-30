//! Settings tab/search and Z5 modal/popover overlay rendering for `SshUiPlugin`.

use super::SshUiPlugin;
use crate::OVERLAY_AUTH;
use crate::OVERLAY_HARDWARE_TOUCH;
use crate::OVERLAY_HOST_EDITOR;
use crate::OVERLAY_HOST_KEY;
use crate::OVERLAY_IMPORT_HOSTS;
use crate::OVERLAY_KEY_MANAGER;
use crate::OVERLAY_MOVE_TO_FOLDER;
use crate::OVERLAY_NEW_CONNECTION_MENU;
use crate::OVERLAY_TOTP_CODE;
use crate::OVERLAY_TYPE_FILTER_MENU;
use crate::TAB_SSH;
use crate::auth_modals::render_auth_modal;
use crate::auth_modals::render_hardware_key_touch_modal;
use crate::auth_modals::render_host_key_modal;
use crate::folders::render_move_to_folder_modal;
use crate::host_editor::render_host_editor_modal;
use crate::host_importer::render_host_importer_modal;
use crate::i18n::SshKey;
use crate::key_manager::render_key_manager_modal;
use crate::plugin::ensure_agents_probed_async;
use crate::settings_tab::SUB_SSH_CONFIG_SYNC;
use crate::settings_tab::SUB_SSH_CONNECTION;
use crate::settings_tab::SUB_SSH_CREDENTIALS;
use crate::settings_tab::build_ssh_sub_sections;
use crate::settings_tab::render_ssh_overview_header;
use crate::settings_tab::render_ssh_settings_sub_section;
use crate::settings_tab::render_ssh_settings_tab;
use crate::sidebar::compute_sidebar_width;
use crate::sidebar::render_new_connection_menu_popover;
use crate::sidebar::render_type_filter_popover;
use crate::totp_ui::render_totp_code_modal;
use gpui_kit::AnyElement;
use pawsh_plugin_api::AsyncRuntimeService;
use pawsh_plugin_api::OverlayId;
use pawsh_plugin_api::SettingsSearchItem;
use pawsh_plugin_api::SettingsSubSectionDescriptor;
use pawsh_ui::HostActionSink;
use pawsh_ui::WorkspaceRenderView;
use std::sync::atomic::Ordering;

impl SshUiPlugin {
    pub(super) fn settings_sub_sections_impl(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_SSH {
            return Vec::new();
        }
        let (
            vault_status,
            discovered_agents,
            reconnect_policy,
            latency_settings,
            sync_settings,
            sync_status,
        ) = {
            let st = self.shared.read();
            (
                st.vault_status.clone(),
                st.discovered_agents.clone(),
                st.reconnect_policy,
                st.latency_settings,
                st.ssh_config_sync.clone(),
                st.ssh_config_sync_status.clone(),
            )
        };
        build_ssh_sub_sections(
            &vault_status,
            &discovered_agents,
            &reconnect_policy,
            latency_settings,
            &sync_settings,
            &sync_status,
            view,
        )
    }

    pub(super) fn render_settings_overview_header_impl(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SSH {
            return None;
        }
        let handle_override = view
            .services
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());
        ensure_agents_probed_async(&self.shared, handle_override, false);
        let (
            vault_status,
            discovered_agents,
            reconnect_policy,
            latency_settings,
            sync_settings,
            sync_status,
        ) = {
            let st = self.shared.read();
            (
                st.vault_status.clone(),
                st.discovered_agents.clone(),
                st.reconnect_policy,
                st.latency_settings,
                st.ssh_config_sync.clone(),
                st.ssh_config_sync_status.clone(),
            )
        };
        Some(render_ssh_overview_header(
            &vault_status,
            &discovered_agents,
            &reconnect_policy,
            latency_settings,
            &sync_settings,
            &sync_status,
            view,
            sink,
        ))
    }

    pub(super) fn render_settings_sub_section_impl(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SSH {
            return None;
        }
        let handle_override = view
            .services
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());
        ensure_agents_probed_async(&self.shared, handle_override, false);
        let (
            settings,
            vault_status,
            discovered_agents,
            reconnect_policy,
            latency_settings,
            sync_settings,
            sync_status,
        ) = {
            let st = self.shared.read();
            (
                st.credentials_settings,
                st.vault_status.clone(),
                st.discovered_agents.clone(),
                st.reconnect_policy,
                st.latency_settings,
                st.ssh_config_sync.clone(),
                st.ssh_config_sync_status.clone(),
            )
        };
        Some(render_ssh_settings_sub_section(
            sub_section_id,
            settings,
            &vault_status,
            &discovered_agents,
            &reconnect_policy,
            latency_settings,
            &sync_settings,
            &sync_status,
            view,
            sink,
        ))
    }

    pub(super) fn settings_search_items_impl(
        &self,
        _view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSecVault.key())
                .with_anchor(SUB_SSH_CREDENTIALS)
                .with_keywords(["keychain", "credential manager", "secret service", "dpapi"]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsUseSystemStoreTitle.key())
                .with_anchor(SUB_SSH_CREDENTIALS)
                .with_section(SshKey::SettingsSecPolicy.key()),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSaveByDefaultTitle.key())
                .with_anchor(SUB_SSH_CREDENTIALS)
                .with_section(SshKey::SettingsSecPolicy.key()),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsVerifyWindowsTitle.key())
                .with_anchor(SUB_SSH_CREDENTIALS)
                .with_section(SshKey::SettingsSecPolicy.key())
                .with_description(SshKey::SettingsVerifyWindowsDesc.key())
                .with_keywords([
                    SshKey::SettingsVerifyOtherTitle.key(),
                    "windows hello",
                    "touch id",
                    "biometric",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSyncEnableTitle.key())
                .with_anchor(SUB_SSH_CONFIG_SYNC)
                .with_section(SshKey::SettingsSecSync.key())
                .with_description(SshKey::SettingsSyncEnableDesc.key())
                .with_keywords([
                    SshKey::SettingsSyncWatchTitle.key(),
                    SshKey::SettingsSyncNewHostsTitle.key(),
                    SshKey::SettingsSyncNow.key(),
                    SshKey::SettingsSyncPushAll.key(),
                    "~/.ssh/config",
                    "openssh",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsAgentsHeading.key())
                .with_anchor(SUB_SSH_CREDENTIALS)
                .with_section(SshKey::SettingsSecAgents.key())
                .with_keywords([
                    "ssh-agent",
                    "1password",
                    "pageant",
                    "openssh",
                    "ssh_auth_sock",
                    "fido2",
                    "yubikey",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsReconnectEnableTitle.key())
                .with_anchor(SUB_SSH_CONNECTION)
                .with_section(SshKey::SettingsSecReconnect.key())
                .with_keywords([
                    SshKey::SettingsReconnectWakeTitle.key(),
                    SshKey::SettingsReconnectNetTitle.key(),
                    SshKey::SettingsReconnectAttemptsTitle.key(),
                    SshKey::SettingsReconnectUnlimited.key(),
                    "reconnect",
                    "keepalive",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsLatencyEnableTitle.key())
                .with_anchor(SUB_SSH_CONNECTION)
                .with_section(SshKey::SettingsSecLatency.key())
                .with_keywords([
                    SshKey::SettingsLatencyIntervalTitle.key(),
                    "latency",
                    "ping",
                    "rtt",
                    "ms",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsLatencyTabTitle.key())
                .with_anchor(SUB_SSH_CONNECTION)
                .with_section(SshKey::SettingsSecLatency.key())
                .with_description(SshKey::SettingsLatencyTabDesc.key())
                .with_keywords(["tab", "tab title", "latency", "delay", "rtt", "ms", "ping"]),
        ];
        if let Some(st) = self.shared.try_read() {
            items.push(
                SettingsSearchItem::new(TAB_SSH, st.vault_status.display_name.clone())
                    .with_anchor(SUB_SSH_CREDENTIALS)
                    .with_section(SshKey::SettingsSecVault.key()),
            );
            for agent in &st.discovered_agents {
                items.push(
                    SettingsSearchItem::new(TAB_SSH, agent.display_name.clone())
                        .with_anchor(SUB_SSH_CREDENTIALS)
                        .with_section(SshKey::SettingsSecAgents.key())
                        .with_keyword(agent.endpoint.display_path()),
                );
            }
            if let Some(ref p) = st.ssh_config_sync_status.config_path {
                items.push(
                    SettingsSearchItem::new(TAB_SSH, p.display().to_string())
                        .with_anchor(SUB_SSH_CONFIG_SYNC)
                        .with_section(SshKey::SettingsSecSync.key()),
                );
            }
        }
        items
    }

    pub(super) fn render_settings_tab_impl(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SSH {
            return None;
        }
        let handle_override = view
            .services
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());
        ensure_agents_probed_async(&self.shared, handle_override, false);
        let (
            settings,
            vault_status,
            discovered_agents,
            reconnect_policy,
            latency_settings,
            sync_settings,
            sync_status,
        ) = {
            let st = self.shared.read();
            (
                st.credentials_settings,
                st.vault_status.clone(),
                st.discovered_agents.clone(),
                st.reconnect_policy,
                st.latency_settings,
                st.ssh_config_sync.clone(),
                st.ssh_config_sync_status.clone(),
            )
        };
        Some(render_ssh_settings_tab(
            settings,
            &vault_status,
            &discovered_agents,
            &reconnect_policy,
            latency_settings,
            &sync_settings,
            &sync_status,
            view,
            sink,
        ))
    }

    pub(super) fn render_overlay_impl(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let vault_label = self.vault_label();
        match overlay_id.as_str() {
            OVERLAY_HOST_EDITOR => {
                let has_saved = self.resolve_draft_has_saved_credential();
                let has_saved_proxy = self.resolve_draft_has_saved_proxy_password();
                let has_saved_totp = self.resolve_draft_has_saved_totp_secret();
                let (sync_enabled, default_cfg_path) = {
                    let st = self.shared.read();
                    (st.ssh_config_sync.enabled, st.effective_ssh_config_path())
                };
                Some(render_host_editor_modal(
                    &self.ui_state,
                    &vault_label,
                    has_saved,
                    has_saved_proxy,
                    has_saved_totp,
                    sync_enabled,
                    default_cfg_path.as_deref(),
                    view,
                    sink,
                ))
            }
            OVERLAY_HOST_KEY => {
                self.ui_state.active_host_key.as_ref().map(|prompt| {
                    render_host_key_modal(prompt, self.ui_state.prompt_seq, view, sink)
                })
            }
            OVERLAY_AUTH => {
                self.ui_state.active_auth.as_ref().map(|prompt| {
                    render_auth_modal(prompt, &self.ui_state, &vault_label, view, sink)
                })
            }
            OVERLAY_HARDWARE_TOUCH => self.ui_state.active_hardware_touch.as_ref().map(|prompt| {
                render_hardware_key_touch_modal(prompt, self.ui_state.prompt_seq, view, sink)
            }),
            OVERLAY_TOTP_CODE => {
                if !self.ui_state.totp_viewer.is_open() {
                    return None;
                }
                let mut viewer = self.ui_state.totp_viewer.clone();
                if viewer.loading {
                    let st = self.shared.read();
                    let current_gen = st.totp_viewer_generation.load(Ordering::Acquire);
                    let loaded = st.totp_loaded_secret.read().clone();
                    if let Some((loaded_gen, pid, res)) = loaded
                        && loaded_gen == current_gen
                    {
                        viewer.apply_loaded_secret(&pid, res);
                    }
                }
                Some(render_totp_code_modal(&viewer, view, sink))
            }
            OVERLAY_KEY_MANAGER => {
                let (runtime, saved, imported, live_sessions, use_system_vault) = {
                    let st = self.shared.read();
                    (
                        st.key_manager_runtime.read().clone(),
                        st.saved_profiles.clone(),
                        st.imported_profiles.clone(),
                        st.session_registry.list(),
                        st.credentials_settings.use_system_store,
                    )
                };
                Some(render_key_manager_modal(
                    &self.ui_state,
                    &runtime,
                    &saved,
                    &imported,
                    &live_sessions,
                    &vault_label,
                    use_system_vault,
                    view,
                    sink,
                ))
            }
            OVERLAY_IMPORT_HOSTS => Some(render_host_importer_modal(&self.ui_state, view, sink)),
            OVERLAY_MOVE_TO_FOLDER => {
                let saved = self.shared.read().saved_profiles.clone();
                Some(render_move_to_folder_modal(
                    &self.ui_state,
                    &saved,
                    view,
                    sink,
                ))
            }
            OVERLAY_NEW_CONNECTION_MENU => {
                let stored_w = self.shared.read().sidebar_width;
                let eff_w = compute_sidebar_width(stored_w, view.viewport_metrics());
                Some(render_new_connection_menu_popover(eff_w, view, sink))
            }
            OVERLAY_TYPE_FILTER_MENU => {
                let (stored_w, ssh_count) = {
                    let st = self.shared.read();
                    (
                        st.sidebar_width,
                        st.saved_profiles.len() + st.imported_profiles.len(),
                    )
                };
                let eff_w = compute_sidebar_width(stored_w, view.viewport_metrics());
                Some(render_type_filter_popover(
                    eff_w,
                    ssh_count,
                    &self.ui_state,
                    view,
                    sink,
                ))
            }
            _ => None,
        }
    }
}
