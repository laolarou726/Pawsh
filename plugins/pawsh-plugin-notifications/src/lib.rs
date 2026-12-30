//! Cross-platform native OS notifications, Silence/Activity Alerts, and keychain-backed
//! Remote Push Channels plugin (`pawsh.notifications`).
//!
//! ## Architecture
//! - **Native OS Notifications**: Uses GPUI 0.3's built-in `App::show_system_notification` /
//!   `App::dismiss_system_notification` (WinRT Toast / macOS UNUserNotificationCenter / Linux D-Bus).
//! - **Silence & Activity Alerts (`alerts.rs`)**:
//!   - Dynamic [`TerminalOutputObserver`] (`ObserverInterest::EMPTY` when zero watches armed,
//!     `ObserverInterest::RAW_OUTPUT` only while watching) keeping `pawsh-term` at zero overhead
//!     when idle.
//!   - Zero-idle-wakeup silence monitor task parked on [`tokio::sync::Notify`] whenever no
//!     session has an unfired silence watch armed.
//!   - Tab pill badges, status bar indicator, and transient in-app toast banners obeying
//!     `DensityMetrics`, `ui_rem`, 4 High-Contrast themes, and clean hot-disable.
//! - **Remote Push Channels (`push.rs`, `credentials.rs`)**:
//!   - Async pure-Rust (`reqwest` + `rustls` + `ring`, 10s timeout, `Policy::none()`, 16 KiB
//!     bounded response reads, per-channel rate limiting) delivery for **ntfy**, **Generic Webhook**,
//!     **Slack**, and **Telegram**.
//!   - ALL credentials stored EXCLUSIVELY in the OS keychain (`Zeroizing<String>`); EVERY message
//!     scrubbed through P1.5 `pawsh_core::redaction::SecretRedactor` before hitting the wire.

pub mod alerts;
pub mod credentials;
pub mod i18n;
pub mod push;
pub mod runtime;
pub mod state;

mod chrome;
mod push_settings;
mod settings_tab;
mod ui_plugin;

#[cfg(test)]
mod tests;

pub use alerts::{
    ACTIVITY_COOLDOWN_PRESETS_SECS, ActiveAlertToast, ActiveSessionWatchStatus, AlertKind,
    AlertSessionMeta, AlertToastTone, AlertTracker, AlertsConfig, DEFAULT_ACTIVITY_COOLDOWN_SECS,
    DEFAULT_SILENCE_THRESHOLD_SECS, FiredAlert, IN_APP_TOAST_TTL_MS, MAX_ACTIVITY_COOLDOWN_SECS,
    MAX_SILENCE_THRESHOLD_SECS, MIN_ACTIVITY_COOLDOWN_SECS, MIN_SILENCE_THRESHOLD_SECS,
    OutputObservationOutcome, SILENCE_THRESHOLD_PRESETS_SECS, SilenceMonitorDirective,
    SilenceWatchEntry, TabAlertIndicator, activity_notification_tag, silence_notification_tag,
};
pub use credentials::{
    NotificationsCredentialVault, PushCredentialPresence, PushSecretSlot, push_credential_key,
};
pub use push::{
    DEFAULT_NTFY_SERVER_URL, DEFAULT_TELEGRAM_API_BASE, MAX_PUSH_RESPONSE_BYTES,
    MAX_PUSHES_PER_MINUTE, NtfyChannelConfig, NtfyPriority, PUSH_HTTP_TIMEOUT, PUSH_MIN_INTERVAL,
    PushChannelKind, PushDeliveryReceipt, PushDispatcher, PushError, PushEventKind, PushMessage,
    PushRateLimiter, PushRoutingConfig, RedactedPushMessage, RemotePushConfig, SlackChannelConfig,
    TelegramChannelConfig, WebhookChannelConfig, build_slack_payload, scrub_error_text,
    validate_base_http_url, validate_http_url,
};
pub use runtime::{NotificationTriggerRouter, NotificationsRuntime};
pub use state::{
    ActiveNotificationEntry, BELL_COOLDOWN, CRITICAL_OSC_COOLDOWN_FLOOR_MS, ChannelDeliveryStatus,
    CommandFinishedInput, DEFAULT_IGNORED_COMMANDS, DEFAULT_OSC_COOLDOWN_MS, DURATION_PRESETS_SECS,
    HistoryRecordInput, MAX_COMMAND_PREVIEW_CHARS, MAX_HISTORY_ENTRIES, MAX_OSC_BODY_CHARS,
    MAX_OSC_COOLDOWN_MS, MAX_OSC_PER_MINUTE, MAX_OSC_TITLE_CHARS, NotificationHistoryEntry,
    NotificationHistoryKind, NotificationInputField, NotificationPayload, NotificationsConfig,
    NotificationsMessage, NotificationsState, NotifyFocusScope, NotifyStatusFilter,
    OSC_COOLDOWN_PRESETS_MS, PushFeedbackBanner, SessionBinding, TEST_NOTIFICATION_TAG,
    TerminalNotificationInput, TriggerMatchDispatch, bell_notification_tag,
    build_test_notification, command_notification_tag, default_ignored_commands, evaluate_bell,
    evaluate_command_finished, evaluate_terminal_notification, extract_command_program,
    format_exit_code, format_ignored_commands_csv, is_command_ignored, normalize_program_name,
    parse_ignored_commands_csv, sanitize_command_preview, sanitize_notification_text,
    terminal_notification_tag, urgency_from_index, urgency_index, urgency_rank,
};
pub use ui_plugin::NotificationsUiPlugin;

