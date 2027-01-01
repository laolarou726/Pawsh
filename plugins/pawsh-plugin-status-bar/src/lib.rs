//! Toggleable compact 26px bottom workspace status bar, OSC 9;4 progress indicator,
//! and plugin status-segment host for Pawsh.
//!
//! Persists visibility under `[plugins.settings."pawsh.status_bar"]` (`visible = true|false`),
//! tracks per-session `OSC 9;4` progress updates via [`HookFlags::ON_TERMINAL_PROGRESS`],
//! and exposes the `status_bar.toggle` command for hiding/showing the bar without disabling
//! the plugin itself.

pub mod bar;
pub mod connection_info;
pub mod i18n;
pub mod settings_tab;

pub use bar::{ProgressDisplaySpec, build_progress_display, render_progress_pill};
pub use connection_info::{
    ConnectionInfoSettings, ConnectionInfoStore, build_status_bar_label, build_status_bar_tooltip,
    render_connection_info_pill, render_connection_info_popover, security_level_icon,
    security_level_label, security_level_short_label, security_level_tone,
};

use gpui_kit::{AnyElement, App, Window};
use pawsh_core::{ConnectionState, PluginId, SessionConnectionInfo, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, OverlayId, PawshPlugin,
    PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, TerminalProgressState, TerminalProgressUpdate,
};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

pub const PLUGIN_ID: &str = "pawsh.status_bar";
const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
pub const CMD_TOGGLE_STATUS_BAR: &str = "status_bar.toggle";
pub const CMD_TOGGLE_CONNECTION_INFO: &str = "status_bar.toggle_connection_info";
pub const TAB_STATUS_BAR: &str = "status_bar";
pub const OVERLAY_CONNECTION_INFO: &str = "pawsh.status_bar.connection_info";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SESSION_HOOKS);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_TERMINAL_PROGRESS
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TRANSPORT_INTERACTION)
    .union(HookFlags::ON_STATE_CHANGED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED);

const fn default_visible() -> bool {
    true
}

/// Persisted configuration schema stored under `[plugins.settings."pawsh.status_bar"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusBarConfig {
    #[serde(default = "default_visible")]
    pub visible: bool,
    #[serde(default)]
    pub connection_info: ConnectionInfoSettings,
}

impl Default for StatusBarConfig {
    fn default() -> Self {
        Self {
            visible: true,
            connection_info: ConnectionInfoSettings::default(),
        }
    }
}

impl StatusBarConfig {
    /// Parses a plugin-scoped TOML table into [`StatusBarConfig`], defaulting missing fields.
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
    }

    /// Serializes this configuration into a [`toml::Value`] suitable for [`HostAction::SavePluginConfig`].
    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// UI messages handled by [`StatusBarUiPlugin`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusBarUiMessage {
    ToggleConnectionInfoPopover,
    CopyConnectionInfo(String),
    OpenConnectionInfoSettings,
    SetVisible(bool),
    SetConnectionInfoEnabled(bool),
    SetConnectionInfoShowKex(bool),
    SetConnectionInfoShowCipher(bool),
    SetConnectionInfoShowMac(bool),
    SetConnectionInfoShowHostKey(bool),
    SetConnectionInfoCompactNames(bool),
    SetConnectionInfoShowForLocal(bool),
}

/// Thread-safe per-session OSC 9;4 progress store shared between [`StatusBarPlugin`] and
/// [`StatusBarUiPlugin`].
#[derive(Debug, Default)]
pub struct ProgressStore {
    by_session: RwLock<HashMap<SessionId, TerminalProgressUpdate>>,
}

