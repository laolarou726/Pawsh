//! Drag-and-Drop SFTP File Transfer plugin (`pawsh.scp`) for Pawsh.
//!
//! Listens to `HostEvent::ExternalFilesHover`, `HostEvent::ExternalFilesDropped`, and
//! `HostEvent::CwdChanged`, renders a sleek target-aware drop overlay on live SSH panes
//! (ignoring local shells), uploads single files / multi-file drops / recursive folders
//! asynchronously via pipelined `pawsh_ssh::SftpClient::upload_paths`, and surfaces
//! live progress toasts, a status-bar segment, and a Preferences history tab.

pub mod i18n;
pub mod overlay;
pub mod settings_tab;
pub mod state;

pub use i18n::{
    SCP_BUNDLE_EN, SCP_BUNDLE_ZH_CN, SCP_BUNDLES, SCP_CMD_BUNDLE_EN, SCP_CMD_BUNDLE_ZH_CN,
    ScpCmdKey, ScpKey,
};
pub use state::{
    DropHoverState, ScpConfig, ScpSharedState, ScpTransferId, ScpTransferRecord, ScpTransferStatus,
    ScpUiMsg,
};

use gpui_kit::{AnyElement, App, Keystroke, ParentElement, Styled, Task, Window, div};
use parking_lot::Mutex;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::{Chip, ControlSize, Tone};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::{
    HostActionSink, IconName, PaneOverlayContext, UiPlugin, WorkspaceRenderView,
    spawn_notify_refresh_task,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's drag-and-drop SFTP transfer plugin.
pub const PLUGIN_ID: &str = "pawsh.scp";

/// Preferences tab slug contributed by `pawsh.scp`.
pub const TAB_SCP: &str = "scp";

pub const CMD_TOGGLE_SCP: &str = "scp.toggle";
pub const CMD_OPEN_SETTINGS: &str = "scp.open_settings";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::FILE_DROP)
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES)
    .union(PluginCapabilities::FILESYSTEM_READ)
    .union(PluginCapabilities::NETWORK_IO);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.scp` sharing synchronized drop-zone and upload state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(ScpSharedState::new());
    (
        Box::new(ScpPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(ScpUiPlugin {
            shared,
            ui_refresh_task: None,
            overlay_motion: Arc::new(Mutex::new(overlay::ScpOverlayMotion::new())),
        }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, commands, i18n bundles, and file-drop hooks.
pub struct ScpPlugin {
    shared: Arc<ScpSharedState>,
}

impl ScpPlugin {
    pub fn with_shared(shared: Arc<ScpSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<ScpSharedState> {
        &self.shared
    }
}

impl PawshPlugin for ScpPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Drag-and-Drop SFTP Transfer",
            version: env!("CARGO_PKG_VERSION"),
            description: "Drop local files and folders onto SSH terminal panes to upload them.",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh", "pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(SCP_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.activate(ctx.raw_config(), Some(ctx.services()));
        ctx.subscribe_hooks(
            HookFlags::ON_FILE_DROP
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_LOCALE_CHANGED
                | HookFlags::ON_SESSION_CLOSED,
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SCP, PLUGIN_ID, "Toggle Drag-and-Drop SFTP")
                .with_description("Enable or disable drag-and-drop SFTP uploads onto SSH panes")
                .with_category("SFTP")
                .with_icon(IconName::Upload.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "Open Drag-and-Drop Transfer Settings",
            )
            .with_description(
                "Configure drag-and-drop SFTP destination, status bar progress, and transfer history",
            )
            .with_category("SFTP")
            .with_icon(IconName::Upload.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.set_config(ScpConfig::from_toml(Some(config)));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::CwdChanged { session_id, cwd } => {
                self.shared.record_cwd(*session_id, cwd);
                Vec::new()
            }
            HostEvent::ExternalFilesHover {
                pane_id,
                session_id,
                hovering,
                count,
            } => {
                if self
                    .shared
                    .handle_files_hover(*pane_id, *session_id, *hovering, *count)
                {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::ExternalFilesDropped {
                pane_id,
                session_id,
                paths,
            } => {
                if self
                    .shared
                    .handle_files_dropped(*pane_id, *session_id, paths.clone())
                    .is_some()
                {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.forget_session(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.scp`.
