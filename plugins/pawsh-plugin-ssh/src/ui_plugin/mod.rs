//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.ssh"` contributing:
//! - `TitlebarSlot::Left` sidebar toggle button
//! - Collapsible animated `264px` SSH & Sessions sidebar
//! - `StatusAlign::Left` SSH reconnect chip for errored/disconnected SSH sessions
//! - Z5 modals: Host Editor (`pawsh.ssh.host_editor`), Host Key (`pawsh.ssh.host_key`),
//!   and Interactive Auth (`pawsh.ssh.auth`)
//! - Complete keyboard (`handle_key_down`) & clipboard paste (`handle_paste`) handling

mod dispatch;
mod lifecycle;
mod overlays;
mod status;
mod tasks;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::tasks::execute_totp_load_for_test;
use self::tasks::sync_windows_parent_hwnd;
pub(crate) use self::tasks::{SshBgTask, VaultTask};

use crate::CMD_IMPORT_HOSTS;
use crate::CMD_KEY_MANAGER;
use crate::CMD_NEW_HOST;
use crate::CMD_OPEN_SIDEBAR;
use crate::CMD_RECONNECT;
use crate::CMD_SYNC_SSH_CONFIG;
use crate::CMD_TOGGLE_SIDEBAR;
use crate::OVERLAY_AUTH;
use crate::OVERLAY_HOST_EDITOR;
use crate::OVERLAY_HOST_KEY;
use crate::OVERLAY_IMPORT_HOSTS;
use crate::OVERLAY_KEY_MANAGER;
use crate::OVERLAY_MOVE_TO_FOLDER;
use crate::OVERLAY_TOTP_CODE;
use crate::PLUGIN_ID;
use crate::TAB_SSH;
use crate::i18n::SshKey;
use crate::latency::ensure_ssh_latency_monitor_task;
use crate::plugin::SshPluginConfig;
use crate::plugin::SshSharedState;
use crate::plugin::ssh_capabilities;
use crate::sidebar::resolve_direct_connect_entry;
use crate::state::SidebarFilterCache;
use crate::state::SshInputFocus;
use crate::state::SshUiMessage;
use crate::state::SshUiState;
use gpui_kit::AnyElement;
use gpui_kit::App;
use gpui_kit::Keystroke;
use gpui_kit::Window;
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::AsyncRuntimeService;
use pawsh_plugin_api::CommandId;
use pawsh_plugin_api::HookFlags;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::HostEvent;
use pawsh_plugin_api::OverlayId;
use pawsh_plugin_api::PluginActions;
use pawsh_plugin_api::PluginCapabilities;
use pawsh_plugin_api::SettingsSearchItem;
use pawsh_plugin_api::SettingsSubSectionDescriptor;
use pawsh_plugin_api::SettingsTabDescriptor;
use pawsh_plugin_api::StatusAlign;
use pawsh_plugin_api::TerminalBarDock;
use pawsh_plugin_api::TitlebarButtonDescriptor;
use pawsh_plugin_api::TitlebarSlot;
use pawsh_ssh::SSH_TRANSPORT_ID;
#[cfg(test)]
use pawsh_ssh::{ProfileId, totp_credential_key};
use pawsh_ui::FormKeyDispatch;
use pawsh_ui::HostActionSink;
use pawsh_ui::IconName;
use pawsh_ui::SidebarRenderOutput;
use pawsh_ui::TabSummary;
use pawsh_ui::UiPlugin;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::motion::PresenceController;
use pawsh_ui::motion::SpringPreset;
use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// GPUI foreground-thread UI plugin companion to [`crate::SshPlugin`].
pub struct SshUiPlugin {
    shared: Arc<RwLock<SshSharedState>>,
    ui_state: SshUiState,
    sidebar_presence: PresenceController,
    filter_cache: SidebarFilterCache,
    pending_vault_tasks: Vec<VaultTask>,
    pending_bg_tasks: Vec<SshBgTask>,
    ui_refresh_task: Option<gpui_kit::Task<()>>,
    /// 1-second live TOTP countdown timer active ONLY while `OVERLAY_TOTP_CODE` or a Host Editor
    /// live TOTP preview is open (dropped immediately when closed/deactivated -> zero idle wakeups).
    totp_tick_task: Option<gpui_kit::Task<()>>,
}