impl ProgressStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies an OSC 9;4 update for `session_id`, removing the entry when `Hidden`.
    /// Returns `true` if stored state changed.
    pub fn update(&self, session_id: SessionId, update: TerminalProgressUpdate) -> bool {
        let clamped = update.clamped();
        let Ok(mut guard) = self.by_session.write() else {
            return false;
        };
        if clamped.state == TerminalProgressState::Hidden {
            guard.remove(&session_id).is_some()
        } else {
            let prev = guard.insert(session_id, clamped);
            prev != Some(clamped)
        }
    }

    /// Removes any tracked progress entry when a session closes. Returns `true` if present.
    pub fn remove_session(&self, session_id: SessionId) -> bool {
        self.by_session
            .write()
            .is_ok_and(|mut guard| guard.remove(&session_id).is_some())
    }

    /// Clears all tracked per-session progress entries (e.g. on plugin deactivation).
    pub fn clear(&self) {
        if let Ok(mut guard) = self.by_session.write() {
            guard.clear();
        }
    }

    /// Returns the active progress state for `session_id`, if any (never returns `Hidden`).
    pub fn get(&self, session_id: SessionId) -> Option<TerminalProgressUpdate> {
        self.by_session
            .read()
            .ok()
            .and_then(|guard| guard.get(&session_id).copied())
    }

    /// Number of sessions currently reporting non-hidden progress.
    pub fn len(&self) -> usize {
        self.by_session.read().map_or(0, |guard| guard.len())
    }

    /// Returns `true` when no session is reporting progress.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.status_bar` sharing visibility, OSC 9;4 progress, and connection technical info state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let visible = Arc::new(AtomicBool::new(true));
    let progress = Arc::new(ProgressStore::new());
    let conn_info = Arc::new(ConnectionInfoStore::new());
    let conn_settings = Arc::new(RwLock::new(ConnectionInfoSettings::default()));
    (
        Box::new(StatusBarPlugin::with_shared_all(
            Arc::clone(&visible),
            Arc::clone(&progress),
            Arc::clone(&conn_info),
            Arc::clone(&conn_settings),
        )),
        Box::new(StatusBarUiPlugin::with_shared_all(
            visible,
            progress,
            conn_info,
            conn_settings,
        )),
    )
}

/// Zero-UI lifecycle plugin managing `status_bar.toggle`, `status_bar.toggle_connection_info`,
/// TOML persistence, OSC 9;4 progress, and unified connection technical info hook subscriptions.
#[derive(Debug)]
pub struct StatusBarPlugin {
    visible: Arc<AtomicBool>,
    progress: Arc<ProgressStore>,
    conn_info: Arc<ConnectionInfoStore>,
    conn_settings: Arc<RwLock<ConnectionInfoSettings>>,
}

impl Default for StatusBarPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusBarPlugin {
    pub fn new() -> Self {
        Self {
            visible: Arc::new(AtomicBool::new(true)),
            progress: Arc::new(ProgressStore::new()),
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
        }
    }

    pub fn with_shared_visibility(visible: Arc<AtomicBool>) -> Self {
        Self {
            visible,
            progress: Arc::new(ProgressStore::new()),
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
        }
    }

    pub fn with_shared_state(visible: Arc<AtomicBool>, progress: Arc<ProgressStore>) -> Self {
        Self {
            visible,
            progress,
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
        }
    }

