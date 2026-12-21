//! Cross-platform native OS command completion notifications plugin (`pawsh.notifications`).
//!
//! Uses GPUI 0.3's built-in system notification API (`App::show_system_notification` /
//! `App::dismiss_system_notification`) backed by Windows WinRT Toast Notifications, macOS
//! `UNUserNotificationCenter`, and Linux XDG D-Bus notifications with zero external crates.

pub mod i18n;
pub mod state;

mod settings_tab;

pub use state::{
    ActiveNotificationEntry, BELL_COOLDOWN, CommandFinishedInput, DEFAULT_IGNORED_COMMANDS,
    DURATION_PRESETS_SECS, MAX_COMMAND_PREVIEW_CHARS, NotificationPayload, NotificationsConfig,
    NotificationsMessage, NotificationsState, NotifyFocusScope, NotifyStatusFilter, SessionBinding,
    TEST_NOTIFICATION_TAG, bell_notification_tag, build_test_notification,
    command_notification_tag, default_ignored_commands, evaluate_bell, evaluate_command_finished,
    extract_command_program, format_duration_ms, format_exit_code, format_ignored_commands_csv,
    is_command_ignored, normalize_program_name, parse_ignored_commands_csv,
    sanitize_command_preview,
};

use gpui::{AnyElement, App, Keystroke, SharedString, SystemNotification, Window};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsTabDescriptor, WorkspaceHub,
};
use pawsh_ui::components::{TextEditOutcome, TextEditState};
use pawsh_ui::{HostActionSink, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub const PLUGIN_ID: &str = "pawsh.notifications";
pub const TAB_NOTIFICATIONS: &str = "notifications";
pub const CMD_TOGGLE: &str = "notifications.toggle";
pub const CMD_TEST: &str = "notifications.test";
pub const CMD_OPEN_SETTINGS: &str = "notifications.open_settings";
pub const ICON_BELL_ASSET_PATH: &str = "icons/pawsh-notifications-bell.svg";

const ICON_BELL_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000000" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/></svg>"##;

const CAPABILITIES: PluginCapabilities = PluginCapabilities::SESSION_HOOKS
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::CONFIG_STORAGE);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_COMMAND_FINISHED
    .union(HookFlags::ON_BELL)
    .union(HookFlags::ON_SESSION_OPENED)
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.notifications` sharing synchronized configuration and notification tracking state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(NotificationsState::default()));
    let hub: Arc<RwLock<Option<Arc<dyn WorkspaceHub>>>> = Arc::new(RwLock::new(None));
    let initial_csv = format_ignored_commands_csv(&default_ignored_commands());
    (
        Box::new(NotificationsPlugin {
            shared: Arc::clone(&shared),
            hub: Arc::clone(&hub),
        }),
        Box::new(NotificationsUiPlugin {
            shared,
            hub,
            ignored_edit: TextEditState::new(initial_csv),
            ignored_focused: false,
        }),
    )
}

/// Zero-UI lifecycle plugin registering `en`/`zh-CN` translations, bell SVG, commands, and hooks.
pub struct NotificationsPlugin {
    shared: Arc<RwLock<NotificationsState>>,
    hub: Arc<RwLock<Option<Arc<dyn WorkspaceHub>>>>,
}

impl PawshPlugin for NotificationsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Notifications",
            version: env!("CARGO_PKG_VERSION"),
            description: "Show native OS system notifications when long-running terminal commands finish.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.command_blocks"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_BELL_ASSET_PATH, ICON_BELL_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.write().activate_with(ctx.raw_config());
        *self.hub.write() = ctx
            .services()
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|boxed| Arc::clone(&*boxed));
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE, PLUGIN_ID, "Toggle Command Notifications")
                .with_description(
                    "Enable or disable native OS notifications when terminal commands finish",
                )
                .with_category("Terminal")
                .with_icon(ICON_BELL_ASSET_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TEST, PLUGIN_ID, "Send Test System Notification")
                .with_description(
                    "Dispatch a test OS notification to verify notification center delivery",
                )
                .with_category("Terminal")
                .with_icon(ICON_BELL_ASSET_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Notification Settings")
                .with_description(
                    "Configure command completion notification rules, duration threshold, and filters",
                )
                .with_category("Preferences")
                .with_icon(ICON_BELL_ASSET_PATH),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let _ = self.shared.write().deactivate();
        *self.hub.write() = None;
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = NotificationsConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin dispatching native OS notifications and rendering Settings UI.
pub struct NotificationsUiPlugin {
    shared: Arc<RwLock<NotificationsState>>,
    hub: Arc<RwLock<Option<Arc<dyn WorkspaceHub>>>>,
    ignored_edit: TextEditState,
    ignored_focused: bool,
}

impl NotificationsUiPlugin {
    fn save_config_action(config: &NotificationsConfig) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: config.to_toml(),
        }
    }

    fn tab_is_interactive(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_NOTIFICATIONS)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn sync_ignored_edit_from_config(&mut self) {
        let csv = format_ignored_commands_csv(&self.shared.read().config.ignored_commands);
        if self.ignored_edit.text() != csv {
            self.ignored_edit = TextEditState::new(csv);
        }
    }

    fn commit_ignored_edit(&self) -> Vec<HostAction> {
        let parsed = parse_ignored_commands_csv(self.ignored_edit.text());
        let mut guard = self.shared.write();
        guard.config.ignored_commands = parsed;
        let save = Self::save_config_action(&guard.config);
        vec![save, HostAction::NotifyPluginUi]
    }

    fn dispatch_payload(payload: NotificationPayload, cx: &App) {
        cx.show_system_notification(SystemNotification {
            tag: SharedString::from(payload.tag),
            title: SharedString::from(payload.title),
            body: SharedString::from(payload.body),
            actions: Vec::new(),
        });
    }

    fn dismiss_tags(tags: Vec<String>, cx: &App) {
        for tag in tags {
            cx.dismiss_system_notification(&tag).detach();
        }
    }

    fn send_test_notification(&self, cx: &App) -> Vec<HostAction> {
        let payload = build_test_notification();
        Self::dispatch_payload(payload, cx);
        let mut guard = self.shared.write();
        guard.test_sent_feedback = true;
        guard.total_sent = guard.total_sent.saturating_add(1);
        vec![HostAction::NotifyPluginUi]
    }

    fn resolve_session_binding(&self, session_id: pawsh_core::SessionId) -> Option<SessionBinding> {
        if let Some(existing) = self.shared.read().sessions.get(&session_id).cloned() {
            return Some(existing);
        }
        let hub = self.hub.read().clone()?;
        hub.list_targets()
            .into_iter()
            .find(|t| t.session_id == session_id)
            .map(|t| SessionBinding {
                window_id: t.window_id.as_u64(),
                tab_id: t.tab_id,
                pane_id: t.pane_id,
                title: if t.tab_title.is_empty() {
                    t.label
                } else {
                    t.tab_title
                },
            })
    }

    /// Pure message handler (non-test-notification messages can also be driven headlessly).
    pub fn process_message(
        &mut self,
        msg: &NotificationsMessage,
        cx: Option<&App>,
    ) -> Vec<HostAction> {
        match msg {
            NotificationsMessage::SetEnabled(v) => {
                let mut guard = self.shared.write();
                guard.config.enabled = *v;
                if !*v {
                    self.ignored_focused = false;
                }
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetFocusScope(scope) => {
                let mut guard = self.shared.write();
                guard.config.focus_scope = *scope;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetStatusFilter(filter) => {
                let mut guard = self.shared.write();
                guard.config.status_filter = *filter;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetMinDurationSecs(secs) => {
                let mut guard = self.shared.write();
                guard.config.min_duration_secs = *secs;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetIncludeCommandText(v) => {
                let mut guard = self.shared.write();
                guard.config.include_command_text = *v;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetIncludeExitCode(v) => {
                let mut guard = self.shared.write();
                guard.config.include_exit_code = *v;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetNotifyOnBell(v) => {
                let mut guard = self.shared.write();
                guard.config.notify_on_bell = *v;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            NotificationsMessage::FocusIgnoredInput(focused) => {
                self.ignored_focused = *focused;
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetIgnoredSelection { anchor, cursor } => {
                self.ignored_focused = true;
                self.ignored_edit.set_selection(*anchor, *cursor);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::ClearIgnoredInput => {
                self.ignored_edit.set_text(String::new());
                self.ignored_focused = true;
                self.commit_ignored_edit()
            }
            NotificationsMessage::SendTestNotification => {
                if let Some(app) = cx {
                    self.send_test_notification(app)
                } else {
                    self.shared.write().test_sent_feedback = true;
                    vec![HostAction::NotifyPluginUi]
                }
            }
            NotificationsMessage::OpenCommandBlocksSettings => {
                self.ignored_focused = false;
                vec![HostAction::OpenSettingsTab("command_blocks".to_string())]
            }
            NotificationsMessage::ResetDefaults => {
                let default_cfg = NotificationsConfig::default();
                let csv = format_ignored_commands_csv(&default_cfg.ignored_commands);
                self.ignored_edit = TextEditState::new(csv);
                self.ignored_focused = false;
                let mut guard = self.shared.write();
                guard.config = default_cfg;
                guard.test_sent_feedback = false;
                let save = Self::save_config_action(&guard.config);
                vec![save, HostAction::NotifyPluginUi]
            }
        }
    }
}

impl UiPlugin for NotificationsUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        68
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut guard = self.shared.write();
            if !guard.active {
                guard.activate_with(config);
            }
        }
        self.sync_ignored_edit_from_config();
        self.ignored_focused = false;
        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, cx: &mut App) -> Vec<HostAction> {
        self.ignored_focused = false;
        let tags = self.shared.write().deactivate();
        Self::dismiss_tags(tags, cx);
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::CommandFinished {
                window_id,
                tab_id,
                pane_id,
                session_id,
                block_id,
                command,
                exit_code,
                duration_ms,
                cwd: _,
                session_title,
                window_focused,
                pane_focused,
            } => {
                let payload = {
                    let mut guard = self.shared.write();
                    if !guard.active {
                        return Vec::new();
                    }
                    guard.record_session_binding(
                        *session_id,
                        *window_id,
                        *tab_id,
                        *pane_id,
                        session_title,
                    );
                    let input = CommandFinishedInput {
                        window_id: *window_id,
                        tab_id: *tab_id,
                        pane_id: *pane_id,
                        block_id: *block_id,
                        command,
                        exit_code: *exit_code,
                        duration_ms: *duration_ms,
                        session_title,
                        window_focused: *window_focused,
                        pane_focused: *pane_focused,
                    };
                    let eval = evaluate_command_finished(&guard.config, &input);
                    if let Some(ref p) = eval {
                        guard.track_sent_notification(
                            p.tag.clone(),
                            *session_id,
                            *tab_id,
                            *pane_id,
                        );
                    }
                    eval
                };
                if let Some(payload) = payload {
                    tracing::debug!(
                        tag = %payload.tag,
                        title = %payload.title,
                        "dispatching command completion system notification"
                    );
                    Self::dispatch_payload(payload, cx);
                }
                Vec::new()
            }
            HostEvent::SessionBell { session_id } => {
                let Some(binding) = self.resolve_session_binding(*session_id) else {
                    return Vec::new();
                };
                let window_focused = window.is_window_active();
                let payload = {
                    let mut guard = self.shared.write();
                    if !guard.active || !guard.config.enabled || !guard.config.notify_on_bell {
                        return Vec::new();
                    }
                    let pane_focused = match (guard.active_tab, guard.active_pane) {
                        (Some(tab), Some(pane)) => tab == binding.tab_id && pane == binding.pane_id,
                        (Some(tab), None) => tab == binding.tab_id,
                        (None, Some(pane)) => pane == binding.pane_id,
                        (None, None) => true,
                    };
                    let Some(payload) =
                        evaluate_bell(&guard.config, &binding, window_focused, pane_focused)
                    else {
                        return Vec::new();
                    };
                    if !guard.check_and_record_bell_cooldown(*session_id, Instant::now()) {
                        return Vec::new();
                    }
                    guard.track_sent_notification(
                        payload.tag.clone(),
                        *session_id,
                        binding.tab_id,
                        binding.pane_id,
                    );
                    Some(payload)
                };
                if let Some(payload) = payload {
                    Self::dispatch_payload(payload, cx);
                }
                Vec::new()
            }
            HostEvent::SessionOpened { session_id, target } => {
                self.shared
                    .write()
                    .update_session_title(*session_id, &target.display_label());
                Vec::new()
            }
            HostEvent::SessionTitleChanged { session_id, title } => {
                self.shared.write().update_session_title(*session_id, title);
                Vec::new()
            }
            HostEvent::ActiveTabChanged(tab_id) => {
                let tags = self.shared.write().take_tags_for_tab(*tab_id);
                Self::dismiss_tags(tags, cx);
                Vec::new()
            }
            HostEvent::ActivePaneChanged(pane_id) => {
                self.ignored_focused = false;
                let tags = self.shared.write().take_tags_for_pane(*pane_id);
                Self::dismiss_tags(tags, cx);
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                let tags = self.shared.write().forget_session(*session_id);
                Self::dismiss_tags(tags, cx);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE => {
                let next = !self.shared.read().config.enabled;
                self.process_message(&NotificationsMessage::SetEnabled(next), Some(cx))
            }
            CMD_TEST => self.process_message(&NotificationsMessage::SendTestNotification, Some(cx)),
            CMD_OPEN_SETTINGS => {
                vec![HostAction::OpenSettingsTab(TAB_NOTIFICATIONS.to_string())]
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<NotificationsMessage>() else {
            return Vec::new();
        };
        self.process_message(&action, Some(cx))
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) {
            self.ignored_focused = false;
            return None;
        }
        if !self.ignored_focused || !self.shared.read().config.enabled {
            return None;
        }
        let has_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
        if !has_cmd
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.function
            && matches!(keystroke.key.as_str(), "escape" | "enter")
        {
            self.ignored_focused = false;
            let actions = self.commit_ignored_edit();
            self.sync_ignored_edit_from_config();
            return Some(actions);
        }

        match self.ignored_edit.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::TextChanged => Some(self.commit_ignored_edit()),
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => {
                if !has_cmd
                    && !keystroke.modifiers.alt
                    && !keystroke.modifiers.function
                    && keystroke.key == "space"
                    && self.ignored_edit.insert_str(" ")
                {
                    return Some(self.commit_ignored_edit());
                }
                None
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::tab_is_interactive(view) || !self.ignored_focused {
            return None;
        }
        Some(self.ignored_edit.copy_text(false).unwrap_or_default())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) || !self.ignored_focused {
            return None;
        }
        let clean = text.replace(['\r', '\n'], ", ");
        if self.ignored_edit.insert_str(&clean) {
            Some(self.commit_ignored_edit())
        } else {
            Some(vec![HostAction::NotifyPluginUi])
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) || !self.ignored_focused {
            return None;
        }
        if self.ignored_edit.insert_str(text) {
            Some(self.commit_ignored_edit())
        } else {
            Some(vec![HostAction::NotifyPluginUi])
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_NOTIFICATIONS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: pawsh_core::t("notifications.tab.title").into_owned(),
            icon_path: Some(ICON_BELL_ASSET_PATH.to_string()),
            priority: 68,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_NOTIFICATIONS {
            return None;
        }
        let snapshot = self.shared.read().clone();
        if !snapshot.active {
            return None;
        }
        Some(settings_tab::render_settings_tab(
            &snapshot,
            &self.ignored_edit,
            self.ignored_focused,
            view,
            sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, div, px, size};
    use pawsh_core::{Locale, PaneId, SessionId, TabId, global_i18n};
    use pawsh_plugin_api::PluginHost;
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::time::Duration;

    fn register_test_translations() {
        let i18n = global_i18n();
        i18n.set_locale(Locale::En);
        i18n.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
    }

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        let en_keys: HashSet<&str> = i18n::BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let zh_keys: HashSet<&str> = i18n::BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), i18n::BUNDLE_EN.entries.len());
        assert_eq!(zh_keys.len(), i18n::BUNDLE_ZH_CN.entries.len());
        assert_eq!(en_keys, zh_keys, "EN and ZH-CN keys must match 1:1");
        for (_, v) in i18n::BUNDLE_EN
            .entries
            .iter()
            .chain(i18n::BUNDLE_ZH_CN.entries)
        {
            assert_ne!(v.trim(), "");
        }

        let cmd_en: HashSet<&str> = i18n::CMD_BUNDLE_EN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let cmd_zh: HashSet<&str> = i18n::CMD_BUNDLE_ZH_CN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(cmd_en, cmd_zh, "CMD EN and ZH-CN keys must match 1:1");
    }

    #[test]
    fn config_roundtrips_and_defaults_are_sane() {
        let def = NotificationsConfig::default();
        assert!(def.enabled);
        assert_eq!(def.focus_scope, NotifyFocusScope::UnfocusedWindowOrTab);
        assert_eq!(def.min_duration_secs, 3);
        assert_eq!(def.status_filter, NotifyStatusFilter::All);
        assert!(def.include_command_text);
        assert!(def.include_exit_code);
        assert!(!def.notify_on_bell);
        assert!(def.ignored_commands.iter().any(|c| c == "vim"));

        let custom = NotificationsConfig {
            enabled: true,
            focus_scope: NotifyFocusScope::Always,
            min_duration_secs: 10,
            status_filter: NotifyStatusFilter::FailedOnly,
            include_command_text: false,
            include_exit_code: true,
            notify_on_bell: true,
            ignored_commands: vec!["nvim".to_string(), "htop".to_string()],
        };
        let raw = custom.to_toml();
        assert_eq!(NotificationsConfig::from_toml(Some(&raw)), custom);
        assert_eq!(NotificationsConfig::from_toml(None), def);
    }

    #[test]
    fn trigger_rules_enforce_duration_focus_status_ignored_and_formatting() {
        register_test_translations();
        let tab_id = TabId::new();
        let pane_id = PaneId::new();
        let cfg = NotificationsConfig::default();

        let make_ev =
            |cmd: &'static str, exit_code, duration_ms, win_f, pane_f| CommandFinishedInput {
                window_id: 42,
                tab_id,
                pane_id,
                block_id: 7,
                command: cmd,
                exit_code,
                duration_ms,
                session_title: "PowerShell",
                window_focused: win_f,
                pane_focused: pane_f,
            };

        // 1. Duration threshold (default 3s): 2999ms skipped, 3000ms triggers.
        assert!(
            evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 2_999, false, false))
                .is_none()
        );
        let ok = evaluate_command_finished(
            &cfg,
            &make_ev("cargo test --workspace", Some(0), 12_400, false, true),
        )
        .expect("unfocused window >= 3s should notify");
        assert_eq!(
            ok.tag,
            format!("pawsh.cmd:42:{}:{}:7", tab_id.as_u64(), pane_id.as_u64())
        );
        assert!(ok.title.contains("Command succeeded"));
        assert!(ok.title.contains("12s"));
        assert!(ok.body.contains("cargo test --workspace"));
        assert!(ok.body.contains("PowerShell"));

        // 2. Focus scope rules.
        assert!(
            evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 5_000, true, true))
                .is_none(),
            "active window + active pane must be skipped under UnfocusedWindowOrTab"
        );
        assert!(
            evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 5_000, true, false))
                .is_some(),
            "background tab must notify under UnfocusedWindowOrTab"
        );
        let win_only = NotificationsConfig {
            focus_scope: NotifyFocusScope::UnfocusedWindowOnly,
            ..cfg.clone()
        };
        assert!(
            evaluate_command_finished(
                &win_only,
                &make_ev("cargo test", Some(0), 5_000, true, false)
            )
            .is_none()
        );
        assert!(
            evaluate_command_finished(
                &win_only,
                &make_ev("cargo test", Some(0), 5_000, false, true)
            )
            .is_some()
        );
        let always = NotificationsConfig {
            focus_scope: NotifyFocusScope::Always,
            min_duration_secs: 0,
            ..cfg.clone()
        };
        assert!(
            evaluate_command_finished(&always, &make_ev("echo hi", Some(0), 50, true, true))
                .is_some()
        );

        // 3. Status filter & Win32 HRESULT hex exit code formatting.
        let failed_only = NotificationsConfig {
            status_filter: NotifyStatusFilter::FailedOnly,
            ..cfg.clone()
        };
        assert!(
            evaluate_command_finished(
                &failed_only,
                &make_ev("cargo test", Some(0), 5_000, false, false)
            )
            .is_none()
        );
        let err_nt = evaluate_command_finished(
            &failed_only,
            &make_ev("app.exe", Some(-1_073_741_510), 4_200, false, false),
        )
        .expect("failed command should notify");
        assert!(err_nt.title.contains("0xC000013A"));

        let succeeded_only = NotificationsConfig {
            status_filter: NotifyStatusFilter::SucceededOnly,
            ..cfg.clone()
        };
        assert!(
            evaluate_command_finished(
                &succeeded_only,
                &make_ev("cargo test", Some(1), 5_000, false, false)
            )
            .is_none()
        );

        // 4. Privacy toggle hides command text.
        let no_cmd = NotificationsConfig {
            include_command_text: false,
            include_exit_code: false,
            ..cfg.clone()
        };
        let priv_note = evaluate_command_finished(
            &no_cmd,
            &make_ev(
                "curl -H 'Authorization: secret'",
                Some(2),
                5_000,
                false,
                false,
            ),
        )
        .unwrap();
        assert!(!priv_note.body.contains("secret"));
        assert!(!priv_note.title.contains('2'));

        // 5. Ignored commands (including env prefix, wrapper, path, .exe).
        for ignored_cmd in [
            "vim README.md",
            "RUST_LOG=debug sudo -E /usr/bin/nvim src/main.rs",
            "C:\\Tools\\HTOP.EXE",
            "ssh prod-box",
            "tmux attach",
        ] {
            assert!(
                evaluate_command_finished(
                    &cfg,
                    &make_ev(ignored_cmd, Some(0), 60_000, false, false)
                )
                .is_none(),
                "expected ignored command to be skipped: {ignored_cmd}"
            );
        }
    }

    #[test]
    fn ignored_csv_parsing_and_bell_cooldown_and_auto_dismiss_tracking() {
        assert_eq!(
            parse_ignored_commands_csv("VIM, /usr/bin/nvim, htop.exe; vim, "),
            vec!["vim", "nvim", "htop"]
        );
        assert_eq!(
            extract_command_program("FOO=1 BAR=2 sudo -u root /bin/less file.log").as_deref(),
            Some("less")
        );
        assert_eq!(
            sanitize_command_preview("cargo   test\r\n\t--all"),
            "cargo test --all"
        );
        let long_cmd = "a".repeat(150);
        let preview = sanitize_command_preview(&long_cmd);
        assert_eq!(preview.chars().count(), MAX_COMMAND_PREVIEW_CHARS);
        assert!(preview.ends_with('…'));

        let mut st = NotificationsState::default();
        let sid = SessionId::new();
        let tab = TabId::new();
        let pane = PaneId::new();
        let t0 = Instant::now();
        assert!(st.check_and_record_bell_cooldown(sid, t0));
        assert!(!st.check_and_record_bell_cooldown(sid, t0 + Duration::from_millis(500)));
        assert!(st.check_and_record_bell_cooldown(sid, t0 + Duration::from_millis(1_600)));

        let tag = command_notification_tag(1, tab, pane, 9);
        st.track_sent_notification(tag.clone(), sid, tab, pane);
        assert_eq!(st.take_tags_for_tab(tab), vec![tag.clone()]);
        assert_eq!(st.take_tags_for_tab(tab), Vec::<String>::new());

        st.track_sent_notification(tag.clone(), sid, tab, pane);
        assert_eq!(st.take_tags_for_pane(pane), vec![tag.clone()]);

        st.track_sent_notification(tag.clone(), sid, tab, pane);
        assert_eq!(st.forget_session(sid), vec![tag]);
    }

    #[test]
    fn plugin_host_lifecycle_registers_hooks_commands_svg_and_translations() {
        let (domain, _ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);
        assert!(
            host.svg_assets()
                .iter()
                .any(|(path, bytes)| *path == ICON_BELL_ASSET_PATH && !bytes.is_empty())
        );

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_FINISHED));
        assert!(host.hook_mask().is_active(HookFlags::ON_BELL));
        assert!(host.commands().get(&CommandId::from(CMD_TOGGLE)).is_some());
        assert!(host.commands().get(&CommandId::from(CMD_TEST)).is_some());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_some()
        );
        assert_eq!(host.i18n().t("notifications.tab.title"), "Notifications");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("notifications.tab.title"), "系统通知");

        host.deactivate_plugin(&id).unwrap();
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
    }

    struct EmptyView;
    impl Render for EmptyView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn gpui_end_to_end_dispatch_and_auto_dismiss_system_notifications(cx: &mut TestAppContext) {
        register_test_translations();
        cx.update(|cx| {
            cx.set_app_identity("dev.pawsh.terminal", "Pawsh");
        });

        let (_domain, mut ui) = create_plugin();
        let win = cx.open_window(size(px(400.0), px(300.0)), |_, _| EmptyView);
        let tab_id = TabId::new();
        let pane_id = PaneId::new();
        let session_id = SessionId::new();
        let expected_tag = command_notification_tag(77, tab_id, pane_id, 12);

        win.update(cx, |_, window, cx| {
            let _ = ui.on_activate(None, Path::new("/tmp"), window, cx);
            let _ = ui.handle_event(
                &HostEvent::CommandFinished {
                    window_id: 77,
                    tab_id,
                    pane_id,
                    session_id,
                    block_id: 12,
                    command: "cargo build --release".to_string(),
                    exit_code: Some(0),
                    duration_ms: 8_500,
                    cwd: Some("E:/GitHub/Pawsh".to_string()),
                    session_title: "PowerShell".to_string(),
                    window_focused: false,
                    pane_focused: true,
                },
                window,
                cx,
            );
        })
        .unwrap();

        let shown = cx.shown_system_notifications();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].tag.as_ref(), expected_tag);
        assert!(shown[0].title.contains("8.5s"));
        assert!(shown[0].body.contains("cargo build --release"));

        // Focusing that tab automatically dismisses the delivered OS notification.
        win.update(cx, |_, window, cx| {
            let _ = ui.handle_event(&HostEvent::ActiveTabChanged(tab_id), window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            cx.dismissed_system_notifications(),
            vec![SharedString::from(expected_tag)]
        );
    }
}