pub struct ScpUiPlugin {
    shared: Arc<ScpSharedState>,
    ui_refresh_task: Option<Task<()>>,
    overlay_motion: Arc<Mutex<overlay::ScpOverlayMotion>>,
}

impl ScpUiPlugin {
    pub fn with_shared(shared: Arc<ScpSharedState>) -> Self {
        Self {
            shared,
            ui_refresh_task: None,
            overlay_motion: Arc::new(Mutex::new(overlay::ScpOverlayMotion::new())),
        }
    }

    pub fn shared(&self) -> &Arc<ScpSharedState> {
        &self.shared
    }

    /// Pure message handler callable both from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: &ScpUiMsg) -> Vec<HostAction> {
        match *msg {
            ScpUiMsg::SetEnabled(v) => {
                let mut cfg = self.shared.config();
                cfg.enabled = v;
                self.shared.set_config(cfg.clone());
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            ScpUiMsg::SetShowStatusSegment(v) => {
                let mut cfg = self.shared.config();
                cfg.show_status_segment = v;
                self.shared.set_config(cfg.clone());
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            ScpUiMsg::BeginEditFallbackDir => {
                self.shared.begin_edit_fallback_dir();
                vec![HostAction::NotifyPluginUi]
            }
            ScpUiMsg::SetFallbackDirSelection { anchor, cursor } => {
                self.shared.set_fallback_dir_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            ScpUiMsg::CommitFallbackDir => {
                let cfg = self.shared.commit_fallback_dir();
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            ScpUiMsg::CancelEditFallbackDir => {
                self.shared.cancel_edit_fallback_dir();
                vec![HostAction::NotifyPluginUi]
            }
            ScpUiMsg::CancelTransfer(id) => {
                self.shared.cancel_transfer(id);
                vec![HostAction::NotifyPluginUi]
            }
            ScpUiMsg::DismissToast(id) => {
                self.shared.dismiss_toast(id);
                vec![HostAction::NotifyPluginUi]
            }
            ScpUiMsg::ClearHistory => {
                self.shared.clear_history();
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Pure command handler usable without a live GPUI window.
    pub fn dispatch_command(&self, command_id: &CommandId) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_SCP => {
                let next = !self.shared.config().enabled;
                self.process_message(&ScpUiMsg::SetEnabled(next))
            }
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_SCP.to_string())],
            _ => Vec::new(),
        }
    }
    /// Gated keyboard handler usable from both GPUI `handle_key_down` and headless unit tests.
    pub fn process_key_down_gated(
        &self,
        keystroke: &Keystroke,
        settings_open: bool,
        active_settings_tab: Option<&str>,
    ) -> Option<Vec<HostAction>> {
        if !self.shared.is_editing_fallback_dir() {
            return None;
        }
        if !settings_open || active_settings_tab != Some(TAB_SCP) {
            self.shared.cancel_edit_fallback_dir();
            return None;
        }
        match keystroke.key.as_str() {
            "enter" => Some(self.process_message(&ScpUiMsg::CommitFallbackDir)),
            "escape" => Some(self.process_message(&ScpUiMsg::CancelEditFallbackDir)),
            "backspace" => {
                self.shared.edit_fallback_dir_backspace();
                Some(vec![HostAction::NotifyPluginUi])
            }
            "u" if keystroke.modifiers.control || keystroke.modifiers.platform => {
                self.shared.edit_fallback_dir_clear();
                Some(vec![HostAction::NotifyPluginUi])
            }
            _ if keystroke.modifiers.control || keystroke.modifiers.platform => {
                // Allow host shortcuts such as Ctrl+V / Cmd+V (`PasteClipboard` -> `handle_paste`).
                None
            }
            _ => {
                if !keystroke.modifiers.alt
                    && let Some(ref ch) = keystroke.key_char
                    && !ch.is_empty()
                    && !ch.chars().all(char::is_control)
                {
                    self.shared.edit_fallback_dir_insert(ch);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
        }
    }

    /// Gated clipboard paste handler usable from both GPUI `handle_paste` and headless unit tests.
    pub fn process_paste_gated(
        &self,
        text: &str,
        settings_open: bool,
        active_settings_tab: Option<&str>,
    ) -> Option<Vec<HostAction>> {
        if !self.shared.is_editing_fallback_dir() {
            return None;
        }
        if !settings_open || active_settings_tab != Some(TAB_SCP) {
            self.shared.cancel_edit_fallback_dir();
            return None;
        }
        self.shared.edit_fallback_dir_insert(text);
        Some(vec![HostAction::NotifyPluginUi])
    }
}

impl UiPlugin for ScpUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        35
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            self.shared.activate(config, None);
        }

        // Event-driven GPUI window refresh triggered only on state revision bumps & one-shot
        // toast expiry timers (0% idle CPU, zero periodic polling).
        let shared = Arc::clone(&self.shared);
        self.ui_refresh_task = Some(spawn_notify_refresh_task(
            shared.notify_handle(),
            move || shared.is_active().then(|| shared.revision()),
            window,
            cx,
        ));

        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui_refresh_task = None;
        self.overlay_motion.lock().clear();
        self.shared.deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn subscribed_events(&self) -> HookFlags {
        // Authoritative event handling lives exclusively in `ScpPlugin::on_host_event`.
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.shared.is_editing_fallback_dir()
            && view.settings_open
            && view.active_settings_tab == Some(TAB_SCP)
    }

    fn handle_event(
        &mut self,
        _event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        // Authoritative event handling (CwdChanged, ExternalFilesHover, ExternalFilesDropped,
        // SessionClosed, LocaleChanged) lives exclusively in `ScpPlugin::on_host_event` so
        // `broadcast_host_event` never triggers duplicate concurrent SFTP uploads on a single drop.
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared.sync_services(view.services);
        self.dispatch_command(command_id)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<ScpUiMsg>() else {
            return Vec::new();
        };
        self.process_message(&action)
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !self.shared.is_editing_fallback_dir() {
            return None;
        }
        if !view.settings_open || view.active_settings_tab != Some(TAB_SCP) {
            self.shared.cancel_edit_fallback_dir();
            return None;
        }
        match keystroke.key.as_str() {
            "enter" => return Some(self.process_message(&ScpUiMsg::CommitFallbackDir)),
            "escape" => return Some(self.process_message(&ScpUiMsg::CancelEditFallbackDir)),
            "u" if keystroke.modifiers.control || keystroke.modifiers.platform => {
                self.shared.edit_fallback_dir_clear();
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            _ => {}
        }
        if self
            .shared
            .handle_fallback_dir_keystroke(keystroke, cx)
            .is_handled()
        {
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        self.process_key_down_gated(keystroke, view.settings_open, view.active_settings_tab)
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !view.settings_open || view.active_settings_tab != Some(TAB_SCP) {
            return None;
        }
        self.shared.copy_fallback_dir_selection()
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.process_paste_gated(text, view.settings_open, view.active_settings_tab)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.process_paste_gated(text, view.settings_open, view.active_settings_tab)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SCP.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: ScpKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Upload.asset_path().to_string()),
            priority: 68,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_SCP, ScpKey::SettingsEnabledTitle.key())
                .with_section(ScpKey::SettingsSectionGeneral.key())
                .with_keywords([
                    ScpKey::SettingsStatusBarTitle.key(),
                    "scp",
                    "upload",
                    "drag and drop",
                ]),
            SettingsSearchItem::new(TAB_SCP, ScpKey::SettingsFallbackDirTitle.key())
                .with_section(ScpKey::SettingsSectionGeneral.key())
                .with_description(ScpKey::SettingsFallbackDirSubtitle.key()),
            SettingsSearchItem::new(TAB_SCP, ScpKey::SettingsSectionHistory.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SCP {
            return None;
        }
        let cfg = self.shared.config();
        let editing = self.shared.is_editing_fallback_dir();
        let draft = self.shared.fallback_dir_edit_state();
        let history = self.shared.all_transfers();
        Some(settings_tab::render_settings_tab(
            &cfg, editing, &draft, &history, view, sink,
        ))
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.shared.sync_services(view.services);
        overlay::render_scp_overlay_with_motion(&self.shared, &self.overlay_motion, ctx, view, sink)
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right
            || !self.shared.is_active()
            || !self.shared.config().show_status_segment
        {
            return Vec::new();
        }
        let active = self.shared.active_transfers();
        let Some(first) = active.first() else {
            return Vec::new();
        };
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "transfer fraction is clamped to [0.0, 1.0] so percentage fits in 0..=100"
        )]
        let pct = (first.fraction() * 100.0).round() as u32;
        let label = view.fmt(ScpKey::status_uploading(
            pct,
            first.items_completed,
            first.items_total,
        ));
        let tip = format!(
            "{} → {}:{} ({})",
            first.current_item,
            first.host_label,
            first.target_dir,
            pawsh_core::format_rate(first.speed_bytes_per_sec)
        );
        let open_sink = Rc::clone(sink);

        vec![
            div()
                .flex_shrink_0()
                .child(
                    Chip::new("scp-status-chip", label, ct)
                        .tone(Tone::Accent)
                        .active(true)
                        .size(ControlSize::Xs)
                        .icon(IconName::Upload)
                        .tooltip(tip)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            open_sink(HostAction::OpenSettingsTab(TAB_SCP.to_string()), window, cx);
                        }),
                )
                .motion_enter("scp-status-segment", &motion, TransitionPreset::Fade),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{Locale, PaneId, SessionId};
    use pawsh_plugin_api::PluginHost;
    use pawsh_ssh::SshSessionRegistry;
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::time::Duration;

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(ScpKey);
        pawsh_core::assert_catalog_valid!(ScpCmdKey);

        let en_entries = SCP_BUNDLE_EN.collect_entries();
        let zh_entries = SCP_BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(en_keys.len(), en_entries.len());
        assert_eq!(zh_keys.len(), zh_entries.len());
        assert_eq!(en_keys, zh_keys);
        for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
            assert_ne!(v.trim(), "");
        }