    pub fn with_shared_all(
        visible: Arc<AtomicBool>,
        progress: Arc<ProgressStore>,
        conn_info: Arc<ConnectionInfoStore>,
        conn_settings: Arc<RwLock<ConnectionInfoSettings>>,
    ) -> Self {
        Self {
            visible,
            progress,
            conn_info,
            conn_settings,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    pub fn progress_for_session(&self, session_id: SessionId) -> Option<TerminalProgressUpdate> {
        self.progress.get(session_id)
    }

    pub fn connection_info_for_session(
        &self,
        session_id: SessionId,
    ) -> Option<SessionConnectionInfo> {
        self.conn_info.get(session_id)
    }
}

impl PawshPlugin for StatusBarPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Status Bar",
            version: env!("CARGO_PKG_VERSION"),
            description: "Compact 26px bottom workspace status bar, OSC 9;4 progress indicator, connection technical info, and plugin segment host",
            author: "Pawsh",
            category: PluginCategory::Chrome,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = StatusBarConfig::from_toml(ctx.raw_config());
        self.visible.store(cfg.visible, Ordering::Relaxed);
        if let Ok(mut guard) = self.conn_settings.write() {
            *guard = cfg.connection_info;
        }
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_STATUS_BAR, PLUGIN_ID, "Toggle Status Bar")
                .with_description("Show or hide the bottom workspace status bar")
                .with_category("View")
                .with_icon(IconName::PanelBottom.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_CONNECTION_INFO,
                PLUGIN_ID,
                "Toggle Connection Technical Info",
            )
            .with_description(
                "Show or hide negotiated security and encryption details in the status bar",
            )
            .with_category("View")
            .with_icon(IconName::ShieldCheck.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.progress.clear();
        self.conn_info.clear();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let cfg = StatusBarConfig::from_toml(Some(config));
        self.visible.store(cfg.visible, Ordering::Relaxed);
        if let Ok(mut guard) = self.conn_settings.write() {
            *guard = cfg.connection_info;
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        apply_shared_host_event(event, &self.progress, &self.conn_info)
    }
}

fn apply_shared_host_event(
    event: &HostEvent,
    progress_store: &ProgressStore,
    conn_info_store: &ConnectionInfoStore,
) -> Vec<HostAction> {
    match event {
        HostEvent::TerminalProgressChanged {
            session_id,
            progress,
            ..
        } => {
            if progress_store.update(*session_id, *progress) {
                vec![HostAction::NotifyPluginUi]
            } else {
                Vec::new()
            }
        }
        HostEvent::SessionTransportEvent(transport_event) => {
            if let Some(info) = SessionConnectionInfo::from_plugin_event(transport_event)
                && conn_info_store.update(transport_event.session_id, info)
            {
                return vec![HostAction::NotifyPluginUi];
            }
            Vec::new()
        }
        HostEvent::SessionStateChanged { session_id, state } => match state {
            ConnectionState::Disconnected { .. }
            | ConnectionState::Failed { .. }
            | ConnectionState::Reconnecting { .. }
            | ConnectionState::Connecting => {
                // Intentionally keep info on `Authenticating` because SSH KEX finishes before auth.
                if conn_info_store.remove_session(*session_id) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            ConnectionState::Authenticating | ConnectionState::Connected => Vec::new(),
        },
        HostEvent::SessionClosed { session_id } => {
            let p_changed = progress_store.remove_session(*session_id);
            let c_changed = conn_info_store.remove_session(*session_id);
            if p_changed || c_changed {
                vec![HostAction::NotifyPluginUi]
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// GPUI 0.3 UI plugin providing the bottom workspace status bar shell, OSC 9;4 progress indicator,
/// unified connection technical info pill/popover, Preferences tab, and segment host.
#[derive(Debug)]
pub struct StatusBarUiPlugin {
    visible: Arc<AtomicBool>,
    progress: Arc<ProgressStore>,
    conn_info: Arc<ConnectionInfoStore>,
    conn_settings: Arc<RwLock<ConnectionInfoSettings>>,
    conn_info_copied: AtomicBool,
}

impl Default for StatusBarUiPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusBarUiPlugin {
    pub fn new() -> Self {
        Self {
            visible: Arc::new(AtomicBool::new(true)),
            progress: Arc::new(ProgressStore::new()),
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
            conn_info_copied: AtomicBool::new(false),
        }
    }

    pub fn with_shared_visibility(visible: Arc<AtomicBool>) -> Self {
        Self {
            visible,
            progress: Arc::new(ProgressStore::new()),
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
            conn_info_copied: AtomicBool::new(false),
        }
    }

    pub fn with_shared_state(visible: Arc<AtomicBool>, progress: Arc<ProgressStore>) -> Self {
        Self {
            visible,
            progress,
            conn_info: Arc::new(ConnectionInfoStore::new()),
            conn_settings: Arc::new(RwLock::new(ConnectionInfoSettings::default())),
            conn_info_copied: AtomicBool::new(false),
        }
    }

    pub fn with_shared_all(
        visible: Arc<AtomicBool>,
        progress: Arc<ProgressStore>,
        conn_info: Arc<ConnectionInfoStore>,
        conn_settings: Arc<RwLock<ConnectionInfoSettings>>,
    ) -> Self {
        Self {
            visible,
            progress,
            conn_info,
            conn_settings,
            conn_info_copied: AtomicBool::new(false),
        }
    }

    #[inline]
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    /// Returns the current [`ConnectionInfoSettings`].
    pub fn connection_info_settings(&self) -> ConnectionInfoSettings {
        self.conn_settings.read().map_or_default(|g| *g)
    }

    /// Returns a snapshot of the full persisted [`StatusBarConfig`].
    pub fn config(&self) -> StatusBarConfig {
        StatusBarConfig {
            visible: self.is_visible(),
            connection_info: self.connection_info_settings(),
        }
    }

    /// Returns the tracked OSC 9;4 progress state for `session_id`, if active.
    pub fn progress_for_session(&self, session_id: SessionId) -> Option<TerminalProgressUpdate> {
        self.progress.get(session_id)
    }

    /// Returns the latest [`SessionConnectionInfo`] for `session_id`, if available.
    pub fn connection_info_for_session(
        &self,
        session_id: SessionId,
    ) -> Option<SessionConnectionInfo> {
        self.conn_info.get(session_id)
    }

    /// Applies a [`HostEvent`] headlessly (shared by GPUI `handle_event` and unit tests).
    pub fn apply_host_event(&self, event: &HostEvent) -> Vec<HostAction> {
        if matches!(
            event,
            HostEvent::ActiveTabChanged(_) | HostEvent::ActivePaneChanged(_)
        ) {
            self.conn_info_copied.store(false, Ordering::Relaxed);
            return Vec::new();
        }
        apply_shared_host_event(event, &self.progress, &self.conn_info)
    }

    /// Applies an optional plugin config value (used on activation and in unit tests).
    pub fn apply_config(&self, config: Option<&toml::Value>) {
        let cfg = StatusBarConfig::from_toml(config);
        self.visible.store(cfg.visible, Ordering::Relaxed);
        if let Ok(mut guard) = self.conn_settings.write() {
            *guard = cfg.connection_info;
        }
    }

    /// Toggles visibility and returns the persistence + UI refresh actions.
    pub fn toggle_visibility(&self) -> Vec<HostAction> {
        let next = !self.visible.load(Ordering::Relaxed);
        self.visible.store(next, Ordering::Relaxed);
        ACTIONS.save_config_and_notify(self.config().to_toml_value())
    }

    /// Toggles connection technical info visibility and returns persistence + UI refresh actions.
    pub fn toggle_connection_info(&self) -> Vec<HostAction> {
        if let Ok(mut guard) = self.conn_settings.write() {
            guard.enabled = !guard.enabled;
        }
        ACTIONS.save_config_and_notify(self.config().to_toml_value())
    }

    /// Applies a [`StatusBarUiMessage`] headlessly (shared by `handle_message` and unit tests).
    pub fn dispatch_message(&self, msg: StatusBarUiMessage) -> Vec<HostAction> {
        match msg {
            StatusBarUiMessage::ToggleConnectionInfoPopover => {
                self.conn_info_copied.store(false, Ordering::Relaxed);
                vec![HostAction::TogglePopover(OverlayId::new(
                    OVERLAY_CONNECTION_INFO,
                ))]
            }
            StatusBarUiMessage::CopyConnectionInfo(text) => {
                self.conn_info_copied.store(true, Ordering::Relaxed);
                vec![HostAction::WriteClipboard(text), HostAction::NotifyPluginUi]
            }
            StatusBarUiMessage::OpenConnectionInfoSettings => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_STATUS_BAR.to_string()),
                ]
            }
            StatusBarUiMessage::SetVisible(v) => {
                self.visible.store(v, Ordering::Relaxed);
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoEnabled(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.enabled = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoShowKex(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.show_kex = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoShowCipher(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.show_cipher = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoShowMac(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.show_mac = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoShowHostKey(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.show_host_key = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoCompactNames(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.compact_names = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
            StatusBarUiMessage::SetConnectionInfoShowForLocal(v) => {
                if let Ok(mut guard) = self.conn_settings.write() {
                    guard.show_for_local = v;
                }
                ACTIONS.save_config_and_notify(self.config().to_toml_value())
            }
        }
    }

    /// Pure command handler callable without a live GPUI window.
    pub fn dispatch_command(&self, command_id: &CommandId) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_STATUS_BAR => self.toggle_visibility(),
            CMD_TOGGLE_CONNECTION_INFO => self.toggle_connection_info(),
            _ => Vec::new(),
        }
    }
}

impl UiPlugin for StatusBarUiPlugin {
    fn id(&self) -> PluginId {
        ACTIONS.id()
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        10
    }

    fn subscribed_events(&self) -> HookFlags {
        SUBSCRIBED_HOOKS
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.apply_config(config);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.progress.clear();
        self.conn_info.clear();
        self.conn_info_copied.store(false, Ordering::Relaxed);
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(ui_msg) = msg.downcast::<StatusBarUiMessage>() else {
            return Vec::new();
        };
        self.dispatch_message(*ui_msg)
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.apply_host_event(event)
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.dispatch_command(command_id)
    }

    fn provides_bottom_bar_shell(&self) -> bool {
        true
    }

    fn render_bottom_bar(
        &self,
        view: &WorkspaceRenderView<'_>,
        left_segments: Vec<AnyElement>,
        right_segments: Vec<AnyElement>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if !self.is_visible() {
            return None;
        }
        let active_progress = view
            .active_session
            .and_then(|session| self.progress.get(session.id));
        let active_conn_info = view
            .active_session
            .and_then(|session| self.conn_info.get(session.id));
        let conn_settings = self.connection_info_settings();
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_CONNECTION_INFO);
        Some(bar::render_status_bar_full(
            view,
            active_progress,
            active_conn_info.as_ref(),
            conn_settings,
            popover_open,
            left_segments,
            right_segments,
            sink,
        ))
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_CONNECTION_INFO {
            return None;
        }
        let session = view.active_session?;
        if !matches!(session.connection_state, ConnectionState::Connected) {
            return None;
        }
        let info = self.conn_info.get(session.id)?;
        let copied = self.conn_info_copied.load(Ordering::Relaxed);
        Some(render_connection_info_popover(&info, copied, view, sink))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_STATUS_BAR.to_string(),
            owner: ACTIONS.id(),
            label: i18n::StatusBarKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::PanelBottom.asset_path().to_string()),
            priority: 36,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_STATUS_BAR).then(|| i18n::StatusBarKey::SettingsTabDesc.key().to_string())
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        settings_tab::build_settings_search_items()
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_STATUS_BAR {
            return None;
        }
        Some(settings_tab::render_status_bar_settings_tab(
            &self.config(),
            view,
            sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{Locale, TerminalSize};
    use pawsh_plugin_api::PluginHost;
    use pawsh_ui::components::Tone;
    use std::path::PathBuf;

    #[test]
    fn config_roundtrips_and_defaults_to_visible() {
        assert_eq!(
            StatusBarConfig::from_toml(None),
            StatusBarConfig {
                visible: true,
                connection_info: ConnectionInfoSettings::default(),
            }
        );

        let hidden = StatusBarConfig {
            visible: false,
            connection_info: ConnectionInfoSettings {
                enabled: false,
                show_mac: true,
                show_for_local: true,
                ..ConnectionInfoSettings::default()
            },
        };
        let val = hidden.to_toml_value();
        assert_eq!(StatusBarConfig::from_toml(Some(&val)), hidden);

        // Backward compatible: legacy table with only `visible = false` keeps default connection_info
        let mut legacy_tbl = toml::map::Map::new();
        legacy_tbl.insert("visible".to_string(), toml::Value::Boolean(false));
        let legacy_val = toml::Value::Table(legacy_tbl);
        assert_eq!(
            StatusBarConfig::from_toml(Some(&legacy_val)),
            StatusBarConfig {
                visible: false,
                connection_info: ConnectionInfoSettings::default(),
            }
        );

        // Malformed value gracefully falls back to default
        let bad = toml::Value::String("not-a-table".to_string());
        assert_eq!(
            StatusBarConfig::from_toml(Some(&bad)),
            StatusBarConfig::default()
        );
    }

    #[test]
    fn toggle_command_flips_visibility_and_emits_config_persistence() {
        let shared = Arc::new(AtomicBool::new(true));
        let domain = StatusBarPlugin::with_shared_visibility(Arc::clone(&shared));
        let ui = StatusBarUiPlugin::with_shared_visibility(shared);

        assert!(ui.provides_bottom_bar_shell());
        assert!(domain.is_visible());
        assert!(ui.is_visible());

        let actions = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_STATUS_BAR));
        assert!(!ui.is_visible());
        assert!(!domain.is_visible());
        assert_eq!(actions.len(), 2);
        match &actions[0] {
            HostAction::SavePluginConfig { plugin_id, config } => {
                assert_eq!(plugin_id.as_str(), PLUGIN_ID);
                assert!(!StatusBarConfig::from_toml(Some(config)).visible);
            }
            other => panic!("expected SavePluginConfig, got {other:?}"),
        }
        assert!(matches!(actions[1], HostAction::NotifyPluginUi));

        // Toggling a second time restores visible = true
        let actions2 = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_STATUS_BAR));
        assert!(ui.is_visible());
        assert!(domain.is_visible());
        match &actions2[0] {
            HostAction::SavePluginConfig { config, .. } => {
                assert!(StatusBarConfig::from_toml(Some(config)).visible);
            }
            other => panic!("expected SavePluginConfig, got {other:?}"),
        }
    }

    #[test]
    fn plugin_host_lifecycle_subscribes_progress_hook_and_purges_on_deactivate() {
        let (domain, ui) = create_plugin();
        assert_eq!(ui.id(), PluginId::from(PLUGIN_ID));
        assert!(ui.provides_bottom_bar_shell());

        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register status bar");

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(host.hook_mask().is_active(HookFlags::ON_TERMINAL_PROGRESS));
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_STATUS_BAR))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_CONNECTION_INFO))
                .is_some()
        );