impl SshUiPlugin {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        let initial_open = shared.read().sidebar_open;
        Self {
            shared,
            ui_state: SshUiState::new(),
            sidebar_presence: PresenceController::new(initial_open, &MotionPolicy::instant())
                .with_spring(SpringPreset::Smooth),
            filter_cache: SidebarFilterCache::new(),
            pending_vault_tasks: Vec::new(),
            pending_bg_tasks: Vec::new(),
            ui_refresh_task: None,
            totp_tick_task: None,
        }
    }

    pub fn ui_state(&self) -> &SshUiState {
        &self.ui_state
    }

    #[cfg(test)]
    pub(crate) fn ui_state_mut_for_test(&mut self) -> &mut SshUiState {
        &mut self.ui_state
    }

    #[cfg(test)]
    pub(crate) fn handle_ssh_message_for_test(&mut self, msg: SshUiMessage) -> Vec<HostAction> {
        self.handle_ssh_message(msg)
    }

    #[cfg(test)]
    pub(crate) fn process_host_event_for_test(&mut self, ev: &HostEvent) -> Vec<HostAction> {
        self.process_host_event(ev)
    }

    #[cfg(test)]
    pub(crate) fn has_pending_totp_store_for_test(&self, profile_id: &ProfileId) -> bool {
        let expected = totp_credential_key(profile_id);
        self.pending_vault_tasks
            .iter()
            .any(|t| matches!(t, VaultTask::Store { key, .. } if key == &expected))
    }

    #[cfg(test)]
    pub(crate) fn invalidate_totp_viewer_for_test(&mut self) {
        self.invalidate_totp_viewer_session();
    }

    pub fn filter_cache(&self) -> &SidebarFilterCache {
        &self.filter_cache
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
        window: &mut Window,
        cx: &mut App,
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
        sync_windows_parent_hwnd(&self.shared, window);
        self.sidebar_presence.set_immediate(open);
        self.filter_cache.clear();
        self.queue_vault_task(VaultTask::ProbeStatus);
        self.flush_vault_tasks(window, cx);
        self.ensure_ui_refresh_task(window, cx);
        self.sync_ssh_config_watcher();
        ensure_ssh_latency_monitor_task(&self.shared);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.perform_deactivate()
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_TRANSPORT_INTERACTION
            | HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_STATE_CHANGED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
            | HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if matches!(
            view.active_overlay.map(OverlayId::as_str),
            Some(
                OVERLAY_HOST_KEY
                    | OVERLAY_AUTH
                    | OVERLAY_HOST_EDITOR
                    | OVERLAY_KEY_MANAGER
                    | OVERLAY_IMPORT_HOSTS
                    | OVERLAY_TOTP_CODE
                    | OVERLAY_MOVE_TO_FOLDER
            )
        ) {
            return true;
        }
        view.active_overlay.is_none()
            && !view.settings_open
            && view.active_popover.is_none()
            && self.sidebar_presence.is_visible()
            && self.ui_state.focused_input == Some(SshInputFocus::SidebarFilter)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(ssh_msg) = msg.downcast::<SshUiMessage>() else {
            return Vec::new();
        };
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.handle_ssh_message(*ssh_msg);
        self.ensure_ui_refresh_task(window, cx);
        self.sync_totp_tick_task(window, cx);
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        actions
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.process_host_event(event);
        self.flush_vault_tasks(window, cx);
        actions
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        sync_windows_parent_hwnd(&self.shared, window);
        if let Some(async_svc) = view.services.get::<AsyncRuntimeService>() {
            self.shared
                .write()
                .set_runtime_handle(async_svc.handle().clone());
        }
        let actions = match command_id.as_str() {
            CMD_TOGGLE_SIDEBAR => self.toggle_sidebar(),
            CMD_OPEN_SIDEBAR => {
                let opened = {
                    let mut st = self.shared.write();
                    if st.sidebar_open {
                        false
                    } else {
                        st.sidebar_open = true;
                        true
                    }
                };
                if opened {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            CMD_NEW_HOST => {
                let sync_default = self.shared.read().should_sync_new_hosts();
                self.ui_state.open_new_host_with_sync(sync_default);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_SYNC_SSH_CONFIG => {
                let saved_changed = self.shared.write().reconcile_from_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            CMD_KEY_MANAGER => self.handle_ssh_message(SshUiMessage::OpenKeyManager),
            CMD_IMPORT_HOSTS => self.handle_ssh_message(SshUiMessage::OpenHostImporter),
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
        };
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if active_overlay.is_none()
            && sidebar_visible
            && self.ui_state.focused_input == Some(SshInputFocus::SidebarFilter)
            && FormKeyDispatch::is_submit_key(keystroke)
            && let Some(entry) = resolve_direct_connect_entry(
                &self.ui_state.sidebar_filter,
                self.ui_state.sidebar_type_filter.as_deref(),
                view,
            )
        {
            return Some(vec![
                HostAction::OpenTab(entry.target),
                HostAction::NotifyPluginUi,
            ]);
        }
        let outcome = self.ui_state.handle_key_down_with_cx(
            keystroke,
            active_overlay,
            sidebar_visible,
            cx,
        )?;
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.apply_input_outcome(outcome);
        self.sync_totp_tick_task(window, cx);
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        Some(actions)
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if self
            .ui_state
            .handle_paste(text, active_overlay, sidebar_visible)
        {
            let mut actions = Vec::with_capacity(2);
            let wants_tick = self.needs_totp_tick();
            let is_running = self.shared.read().totp_tick_running.load(Ordering::Acquire);
            if wants_tick != is_running {
                actions.push(ACTIONS.message(SshUiMessage::SyncTotpTick));
            }
            actions.push(HostAction::NotifyPluginUi);
            Some(actions)
        } else {
            None
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if self
            .ui_state
            .handle_text_input(text, active_overlay, sidebar_visible)
        {
            let mut actions = Vec::with_capacity(2);
            let wants_tick = self.needs_totp_tick();
            let is_running = self.shared.read().totp_tick_running.load(Ordering::Acquire);
            if wants_tick != is_running {
                actions.push(ACTIONS.message(SshUiMessage::SyncTotpTick));
            }
            actions.push(HostAction::NotifyPluginUi);
            Some(actions)
        } else {
            None
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        self.ui_state
            .copy_focused_selection(active_overlay, sidebar_visible)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.ssh.sidebar".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Left,
            label: SshKey::TitlebarSidebarLabel.key().to_string(),
            icon_path: Some(IconName::Sidebar.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_impl(slot, view, sink)
    }

    fn render_tab_badge(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        self.render_tab_badge_impl(tab, view)
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        self.render_sidebar_impl(view, window, sink)
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_status_segments_impl(align, view, sink)
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_terminal_bar_impl(dock, view, sink)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SSH.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: SshKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Server.asset_path().to_string()),
            priority: 40,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        if tab_id == TAB_SSH {
            Some(SshKey::SettingsTabDesc.key().to_string())
        } else {
            None
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        self.settings_sub_sections_impl(tab_id, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.render_settings_overview_header_impl(tab_id, view, sink)
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.render_settings_sub_section_impl(tab_id, sub_section_id, view, sink)
    }

    fn clear_settings_input_focus(&mut self) {}

    fn settings_search_items(&self, view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        self.settings_search_items_impl(view)
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.render_settings_tab_impl(tab_id, view, sink)
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.render_overlay_impl(overlay_id, view, sink)
    }
}