use pawsh_core::PluginId;
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActions,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, TerminalOutputObserver,
    TerminalOutputObserverRegistry, WorkspaceHub,
};
use pawsh_ui::{IconName, UiPlugin};
use push_settings::NotificationFormInputs;
use runtime::NotificationsOutputObserver;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.notifications";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
pub const TAB_NOTIFICATIONS: &str = "notifications";
pub const CMD_TOGGLE: &str = "notifications.toggle";
pub const CMD_TEST: &str = "notifications.test";
pub const CMD_OPEN_SETTINGS: &str = "notifications.open_settings";
pub const CMD_TOGGLE_SILENCE: &str = "notifications.toggle_silence";
pub const CMD_TOGGLE_ACTIVITY: &str = "notifications.toggle_activity";
pub const ICON_BELL_ASSET_PATH: &str = "icons/pawsh-notifications-bell.svg";

const ICON_BELL_SVG: &[u8] = IconName::Bell.svg_bytes();

pub(crate) const CAPABILITIES: PluginCapabilities = PluginCapabilities::SESSION_HOOKS
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::PANE_OVERLAY_UI)
    .union(PluginCapabilities::NETWORK_IO)
    .union(PluginCapabilities::SERVICES);

pub(crate) const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_COMMAND_FINISHED
    .union(HookFlags::ON_TERMINAL_NOTIFICATION)
    .union(HookFlags::ON_BELL)
    .union(HookFlags::ON_SESSION_OPENED)
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED)
    .union(HookFlags::ON_TAB_LIFECYCLE)
    .union(HookFlags::ON_OUTPUT_BURST)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.notifications` sharing synchronized configuration, alerts, and remote push runtime.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    create_plugin_with_vault(NotificationsCredentialVault::system())
}

/// Constructs concrete paired `(NotificationsPlugin, NotificationsUiPlugin)` instances with an
/// injected [`NotificationsCredentialVault`] (useful for headless GPUI & keychain tests).
pub fn create_plugin_pair_with_vault(
    vault: NotificationsCredentialVault,
) -> (NotificationsPlugin, NotificationsUiPlugin) {
    let runtime = Arc::new(NotificationsRuntime::new(vault));
    let initial_cfg = NotificationsConfig::default();
    (
        NotificationsPlugin {
            runtime: Arc::clone(&runtime),
        },
        NotificationsUiPlugin {
            runtime,
            inputs: NotificationFormInputs::from_config(&initial_cfg),
            silence_task: None,
            ui_wakeup_task: None,
        },
    )
}

/// Constructs boxed paired instances with an explicit [`NotificationsCredentialVault`].
pub fn create_plugin_with_vault(
    vault: NotificationsCredentialVault,
) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair_with_vault(vault);
    (Box::new(domain), Box::new(ui))
}

/// Zero-UI lifecycle plugin registering translations, SVG icon, commands, hooks, dynamic
/// terminal output observer, and decoupled trigger-match router service.
pub struct NotificationsPlugin {
    runtime: Arc<NotificationsRuntime>,
}

impl PawshPlugin for NotificationsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Notifications",
            version: env!("CARGO_PKG_VERSION"),
            description: "Show native OS notifications, silence/activity alerts, and keychain-backed remote push channels (ntfy, Webhook, Slack, Telegram).",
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
        self.runtime.state.write().activate_with(ctx.raw_config());
        *self.runtime.hub.write() = ctx
            .services()
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|boxed| Arc::clone(&*boxed));
        *self.runtime.observers.write() = ctx.services().get::<TerminalOutputObserverRegistry>();
        *self.runtime.async_rt.write() = ctx
            .services()
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());

        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;
        let observer: Arc<dyn TerminalOutputObserver> = Arc::new(NotificationsOutputObserver {
            runtime: Arc::clone(&self.runtime),
        });
        ctx.register_output_observer(observer)?;
        ctx.register_service(Arc::new(NotificationTriggerRouter {
            runtime: Arc::clone(&self.runtime),
        }))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE, PLUGIN_ID, "Toggle Command Notifications")
                .with_description(
                    "Enable or disable native OS notifications when terminal commands finish",
                )
                .with_category("Terminal")
                .with_icon(IconName::Bell.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TEST, PLUGIN_ID, "Send Test System Notification")
                .with_description(
                    "Dispatch a test OS notification to verify notification center delivery",
                )
                .with_category("Terminal")
                .with_icon(IconName::Bell.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Notification Settings")
                .with_description(
                    "Configure notifications, silence/activity alerts, remote push channels, and history",
                )
                .with_category("Preferences")
                .with_icon(IconName::Bell.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_SILENCE,
                PLUGIN_ID,
                "Toggle Silence Alert for Current Tab",
            )
            .with_description(
                "Alert once when the active tab emits zero output for the configured duration",
            )
            .with_category("Terminal")
            .with_icon(IconName::Pause.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_ACTIVITY,
                PLUGIN_ID,
                "Toggle Activity Alert for Current Tab",
            )
            .with_description("Alert when new output appears while this tab is in the background")
            .with_category("Terminal")
            .with_icon(IconName::Activity.asset_path()),
        )?;

        self.runtime.refresh_observer_interest();
        self.runtime.spawn_probe_keychain_presence();
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let _ = self.runtime.state.write().deactivate();
        self.runtime.dispatcher.reset_rate_limits();
        self.runtime.silence_notify.notify_waiters();
        self.runtime.ui_notify.notify_waiters();
        self.runtime.refresh_observer_interest();
        *self.runtime.hub.write() = None;
        *self.runtime.observers.write() = None;
        *self.runtime.async_rt.write() = None;
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = NotificationsConfig::from_toml(Some(config));
        {
            let mut guard = self.runtime.state.write();
            guard
                .alerts
                .update_silence_thresholds(parsed.alerts.silence_threshold_secs);
            guard.config = parsed;
        }
        self.runtime.refresh_observer_interest();
        self.runtime.signal_silence_monitor();
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod sub_menu_tests {
    use super::*;
    use crate::state::NotificationInputField;
    use gpui_kit::{px, size};
    use pawsh_core::{I18nRegistry, TabId, ThemeTone, WindowId};
    use pawsh_plugin_api::{ActiveSessionsDisplay, CommandRegistry, ServiceRegistry};
    use pawsh_ssh::credentials::InMemoryCredentialStore;
    use pawsh_ui::{
        ChromeLayoutState, MotionPolicy, ResolvedTheme, TerminalSettings, WorkspaceRenderView,
        host_action_sink,
    };

    #[test]
    fn notifications_sub_menus_overview_search_anchors_and_focus_gating() {
        let vault =
            NotificationsCredentialVault::with_store(Arc::new(InMemoryCredentialStore::new()));
        let (_, mut ui) = create_plugin_pair_with_vault(vault);
        ui.runtime().state.write().activate_with(None);

        let theme = Arc::new(ResolvedTheme::core_default());
        let motion = MotionPolicy::instant();
        let i18n = I18nRegistry::new().snapshot();
        let term_cfg = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});

        let mut view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_NOTIFICATIONS),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(
            ui.settings_tab_description(TAB_NOTIFICATIONS, &view)
                .is_some()
        );
        let subs = ui.settings_sub_sections(TAB_NOTIFICATIONS, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["triggers", "monitoring", "push", "history"]);

        assert!(
            ui.render_settings_overview_header(TAB_NOTIFICATIONS, &view, &sink)
                .is_some()
        );
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_NOTIFICATIONS, id, &view, &sink)
                    .is_some()
            );
        }
        assert!(
            ui.render_settings_sub_section(TAB_NOTIFICATIONS, "unknown", &view, &sink)
                .is_none()
        );
        assert!(
            ui.render_settings_tab(TAB_NOTIFICATIONS, &view, &sink)
                .is_some()
        );

        for item in ui.settings_search_items(&view) {
            let anchor = item
                .anchor_id
                .as_deref()
                .expect("notifications search item must specify anchor");
            assert!(ids.contains(&anchor), "unknown anchor `{anchor}`");
        }

        ui.inputs.focused = Some(NotificationInputField::NtfyTopic);
        view.active_settings_sub_section = Some("push");
        assert!(ui.wants_input(&view));
        view.active_settings_sub_section = Some("triggers");
        assert!(!ui.wants_input(&view));

        ui.clear_settings_input_focus();
        assert_eq!(ui.inputs.focused, None);
        view.active_settings_sub_section = None;
        assert!(!ui.wants_input(&view));
    }
}