        // External config update propagates cleanly
        host.notify_config_changed(
            &id,
            &StatusBarConfig {
                visible: false,
                ..StatusBarConfig::default()
            }
            .to_toml_value(),
        );

        host.deactivate_plugin(&id).expect("deactivate status bar");
        assert!(!host.is_active(&id));
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
    }

    #[test]
    fn osc_9_4_progress_tracks_per_session_clamps_clears_and_styles_all_states() {
        let visible = Arc::new(AtomicBool::new(true));
        let progress = Arc::new(ProgressStore::new());
        let domain =
            StatusBarPlugin::with_shared_state(Arc::clone(&visible), Arc::clone(&progress));
        let ui = StatusBarUiPlugin::with_shared_state(visible, progress);

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).expect("register");
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );

        let s1 = SessionId::new();
        let s2 = SessionId::new();

        // Dispatch Normal 150% -> clamped to 100%
        let actions = host.dispatch_host_event(&HostEvent::TerminalProgressChanged {
            session_id: s1,
            pane_id: None,
            tab_id: None,
            progress: TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(150),
            },
        });
        assert!(matches!(actions[..], [HostAction::NotifyPluginUi]));
        assert_eq!(
            ui.progress_for_session(s1),
            Some(TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(100),
            })
        );

        // Second session tracks independently
        let actions2 = ui.apply_host_event(&HostEvent::TerminalProgressChanged {
            session_id: s2,
            pane_id: None,
            tab_id: None,
            progress: TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(42),
            },
        });
        assert!(matches!(actions2[..], [HostAction::NotifyPluginUi]));
        assert_eq!(
            ui.progress_for_session(s2),
            Some(TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(42),
            })
        );

        // Duplicate identical update does not spam UI refresh
        assert!(
            ui.apply_host_event(&HostEvent::TerminalProgressChanged {
                session_id: s2,
                pane_id: None,
                tab_id: None,
                progress: TerminalProgressUpdate {
                    state: TerminalProgressState::Paused,
                    progress: Some(42),
                },
            })
            .is_empty()
        );

        // Hidden removes the session entry cleanly
        let hide_actions = host.dispatch_host_event(&HostEvent::TerminalProgressChanged {
            session_id: s1,
            pane_id: None,
            tab_id: None,
            progress: TerminalProgressUpdate::hidden(),
        });
        assert!(matches!(hide_actions[..], [HostAction::NotifyPluginUi]));
        assert_eq!(ui.progress_for_session(s1), None);
        assert!(ui.progress_for_session(s2).is_some());

        // Closing s2 cleans up its progress entry
        let close_actions = host.dispatch_host_event(&HostEvent::SessionClosed { session_id: s2 });
        assert!(matches!(close_actions[..], [HostAction::NotifyPluginUi]));
        assert_eq!(ui.progress_for_session(s2), None);

        // Verify distinct visual specs and bilingual tooltips for all 5 states
        let en = host.i18n().snapshot();
        assert!(build_progress_display(TerminalProgressUpdate::hidden(), &en).is_none());

        let normal = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(64),
            },
            &en,
        )
        .unwrap();
        assert_eq!(normal.tone, Tone::Accent);
        assert!(!normal.is_indeterminate);
        assert_eq!(normal.label, "64%");
        assert_eq!(normal.tooltip, "Task progress: 64%");

        let err = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Error,
                progress: Some(80),
            },
            &en,
        )
        .unwrap();
        assert_eq!(err.tone, Tone::Danger);
        assert_eq!(err.label, "80%");
        assert!(err.tooltip.contains("80%"));

        let indet = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Indeterminate,
                progress: Some(50),
            },
            &en,
        )
        .unwrap();
        assert_eq!(indet.tone, Tone::Accent);
        assert!(indet.is_indeterminate);
        assert_eq!(indet.percent, None);
        assert_eq!(indet.label, "Busy");

        let paused = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Paused,
                progress: Some(30),
            },
            &en,
        )
        .unwrap();
        assert_eq!(paused.tone, Tone::Warning);
        assert_eq!(paused.label, "‖ 30%");
        assert!(paused.tooltip.contains("30%"));

        host.i18n().set_locale(Locale::ZhCn);
        let zh = host.i18n().snapshot();
        let zh_normal = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(64),
            },
            &zh,
        )
        .unwrap();
        assert_eq!(zh_normal.tooltip, "任务进度：64%");
        let zh_indet = build_progress_display(
            TerminalProgressUpdate {
                state: TerminalProgressState::Indeterminate,
                progress: None,
            },
            &zh,
        )
        .unwrap();
        assert_eq!(zh_indet.label, "运行中");
        assert_eq!(zh_indet.tooltip, "任务运行中…");

        // Deactivate purges progress store
        host.dispatch_host_event(&HostEvent::TerminalProgressChanged {
            session_id: s1,
            pane_id: None,
            tab_id: None,
            progress: TerminalProgressUpdate {
                state: TerminalProgressState::Indeterminate,
                progress: None,
            },
        });
        assert!(ui.progress_for_session(s1).is_some());
        host.deactivate_plugin(&id).unwrap();
        assert_eq!(ui.progress_for_session(s1), None);
    }

    #[test]
    fn config_visible_false_hides_status_bar_across_domain_and_ui() {
        let shared = Arc::new(AtomicBool::new(true));
        let domain = StatusBarPlugin::with_shared_visibility(Arc::clone(&shared));
        let ui = StatusBarUiPlugin::with_shared_visibility(shared);

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).expect("register");
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(ui.is_visible());

        // Applying persisted config via host updates shared visibility immediately
        let hidden_toml = StatusBarConfig {
            visible: false,
            ..StatusBarConfig::default()
        }
        .to_toml_value();
        host.notify_config_changed(&id, &hidden_toml);
        assert!(!ui.is_visible());

        // Applying config directly on UI plugin restores visibility
        ui.apply_config(Some(
            &StatusBarConfig {
                visible: true,
                ..StatusBarConfig::default()
            }
            .to_toml_value(),
        ));
        assert!(ui.is_visible());

        // Applying hidden config directly on UI plugin hides bar again
        ui.apply_config(Some(&hidden_toml));
        assert!(!ui.is_visible());
    }

    #[test]
    fn dimensions_helper_formats_compactly() {
        assert_eq!(
            bar::format_dimensions(TerminalSize {
                cols: 149,
                rows: 38,
                ..TerminalSize::default()
            }),
            "·  149×38"
        );
    }

    #[test]
    fn i18n_bundles_register_and_have_en_zh_parity() {
        let en_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let zh_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(cmd_en, cmd_zh);

        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        assert_eq!(host.i18n().t("status_bar.no_session"), "No Session");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("status_bar.no_session"), "无会话");
    }

    #[test]
    fn connection_info_lifecycle_settings_commands_and_search() {
        let visible = Arc::new(AtomicBool::new(true));
        let progress = Arc::new(ProgressStore::new());
        let conn_info = Arc::new(ConnectionInfoStore::new());
        let conn_settings = Arc::new(RwLock::new(ConnectionInfoSettings::default()));
        let domain = StatusBarPlugin::with_shared_all(
            Arc::clone(&visible),
            Arc::clone(&progress),
            Arc::clone(&conn_info),
            Arc::clone(&conn_settings),
        );
        let ui = StatusBarUiPlugin::with_shared_all(visible, progress, conn_info, conn_settings);
        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).expect("register");
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );

        assert!(
            host.hook_mask()
                .is_active(HookFlags::ON_TRANSPORT_INTERACTION)
        );
        assert!(host.hook_mask().is_active(HookFlags::ON_STATE_CHANGED));
        assert_eq!(ui.settings_tabs().len(), 1);
        assert_eq!(ui.settings_tabs()[0].id, TAB_STATUS_BAR);

        let sid = SessionId::new();
        let info = SessionConnectionInfo {
            protocol: "SSH".to_string(),
            endpoint: "ops@prod:22".to_string(),
            security_level: pawsh_core::ConnectionSecurityLevel::PostQuantum,
            key_exchange: Some("mlkem768x25519-sha256".to_string()),
            cipher: Some("chacha20-poly1305@openssh.com".to_string()),
            mac: None,
            is_aead: true,
            host_key: Some("ssh-ed25519".to_string()),
            warnings: Vec::new(),
            details: vec![pawsh_core::ConnectionTechDetail::mono(
                pawsh_core::ConnectionDetailKind::Protocol,
                "SSH",
            )],
        };

        let ev = HostEvent::SessionTransportEvent(info.clone().into_plugin_event("ssh", sid));
        let actions = ui.apply_host_event(&ev);
        assert!(matches!(actions[..], [HostAction::NotifyPluginUi]));
        assert_eq!(ui.connection_info_for_session(sid), Some(info.clone()));

        // Duplicate identical update does not trigger redundant repaint
        assert!(ui.apply_host_event(&ev).is_empty());

        // Authenticating MUST preserve KEX info captured during handshake
        assert!(
            ui.apply_host_event(&HostEvent::SessionStateChanged {
                session_id: sid,
                state: ConnectionState::Authenticating,
            })
            .is_empty()
        );
        assert_eq!(ui.connection_info_for_session(sid), Some(info.clone()));

        // Connected keeps info
        assert!(
            ui.apply_host_event(&HostEvent::SessionStateChanged {
                session_id: sid,
                state: ConnectionState::Connected,
            })
            .is_empty()
        );
        assert!(ui.connection_info_for_session(sid).is_some());

        // Popover toggle, copy details, open settings
        let pop_actions = ui.dispatch_message(StatusBarUiMessage::ToggleConnectionInfoPopover);
        assert!(matches!(
            &pop_actions[..],
            [HostAction::TogglePopover(ov)] if ov.as_str() == OVERLAY_CONNECTION_INFO
        ));
        let copy_actions = ui.dispatch_message(StatusBarUiMessage::CopyConnectionInfo(
            info.format_clipboard_summary(),
        ));
        assert!(matches!(
            &copy_actions[..],
            [HostAction::WriteClipboard(_), HostAction::NotifyPluginUi]
        ));
        let settings_actions = ui.dispatch_message(StatusBarUiMessage::OpenConnectionInfoSettings);
        assert!(matches!(
            &settings_actions[..],
            [HostAction::ClosePopover, HostAction::OpenSettingsTab(tab)] if tab == TAB_STATUS_BAR
        ));

        // Command toggle flips enabled & persists config
        assert!(ui.connection_info_settings().enabled);
        let cmd_actions = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_CONNECTION_INFO));
        assert!(!ui.connection_info_settings().enabled);
        assert!(matches!(
            cmd_actions[0],
            HostAction::SavePluginConfig { .. }
        ));

        // Granular settings toggles update independently & persist
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoEnabled(true));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoShowMac(true));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoShowHostKey(true));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoCompactNames(false));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoShowForLocal(true));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoShowKex(false));
        let _ = ui.dispatch_message(StatusBarUiMessage::SetConnectionInfoShowCipher(false));
        let cs = ui.connection_info_settings();
        assert!(cs.enabled);
        assert!(cs.show_mac);
        assert!(cs.show_host_key);
        assert!(!cs.compact_names);
        assert!(cs.show_for_local);
        assert!(!cs.show_kex);
        assert!(!cs.show_cipher);

        // Disconnect clears info
        let disc_actions = ui.apply_host_event(&HostEvent::SessionStateChanged {
            session_id: sid,
            state: ConnectionState::Disconnected { reason: None },
        });
        assert!(matches!(disc_actions[..], [HostAction::NotifyPluginUi]));
        assert_eq!(ui.connection_info_for_session(sid), None);

        // Search items cover key connection info controls
        let items = settings_tab::build_settings_search_items();
        assert!(
            items
                .iter()
                .any(|item| item.title == i18n::StatusBarKey::SettingsConnEnabledTitle.key())
        );
        assert!(
            items
                .iter()
                .any(|item| item.title == i18n::StatusBarKey::SettingsConnLocalTitle.key())
        );

        // Deactivate clears store
        let _ = ui.apply_host_event(&ev);
        assert!(ui.connection_info_for_session(sid).is_some());
        host.deactivate_plugin(&id).expect("deactivate");
        assert_eq!(ui.connection_info_for_session(sid), None);
    }
}