        let cmd_en_entries = SCP_CMD_BUNDLE_EN.collect_entries();
        let cmd_zh_entries = SCP_CMD_BUNDLE_ZH_CN.collect_entries();
        let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(cmd_en, cmd_zh);
        assert!(!cmd_en.contains("cmd.category.SFTP"));
        assert!(!cmd_en.contains("cmd.category.sftp"));
    }

    #[test]
    fn ui_plugin_declares_filtered_events_settings_tab_key_and_input_gating() {
        use pawsh_ui::I18nUiExt;

        let shared = Arc::new(ScpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = ScpUiPlugin::with_shared(Arc::clone(&shared));

        assert_eq!(ui.subscribed_events(), HookFlags::empty());

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].label, "scp.tab.title");

        let reg = pawsh_core::I18nRegistry::with_locale(Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), SCP_BUNDLES);
        assert_eq!(
            reg.snapshot().resolve_settings_tab_label(&tabs[0]).as_str(),
            "Drag & Drop Transfer"
        );
        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.snapshot().resolve_settings_tab_label(&tabs[0]).as_str(),
            "拖拽传输"
        );

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = reg.snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = pawsh_ui::motion::MotionPolicy::instant();
        let make_view =
            |settings_open: bool, active_settings_tab: Option<&'static str>| WorkspaceRenderView {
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
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
                active_overlay: None,
                active_popover: None,
                settings_open,
                active_settings_tab,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };

        assert!(!ui.wants_input(&make_view(false, None)));
        assert!(!ui.wants_input(&make_view(true, Some(TAB_SCP))));

        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        assert!(!ui.wants_input(&make_view(false, Some(TAB_SCP))));
        assert!(!ui.wants_input(&make_view(true, Some("terminal"))));
        assert!(ui.wants_input(&make_view(true, Some(TAB_SCP))));

        ui.process_message(&ScpUiMsg::CancelEditFallbackDir);
        assert!(!ui.wants_input(&make_view(true, Some(TAB_SCP))));
    }

    #[tokio::test]
    async fn notify_wakes_on_revision_bump_and_one_shot_toast_expiry() {
        let shared = Arc::new(ScpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let notify = shared.notify_handle();

        // Revision bump wakes parked Notify waiter immediately.
        let mut waiter = std::pin::pin!(notify.notified());
        waiter.as_mut().enable();
        shared.bump_revision();
        tokio::time::timeout(Duration::from_millis(200), waiter)
            .await
            .expect("bump_revision must wake notify waiter");

        // Completed transfer schedules a one-shot toast expiry wake.
        let mut cfg = shared.config();
        cfg.auto_dismiss_ms = 1_000;
        shared.set_config(cfg);
        let tok = pawsh_ssh::TransferCancelToken::new();
        let now = std::time::Instant::now();
        shared.insert_transfer_for_test(ScpTransferRecord {
            id: ScpTransferId(99),
            pane_id: PaneId::new(),
            session_id: SessionId::new(),
            host_label: "ops@prod".into(),
            target_dir: "/tmp".into(),
            current_item: "file.txt".into(),
            items_completed: 0,
            items_total: 1,
            bytes_transferred: 0,
            total_bytes: 100,
            speed_bytes_per_sec: 0,
            status: ScpTransferStatus::Running,
            cancel_token: tok.clone(),
            toast_dismissed: false,
            started_at: now,
            last_sample_at: now,
            last_sample_bytes: 0,
            finished_at: None,
        });
        shared.finish_transfer(
            ScpTransferId(99),
            Ok(pawsh_ssh::SftpTransferSummary {
                bytes_transferred: 100,
                files_transferred: 1,
                directories_created: 0,
            }),
            &tok,
        );
        let rev_after_finish = shared.revision();
        let mut expiry_waiter = std::pin::pin!(notify.notified());
        expiry_waiter.as_mut().enable();
        tokio::time::timeout(Duration::from_millis(1_500), expiry_waiter)
            .await
            .expect("one-shot toast expiry timer must wake notify");
        assert!(shared.revision() > rev_after_finish);
    }

    #[test]
    fn scp_config_roundtrips_and_clamps_bounds() {
        let cfg = ScpConfig {
            enabled: true,
            fallback_remote_dir: "  /srv/uploads  ".into(),
            auto_dismiss_ms: 50,
            show_status_segment: true,
        }
        .clamped();
        assert_eq!(cfg.fallback_remote_dir, "/srv/uploads");
        assert_eq!(cfg.auto_dismiss_ms, 1_000);

        let toml_val = cfg.to_toml();
        assert_eq!(ScpConfig::from_toml(Some(&toml_val)), cfg);

        // Legacy configs containing `enable_sftp_fallback` must deserialize cleanly.
        let legacy: toml::Value = toml::from_str(
            r#"
            enabled = true
            fallback_remote_dir = "/srv/legacy"
            enable_sftp_fallback = false
            auto_dismiss_ms = 5000
            show_status_segment = false
            "#,
        )
        .unwrap();
        let loaded = ScpConfig::from_toml(Some(&legacy));
        assert!(loaded.enabled);
        assert_eq!(loaded.fallback_remote_dir, "/srv/legacy");
        assert_eq!(loaded.auto_dismiss_ms, 5000);
        assert!(!loaded.show_status_segment);

        let empty_dir = ScpConfig {
            fallback_remote_dir: "   ".into(),
            ..Default::default()
        }
        .clamped();
        assert_eq!(empty_dir.fallback_remote_dir, "~");
    }

    #[test]
    fn drop_filtering_ignores_local_sessions_and_osc7_cwd_takes_priority() {
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(ScpSharedState::with_session_registry(reg));
        shared.activate(None, None);

        let local_sid = SessionId::new();
        let pane_id = PaneId::new();

        // Unregistered (local) session must NOT trigger hover or drop uploads.
        assert!(!shared.is_ssh_session(local_sid));
        assert!(!shared.handle_files_hover(pane_id, local_sid, true, 2));
        assert!(shared.hover_for_pane(pane_id).is_none());
        assert!(
            shared
                .handle_files_dropped(pane_id, local_sid, vec![PathBuf::from("/tmp/a.txt")])
                .is_none()
        );

        // OSC 7 CWD overrides fallback_remote_dir cleanly.
        let ssh_sid = SessionId::new();
        assert_eq!(shared.resolve_display_target_dir(ssh_sid), "~");
        shared.record_cwd(ssh_sid, "/var/www/app");
        assert_eq!(shared.resolve_display_target_dir(ssh_sid), "/var/www/app");

        shared.forget_session(ssh_sid);
        assert_eq!(shared.resolve_display_target_dir(ssh_sid), "~");
    }

    #[test]
    fn lifecycle_registers_hooks_commands_translations_and_handles_settings_messages() {
        let shared = Arc::new(ScpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let domain = ScpPlugin::with_shared(Arc::clone(&shared));
        let ui = ScpUiPlugin::with_shared(Arc::clone(&shared));

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(host.hook_mask().is_active(HookFlags::ON_FILE_DROP));
        assert!(host.hook_mask().is_active(HookFlags::ON_CWD_CHANGED));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SCP))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_some()
        );

        assert_eq!(host.i18n().t("scp.tab.title"), "Drag & Drop Transfer");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("scp.tab.title"), "拖拽传输");

        // CwdChanged host event updates tracked remote target directory.
        let sid = SessionId::new();
        let _ = host.dispatch_host_event(&HostEvent::CwdChanged {
            session_id: sid,
            cwd: "/opt/deploy".into(),
        });
        assert_eq!(shared.resolve_display_target_dir(sid), "/opt/deploy");

        // Inline fallback directory editor round-trips and emits SavePluginConfig.
        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        assert!(shared.is_editing_fallback_dir());
        shared.edit_fallback_dir_clear();
        shared.edit_fallback_dir_insert("/tmp/drops");
        let actions = ui.process_message(&ScpUiMsg::CommitFallbackDir);
        assert!(!shared.is_editing_fallback_dir());
        assert_eq!(shared.config().fallback_remote_dir, "/tmp/drops");
        assert!(matches!(
            actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));

        // Toggle command flips enabled flag.
        let toggle_actions = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_SCP));
        assert!(!shared.config().enabled);
        assert!(matches!(
            toggle_actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));

        host.deactivate_plugin(&id).unwrap();
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
    }

    #[test]
    fn scp_transfer_record_fraction_and_toast_auto_dismiss_behave_accurately() {
        let now = std::time::Instant::now();
        let mut rec = ScpTransferRecord {
            id: ScpTransferId(1),
            pane_id: PaneId::new(),
            session_id: SessionId::new(),
            host_label: "ops@prod".into(),
            target_dir: "/srv/app".into(),
            current_item: "bundle.tar.gz".into(),
            items_completed: 0,
            items_total: 2,
            bytes_transferred: 250,
            total_bytes: 1_000,
            speed_bytes_per_sec: 125_000,
            status: ScpTransferStatus::Running,
            cancel_token: pawsh_ssh::TransferCancelToken::new(),
            toast_dismissed: false,
            started_at: now,
            last_sample_at: now,
            last_sample_bytes: 0,
            finished_at: None,
        };

        assert!((rec.fraction() - 0.25).abs() < 1e-4);
        assert!(rec.is_visible_toast(Duration::from_secs(4)));

        rec.status = ScpTransferStatus::Completed {
            files_transferred: 2,
            directories_created: 0,
        };
        rec.finished_at = Some(now);
        assert!((rec.fraction() - 1.0).abs() < 1e-4);
        assert!(rec.is_visible_toast(Duration::from_secs(4)));

        rec.toast_dismissed = true;
        assert!(!rec.is_visible_toast(Duration::from_secs(4)));

        // Expired completed toast is hidden automatically.
        rec.toast_dismissed = false;
        rec.finished_at = Some(now.checked_sub(Duration::from_secs(10)).unwrap());
        assert!(!rec.is_visible_toast(Duration::from_secs(4)));

        // Failed toast stays visible until explicitly dismissed.
        rec.status = ScpTransferStatus::Failed("permission denied".into());
        assert!(rec.is_visible_toast(Duration::from_secs(4)));
    }

    #[test]
    fn host_event_is_handled_authoritatively_by_domain_plugin_without_duplicate_dispatch() {
        let reg = Arc::new(SshSessionRegistry::new());
        let sid = SessionId::new();
        let profile = pawsh_ssh::SshProfile::new("prod", "10.0.0.1", "ops");
        let live = pawsh_ssh::LiveSshSession::new_detached(sid, Arc::new(profile));
        reg.register(live);

        let shared = Arc::new(ScpSharedState::with_session_registry(reg));
        shared.activate(None, None);
        let mut domain = ScpPlugin::with_shared(Arc::clone(&shared));

        // Domain plugin handles CwdChanged & LocaleChanged authoritatively.
        assert!(
            domain
                .on_host_event(&HostEvent::CwdChanged {
                    session_id: sid,
                    cwd: "/var/app".into(),
                })
                .is_empty()
        );
        assert_eq!(shared.resolve_display_target_dir(sid), "/var/app");
        let locale_actions = domain.on_host_event(&HostEvent::LocaleChanged(Locale::ZhCn));
        assert!(
            locale_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        // Disconnected/local sessions do not show hover overlays or launch transfers.
        let pane_id = PaneId::new();
        let hover_ev = HostEvent::ExternalFilesHover {
            pane_id,
            session_id: sid,
            hovering: true,
            count: 3,
        };
        assert!(domain.on_host_event(&hover_ev).is_empty());
        assert!(shared.hover_for_pane(pane_id).is_none());

        let drop_ev = HostEvent::ExternalFilesDropped {
            pane_id,
            session_id: SessionId::new(),
            paths: vec![PathBuf::from("/tmp/example.txt")],
        };
        assert!(domain.on_host_event(&drop_ev).is_empty());
        assert!(shared.active_transfers().is_empty());

        // SessionClosed forgets tracked CWD cleanly.
        let _ = domain.on_host_event(&HostEvent::SessionClosed { session_id: sid });
        assert_eq!(shared.resolve_display_target_dir(sid), "~");
    }

    #[test]
    fn fallback_dir_keyboard_and_paste_are_strictly_gated_on_scp_settings_tab() {
        let shared = Arc::new(ScpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = ScpUiPlugin::with_shared(Arc::clone(&shared));

        // Begin editing inside Preferences > SCP Transfer.
        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        assert!(shared.is_editing_fallback_dir());

        // Typing while SCP settings tab is open mutates the draft.
        let mut key_a = Keystroke::parse("a").unwrap();
        key_a.key_char = Some("a".to_string());
        let handled = ui.process_key_down_gated(&key_a, true, Some(TAB_SCP));
        assert!(handled.is_some());
        assert!(shared.fallback_dir_draft().ends_with('a'));

        // Ctrl+V passes through (`None`) so GPUI dispatches Paste instead of swallowing it.
        let ctrl_v = Keystroke::parse("ctrl-v").unwrap();
        assert!(
            ui.process_key_down_gated(&ctrl_v, true, Some(TAB_SCP))
                .is_none()
        );
        assert!(shared.is_editing_fallback_dir());

        // Paste while on SCP settings tab appends sanitized text.
        let pasted = ui.process_paste_gated("/uploads\n", true, Some(TAB_SCP));
        assert!(pasted.is_some());
        assert!(shared.fallback_dir_draft().ends_with("/uploads"));

        // Switching to another settings tab cancels editing and never steals keystrokes!
        let handled_other = ui.process_key_down_gated(&key_a, true, Some("general"));
        assert!(handled_other.is_none());
        assert!(!shared.is_editing_fallback_dir());

        // Closing Preferences while editing cancels editing and never locks the terminal!
        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        assert!(shared.is_editing_fallback_dir());
        assert!(
            ui.process_key_down_gated(&key_a, false, Some(TAB_SCP))
                .is_none()
        );
        assert!(!shared.is_editing_fallback_dir());

        // Paste while Preferences is closed also cancels editing and returns None.
        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        assert!(
            ui.process_paste_gated("/var", false, Some(TAB_SCP))
                .is_none()
        );
        assert!(!shared.is_editing_fallback_dir());
    }

    #[test]
    fn fallback_dir_supports_selection_copy_and_caret_replace() {
        let shared = Arc::new(ScpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = ScpUiPlugin::with_shared(Arc::clone(&shared));

        ui.process_message(&ScpUiMsg::BeginEditFallbackDir);
        shared.edit_fallback_dir_clear();
        shared.edit_fallback_dir_insert("/srv/uploads/tmp");
        ui.process_message(&ScpUiMsg::SetFallbackDirSelection {
            anchor: Some(5),
            cursor: 12,
        });
        assert_eq!(
            shared.copy_fallback_dir_selection().as_deref(),
            Some("uploads")
        );
        shared.edit_fallback_dir_insert("releases");
        assert_eq!(shared.fallback_dir_draft(), "/srv/releases/tmp");
    }

    #[test]
    fn finish_transfer_preserves_cancellation_and_tracks_files_and_empty_dirs() {
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(ScpSharedState::with_session_registry(reg));
        shared.activate(None, None);

        let sid = SessionId::new();
        let pane_id = PaneId::new();
        let make_rec = |id: u64, cancel_token: pawsh_ssh::TransferCancelToken| {
            let now = std::time::Instant::now();
            ScpTransferRecord {
                id: ScpTransferId(id),
                pane_id,
                session_id: sid,
                host_label: "ops@prod".into(),
                target_dir: "/srv/app".into(),
                current_item: "item".into(),
                items_completed: 0,
                items_total: 1,
                bytes_transferred: 0,
                total_bytes: 0,
                speed_bytes_per_sec: 128,
                status: ScpTransferStatus::Running,
                cancel_token,
                toast_dismissed: false,
                started_at: now,
                last_sample_at: now,
                last_sample_bytes: 0,
                finished_at: None,
            }
        };

        // 1. Cancelled token wins over a subsequent transport error (no race overwrite to Failed).
        let cancel_tok = pawsh_ssh::TransferCancelToken::new();
        cancel_tok.cancel();
        let rec_cancel = make_rec(1, cancel_tok.clone());
        shared.insert_transfer_for_test(rec_cancel);
        shared.finish_transfer(
            ScpTransferId(1),
            Err(pawsh_ssh::SftpError::Closed),
            &cancel_tok,
        );
        let after_cancel = shared
            .all_transfers()
            .into_iter()
            .find(|r| r.id == ScpTransferId(1))
            .unwrap();
        assert_eq!(after_cancel.status, ScpTransferStatus::Cancelled);
        assert_eq!(after_cancel.speed_bytes_per_sec, 0);
        assert!(after_cancel.finished_at.is_some());

        // 2. Normal file batch completion records file count and bytes.
        let tok_ok = pawsh_ssh::TransferCancelToken::new();
        shared.insert_transfer_for_test(make_rec(2, tok_ok.clone()));
        shared.finish_transfer(
            ScpTransferId(2),
            Ok(pawsh_ssh::SftpTransferSummary {
                bytes_transferred: 4096,
                files_transferred: 3,
                directories_created: 1,
            }),
            &tok_ok,
        );
        let after_ok = shared
            .all_transfers()
            .into_iter()
            .find(|r| r.id == ScpTransferId(2))
            .unwrap();
        assert_eq!(
            after_ok.status,
            ScpTransferStatus::Completed {
                files_transferred: 3,
                directories_created: 1,
            }
        );
        assert_eq!(after_ok.items_completed, 3);
        assert_eq!(after_ok.items_total, 3);
        assert_eq!(after_ok.bytes_transferred, 4096);

        // 3. Empty-directory-only batch records created directory count.
        let tok_dir = pawsh_ssh::TransferCancelToken::new();
        shared.insert_transfer_for_test(make_rec(3, tok_dir.clone()));
        shared.finish_transfer(
            ScpTransferId(3),
            Ok(pawsh_ssh::SftpTransferSummary {
                bytes_transferred: 0,
                files_transferred: 0,
                directories_created: 2,
            }),
            &tok_dir,
        );
        let after_dir = shared
            .all_transfers()
            .into_iter()
            .find(|r| r.id == ScpTransferId(3))
            .unwrap();
        assert_eq!(
            after_dir.status,
            ScpTransferStatus::Completed {
                files_transferred: 0,
                directories_created: 2,
            }
        );
        assert_eq!(after_dir.items_completed, 2);
        assert_eq!(after_dir.items_total, 2);
    }
}
