//! VSCode-like Cursor-Anchored Terminal IntelliSense Plugin (`pawsh.intellisense`) for Pawsh.
//!
//! Provides fast fuzzy & prefix completion across built-in CLI command/subcommand/flag specs,
//! multi-shell command history (`bash`, `zsh`, `PowerShell`, `fish`, plus live Pawsh learning),
//! and bounded local filesystem path completion. Automatically hides inside alternate-screen
//! TUIs (`vim`, `htop`, `less`, `tmux`) and empty prompts.

pub mod engine;
pub mod history;
pub mod i18n;
pub mod paths;
pub mod popup;
pub mod settings_tab;
pub mod specs;

use engine::{CompletionItem, IntelliSenseConfig, IntelliSenseEngine, compute_replacement_bytes};
use gpui::{AnyElement, App, Keystroke, ScrollHandle, Window, point, px};
use history::HistoryStore;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{Osc133Marker, PaneId, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SettingsTabDescriptor, TerminalInputKind,
};
use pawsh_ui::{
    ActiveCursorContext, HostActionSink, IconName, PaneOverlayContext, UiPlugin,
    WorkspaceRenderView,
};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum delay between a typing keystroke and PTY echo before auto-trigger disarms.
const AUTO_TRIGGER_ARM_TTL: Duration = Duration::from_millis(2000);

pub const PLUGIN_ID: &str = "pawsh.intellisense";
pub const TAB_INTELLISENSE: &str = "intellisense";
pub const CMD_TRIGGER: &str = "intellisense.trigger";
pub const CMD_TOGGLE: &str = "intellisense.toggle";
pub const CMD_RELOAD_HISTORY: &str = "intellisense.reload_history";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::FILESYSTEM_READ);

/// Plugin-private UI actions routed through [`HostAction::PluginMessage`].
#[derive(Debug)]
pub(crate) enum IntelliSenseMsg {
    AcceptIndex(usize),
    UpdateConfig(IntelliSenseConfig),
    ReloadHistory,
    ClearHistory,
}

/// Shared state coordinated between the zero-UI [`IntelliSensePlugin`] and GPUI [`IntelliSenseUiPlugin`].
struct SharedState {
    config: RwLock<IntelliSenseConfig>,
    engine: IntelliSenseEngine,
    history_loaded: Mutex<bool>,
}

impl SharedState {
    fn new() -> Self {
        let history = Arc::new(RwLock::new(HistoryStore::default()));
        Self {
            config: RwLock::new(IntelliSenseConfig::default()),
            engine: IntelliSenseEngine::new(history),
            history_loaded: Mutex::new(false),
        }
    }

    fn ensure_history_loaded_async(&self) {
        let mut loaded = self.history_loaded.lock();
        if !*loaded {
            *loaded = true;
            HistoryStore::spawn_background_load(Arc::clone(self.engine.history()));
        }
    }
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.intellisense`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(SharedState::new());
    (
        Box::new(IntelliSensePlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(IntelliSenseUiPlugin::with_shared(shared)),
    )
}

/// Zero-UI lifecycle plugin owning manifest, i18n bundles, commands, hooks, and config sync.
pub struct IntelliSensePlugin {
    shared: Arc<SharedState>,
}

impl Default for IntelliSensePlugin {
    fn default() -> Self {
        Self {
            shared: Arc::new(SharedState::new()),
        }
    }
}

impl PawshPlugin for IntelliSensePlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "IntelliSense",
            version: env!("CARGO_PKG_VERSION"),
            description: "VSCode-like cursor-anchored command, flag, history, and path completion popup",
            author: "Pawsh",
            category: PluginCategory::Utility,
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
        let cfg = IntelliSenseConfig::from_toml(ctx.raw_config());
        *self.shared.config.write() = cfg.clone();

        if cfg.enable_history {
            self.shared.ensure_history_loaded_async();
        }

        ctx.register_command(
            CommandSpec::new(CMD_TRIGGER, PLUGIN_ID, "Trigger IntelliSense Suggestions")
                .with_description(
                    "Open the cursor-anchored completion popup at the terminal cursor",
                )
                .with_category("Terminal")
                .with_icon(IconName::Sparkles.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-space", "ctrl-space"))
                .with_shortcut_hints("^Space", "Ctrl+Space"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE, PLUGIN_ID, "Toggle IntelliSense")
                .with_description("Enable or disable terminal command IntelliSense")
                .with_category("Terminal")
                .with_icon(IconName::Sparkles.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_RELOAD_HISTORY,
                PLUGIN_ID,
                "Reload IntelliSense Shell History",
            )
            .with_description("Re-index bash, zsh, PowerShell, and fish command history files")
            .with_category("Terminal")
            .with_icon(IconName::RotateCcw.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_INTELLISENSE
                | HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_LOCALE_CHANGED,
        )?;

        ctx.logger().debug("pawsh.intellisense activated");
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.engine.clear_path_cache();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = IntelliSenseConfig::from_toml(Some(config));
        *self.shared.config.write() = parsed;
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        if let HostEvent::CwdChanged { .. } = event {
            self.shared.engine.clear_path_cache();
        }
        Vec::new()
    }
}

/// Applies minimal replacement bytes (leading `0x7f` DEL erasures followed by UTF-8 suffix)
/// to `line` to compute the exact expected terminal prompt line after PTY echo settles.
fn apply_replacement_bytes(line: &str, bytes: &[u8]) -> String {
    let mut out = line.to_string();
    let del_count = bytes.iter().take_while(|&&b| b == 0x7f).count();
    for _ in 0..del_count {
        out.pop();
    }
    if del_count < bytes.len() {
        out.push_str(&String::from_utf8_lossy(&bytes[del_count..]));
    }
    out
}

/// Interactive popup runtime state synchronized between keyboard input and pane overlay rendering.
#[derive(Clone, Debug, Default)]
struct PopupState {
    visible: bool,
    open_epoch: u64,
    manual_triggered: bool,
    user_navigated: bool,
    typing_armed: bool,
    armed_pane: Option<PaneId>,
    armed_at: Option<Instant>,
    needs_hide_notify: bool,
    last_recorded_line: Option<(SessionId, String)>,
    dismissed_line: Option<String>,
    pending_accept_source: Option<String>,
    last_pane: Option<PaneId>,
    last_session: Option<SessionId>,
    last_line: String,
    selected: usize,
    items: Vec<CompletionItem>,
    scroll_handle: ScrollHandle,
    scroll_pending: bool,
}

impl PopupState {
    fn hide(&mut self) {
        self.visible = false;
        self.manual_triggered = false;
        self.user_navigated = false;
        self.selected = 0;
        self.scroll_pending = false;
        self.items.clear();
    }

    fn disarm_and_hide(&mut self) {
        self.hide();
        self.typing_armed = false;
        self.armed_pane = None;
        self.armed_at = None;
    }
}

/// GPUI 0.3 UI companion plugin rendering the cursor-anchored completion popup, handling
/// keyboard navigation/acceptance, and providing the Preferences -> IntelliSense tab.
pub struct IntelliSenseUiPlugin {
    shared: Arc<SharedState>,
    popup: Mutex<PopupState>,
}

impl Default for IntelliSenseUiPlugin {
    fn default() -> Self {
        Self::with_shared(Arc::new(SharedState::new()))
    }
}

impl IntelliSenseUiPlugin {
    fn with_shared(shared: Arc<SharedState>) -> Self {
        Self {
            shared,
            popup: Mutex::new(PopupState::default()),
        }
    }

    /// Updates typing-intent state machine from terminal input activity and returns any UI
    /// refresh actions needed when the popup hides.
    pub fn notify_input_activity(
        &self,
        pane_id: PaneId,
        kind: TerminalInputKind,
    ) -> Vec<HostAction> {
        let mut popup = self.popup.lock();
        let was_visible = popup.visible;
        if popup.last_pane != Some(pane_id) {
            popup.disarm_and_hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_pane = Some(pane_id);
        }

        match kind {
            TerminalInputKind::Text => {
                popup.typing_armed = true;
                popup.armed_pane = Some(pane_id);
                popup.armed_at = Some(Instant::now());
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
                popup.user_navigated = false;
            }
            TerminalInputKind::Delete => {
                if popup.typing_armed && popup.armed_pane == Some(pane_id) {
                    popup.armed_at = Some(Instant::now());
                    popup.dismissed_line = None;
                    popup.pending_accept_source = None;
                    popup.user_navigated = false;
                }
            }
            TerminalInputKind::Submit => {
                popup.disarm_and_hide();
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
                popup.last_line.clear();
            }
            TerminalInputKind::Navigation | TerminalInputKind::ControlOrPaste => {
                popup.disarm_and_hide();
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
            }
        }

        let needs_notify =
            (was_visible && !popup.visible) || std::mem::take(&mut popup.needs_hide_notify);
        if needs_notify {
            vec![HostAction::NotifyPluginUi]
        } else {
            Vec::new()
        }
    }

    fn record_history_dedup(&self, session_id: SessionId, line: &str) {
        if line.starts_with(' ') || line.trim().is_empty() {
            return;
        }
        {
            let mut popup = self.popup.lock();
            if popup
                .last_recorded_line
                .as_ref()
                .is_some_and(|(sid, prev)| *sid == session_id && prev == line)
            {
                return;
            }
            popup.last_recorded_line = Some((session_id, line.to_string()));
        }
        self.shared.engine.history().write().record(line);
    }

    /// Synchronizes popup suggestions against the current [`ActiveCursorContext`].
    ///
    /// Automatically hides when `in_alt_screen == true`, when the terminal is not waiting at a
    /// verified prompt, when the prompt line is empty, when the user has not recently typed, or
    /// when the plugin is disabled.
    fn sync_popup_for_cursor(&self, cursor: Option<&ActiveCursorContext>, force_manual: bool) {
        let config = self.shared.config.read().clone();
        let mut popup = self.popup.lock();

        let Some(cur) = cursor else {
            popup.disarm_and_hide();
            return;
        };

        // Never appear inside alternate-screen TUIs, non-prompt states (running commands, [Y/n],
        // password prompts, REPLs, hidden cursor, scrollback), or when disabled.
        if !config.enabled || cur.in_alt_screen || !cur.is_prompt_ready {
            popup.disarm_and_hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_line.clear();
            popup.last_pane = Some(cur.pane_id);
            popup.last_session = Some(cur.session_id);
            return;
        }

        if cur.line_before_cursor.trim().is_empty() {
            popup.hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_line.clear();
            popup.last_pane = Some(cur.pane_id);
            popup.last_session = Some(cur.session_id);
            return;
        }

        let pane_changed = popup.last_pane != Some(cur.pane_id);
        let line_changed = popup.last_line != cur.line_before_cursor || pane_changed;

        if force_manual {
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.manual_triggered = true;
            popup.user_navigated = false;
        } else if popup.dismissed_line.as_deref() == Some(cur.line_before_cursor.as_str()) {
            // Reached the post-acceptance (or Esc-dismissed) line: keep popup hidden until further edits.
            popup.pending_accept_source = None;
            popup.last_line.clone_from(&cur.line_before_cursor);
            popup.last_pane = Some(cur.pane_id);
            popup.last_session = Some(cur.session_id);
            popup.hide();
            return;
        } else if popup.pending_accept_source.as_deref() == Some(cur.line_before_cursor.as_str())
            && !pane_changed
        {
            // PTY has not echoed the accepted completion bytes yet: keep popup suppressed.
            popup.hide();
            return;
        } else if line_changed {
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            if pane_changed {
                popup.disarm_and_hide();
            }
        }

        if !force_manual && !line_changed && popup.visible {
            return;
        }

        if !force_manual && !popup.manual_triggered {
            if !config.auto_trigger || !popup.typing_armed || popup.armed_pane != Some(cur.pane_id)
            {
                popup.hide();
                popup.last_line.clone_from(&cur.line_before_cursor);
                popup.last_pane = Some(cur.pane_id);
                popup.last_session = Some(cur.session_id);
                return;
            }
            if !popup.visible
                && popup
                    .armed_at
                    .is_none_or(|t| t.elapsed() > AUTO_TRIGGER_ARM_TTL)
            {
                popup.disarm_and_hide();
                popup.last_line.clone_from(&cur.line_before_cursor);
                popup.last_pane = Some(cur.pane_id);
                popup.last_session = Some(cur.session_id);
                return;
            }
        }

        let items = self.shared.engine.complete_with_options(
            &cur.line_before_cursor,
            cur.cwd.as_deref(),
            cur.is_local,
            &config,
            popup.manual_triggered || force_manual,
        );

        let was_visible = popup.visible;
        popup.last_line.clone_from(&cur.line_before_cursor);
        popup.last_pane = Some(cur.pane_id);
        popup.last_session = Some(cur.session_id);
        popup.selected = 0;
        popup.scroll_pending = true;
        popup.user_navigated = false;
        popup.visible = !items.is_empty();
        if !was_visible && popup.visible {
            popup.open_epoch = popup.open_epoch.wrapping_add(1);
        }
        popup.items = items;
    }

    /// Accepts the item at `idx` (or current selection) and emits `HostAction::SendSessionInput`.
    fn accept_item_at(
        &self,
        idx: Option<usize>,
        cursor: Option<&ActiveCursorContext>,
    ) -> Vec<HostAction> {
        let mut popup = self.popup.lock();
        if !popup.visible || popup.items.is_empty() {
            return Vec::new();
        }
        let target_idx = idx.unwrap_or(popup.selected).min(popup.items.len() - 1);
        let item = popup.items[target_idx].clone();
        let line = cursor.map_or_else(|| popup.last_line.clone(), |c| c.line_before_cursor.clone());
        let Some(session_id) = cursor.map(|c| c.session_id).or(popup.last_session) else {
            popup.disarm_and_hide();
            return Vec::new();
        };

        let bytes = compute_replacement_bytes(&line, &item);
        // Prevent immediately re-opening either before PTY echo (`pending_accept_source`) or once
        // the exact completed line arrives (`dismissed_line`, with DEL erasures applied).
        let completed_line_hint = apply_replacement_bytes(&line, &bytes);
        popup.pending_accept_source = Some(line.clone());
        popup.dismissed_line = Some(completed_line_hint);
        popup.last_line = line;
        popup.disarm_and_hide();

        if bytes.is_empty() {
            vec![HostAction::NotifyPluginUi]
        } else {
            vec![
                HostAction::SendSessionInput { session_id, bytes },
                HostAction::NotifyPluginUi,
            ]
        }
    }

    /// Pure keyboard handler usable from GPUI `handle_key_down` AND headless unit tests.
    pub fn process_keystroke(
        &self,
        keystroke: &Keystroke,
        cursor: Option<&ActiveCursorContext>,
        overlay_or_settings_open: bool,
    ) -> Option<Vec<HostAction>> {
        // Yield completely while modal overlays or Preferences drawer own keyboard focus.
        if overlay_or_settings_open {
            return None;
        }

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        // Manual trigger: Ctrl+Space
        if key == "space" && mods.control && !mods.alt && !mods.platform {
            self.sync_popup_for_cursor(cursor, true);
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Sync before checking visibility so fast typing right before Tab/Up/Down is always fresh.
        self.sync_popup_for_cursor(cursor, false);

        let is_visible = {
            let popup = self.popup.lock();
            popup.visible && !popup.items.is_empty()
        };

        if !is_visible {
            // Learn executed commands when the user presses Enter cleanly on a verified prompt.
            if key == "enter"
                && !mods.control
                && !mods.alt
                && !mods.platform
                && let Some(cur) = cursor
                && !cur.in_alt_screen
                && cur.is_prompt_ready
                && !cur.line_before_cursor.starts_with(' ')
                && !cur.line_before_cursor.trim().is_empty()
            {
                self.record_history_dedup(cur.session_id, &cur.line_before_cursor);
            }
            return None;
        }

        // Navigation & acceptance while popup is visible:
        let no_primary_mods = !mods.alt && !mods.platform && !mods.control;
        match key {
            "up" if no_primary_mods => {
                let mut popup = self.popup.lock();
                let len = popup.items.len();
                if len > 0 {
                    popup.selected = if popup.selected == 0 {
                        len - 1
                    } else {
                        popup.selected - 1
                    };
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "down" if no_primary_mods => {
                let mut popup = self.popup.lock();
                let len = popup.items.len();
                if len > 0 {
                    popup.selected = (popup.selected + 1) % len;
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "p" if mods.control && !mods.alt && !mods.platform => {
                let mut popup = self.popup.lock();
                let len = popup.items.len();
                if len > 0 {
                    popup.selected = if popup.selected == 0 {
                        len - 1
                    } else {
                        popup.selected - 1
                    };
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "n" if mods.control && !mods.alt && !mods.platform => {
                let mut popup = self.popup.lock();
                let len = popup.items.len();
                if len > 0 {
                    popup.selected = (popup.selected + 1) % len;
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "pageup" if no_primary_mods => {
                let mut popup = self.popup.lock();
                if !popup.items.is_empty() {
                    popup.selected = 0;
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "pagedown" if no_primary_mods => {
                let mut popup = self.popup.lock();
                if !popup.items.is_empty() {
                    popup.selected = popup.items.len() - 1;
                    popup.scroll_pending = true;
                    popup.user_navigated = true;
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "escape" if no_primary_mods => {
                let mut popup = self.popup.lock();
                let dismissed = cursor
                    .map_or_else(|| popup.last_line.clone(), |c| c.line_before_cursor.clone());
                popup.dismissed_line = Some(dismissed);
                popup.disarm_and_hide();
                Some(vec![HostAction::NotifyPluginUi])
            }
            "tab" if no_primary_mods && !mods.shift => Some(self.accept_item_at(None, cursor)),
            "enter" if no_primary_mods && !mods.shift => {
                let can_enter_accept = {
                    let popup = self.popup.lock();
                    popup.user_navigated || popup.manual_triggered
                };
                if can_enter_accept {
                    return Some(self.accept_item_at(None, cursor));
                }
                // Never hijack Enter on an auto-opened popup that the user didn't navigate:
                // dismiss the popup, record the executed command, and let Enter run normally.
                {
                    let mut popup = self.popup.lock();
                    popup.disarm_and_hide();
                    popup.needs_hide_notify = true;
                }
                if let Some(cur) = cursor
                    && !cur.in_alt_screen
                    && cur.is_prompt_ready
                    && !cur.line_before_cursor.starts_with(' ')
                    && !cur.line_before_cursor.trim().is_empty()
                {
                    self.record_history_dedup(cur.session_id, &cur.line_before_cursor);
                }
                None
            }
            _ => None,
        }
    }

    #[cfg(test)]
    fn is_popup_visible(&self) -> bool {
        self.popup.lock().visible
    }

    #[cfg(test)]
    fn selected_index(&self) -> usize {
        self.popup.lock().selected
    }

    #[cfg(test)]
    fn visible_items(&self) -> Vec<CompletionItem> {
        self.popup.lock().items.clone()
    }
}

impl UiPlugin for IntelliSenseUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        80
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let cfg = IntelliSenseConfig::from_toml(config);
        *self.shared.config.write() = cfg.clone();
        if cfg.enable_history {
            self.shared.ensure_history_loaded_async();
        }
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.popup.lock().disarm_and_hide();
        self.shared.engine.clear_path_cache();
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<IntelliSenseMsg>() else {
            return Vec::new();
        };
        match *action {
            IntelliSenseMsg::AcceptIndex(idx) => self.accept_item_at(Some(idx), None),
            IntelliSenseMsg::UpdateConfig(next) => {
                let clamped = next.clamped();
                let toml_val = clamped.to_toml_value();
                if clamped.enable_history {
                    self.shared.ensure_history_loaded_async();
                }
                *self.shared.config.write() = clamped;
                self.popup.lock().disarm_and_hide();
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config: toml_val,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            IntelliSenseMsg::ReloadHistory => {
                HistoryStore::spawn_background_load(Arc::clone(self.shared.engine.history()));
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::ClearHistory => {
                self.shared.engine.history().write().clear();
                self.popup.lock().disarm_and_hide();
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::TerminalInputActivity { pane_id, kind, .. } => {
                self.notify_input_activity(*pane_id, *kind)
            }
            HostEvent::CwdChanged { .. } => {
                self.shared.engine.clear_path_cache();
                Vec::new()
            }
            HostEvent::CommandBlockUpdated {
                session_id, marker, ..
            } => {
                match marker {
                    // When a shell command starts executing (OSC 133 C), learn the last typed prompt line.
                    Osc133Marker::CommandExecuted => {
                        let (was_visible, line) = {
                            let mut popup = self.popup.lock();
                            let was_visible = popup.visible;
                            let line = if popup.last_session == Some(*session_id) {
                                let line = popup.last_line.clone();
                                popup.disarm_and_hide();
                                popup.last_line.clear();
                                line
                            } else {
                                String::new()
                            };
                            (was_visible, line)
                        };
                        if !line.starts_with(' ') && !line.trim().is_empty() {
                            self.record_history_dedup(*session_id, &line);
                        }
                        if was_visible {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    Osc133Marker::PromptStart | Osc133Marker::CommandFinished { .. } => {
                        let was_visible = {
                            let mut popup = self.popup.lock();
                            if popup.last_session == Some(*session_id) {
                                let was_visible = popup.visible;
                                popup.disarm_and_hide();
                                was_visible
                            } else {
                                false
                            }
                        };
                        if was_visible {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    Osc133Marker::CommandStart => {}
                }
                Vec::new()
            }
            HostEvent::ActivePaneChanged(_)
            | HostEvent::ActiveTabChanged(_)
            | HostEvent::SessionClosed { .. } => {
                let was_visible = {
                    let mut popup = self.popup.lock();
                    let was_visible = popup.visible;
                    popup.disarm_and_hide();
                    was_visible
                };
                if was_visible {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TRIGGER => {
                self.sync_popup_for_cursor(view.active_cursor, true);
                vec![HostAction::NotifyPluginUi]
            }
            CMD_TOGGLE => {
                let next = {
                    let mut cfg = self.shared.config.write();
                    cfg.enabled = !cfg.enabled;
                    cfg.clone()
                };
                if !next.enabled {
                    self.popup.lock().disarm_and_hide();
                }
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config: next.to_toml_value(),
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_RELOAD_HISTORY => {
                HistoryStore::spawn_background_load(Arc::clone(self.shared.engine.history()));
                vec![HostAction::NotifyPluginUi]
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
        let blocked =
            view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some();
        self.process_keystroke(keystroke, view.active_cursor, blocked)
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if !ctx.is_focused
            || !view.window_focused
            || view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || f32::from(ctx.pane_bounds.size.width) < 40.0
            || f32::from(ctx.pane_bounds.size.height) < 40.0
        {
            return Vec::new();
        }

        let Some(active_cursor) = view.active_cursor else {
            return Vec::new();
        };
        if active_cursor.pane_id != ctx.pane_id {
            return Vec::new();
        }

        self.sync_popup_for_cursor(Some(active_cursor), false);

        let show_descriptions = self.shared.config.read().show_descriptions;
        let mut popup = self.popup.lock();
        if !popup.visible || popup.items.is_empty() {
            return Vec::new();
        }
        if popup.scroll_pending {
            popup.scroll_pending = false;
            if popup.selected == 0 {
                popup.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                popup.scroll_handle.scroll_to_item(0);
            } else {
                popup.scroll_handle.scroll_to_item(popup.selected);
            }
        }
        let enter_accepts = popup.user_navigated || popup.manual_triggered;

        vec![popup::render_completion_popup(
            &popup.items,
            popup.selected,
            popup.open_epoch,
            show_descriptions,
            enter_accepts,
            &popup.scroll_handle,
            ctx,
            view,
            sink,
        )]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_INTELLISENSE.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: pawsh_core::t("intellisense.settings.tab_label").into_owned(),
            icon_path: Some(IconName::Sparkles.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_INTELLISENSE {
            return None;
        }
        let config = self.shared.config.read().clone();
        let history_count = self.shared.engine.history().read().len();
        Some(settings_tab::render_intellisense_settings_tab(
            &config,
            history_count,
            view,
            sink,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::CompletionKind;
    use gpui::{Bounds, Modifiers, point, px, size};
    use pawsh_config::PluginsConfig;
    use pawsh_core::Locale;
    use pawsh_plugin_api::PluginHost;
    use std::path::PathBuf;

    fn make_keystroke(key: &str, control: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    fn make_cursor(
        pane_id: PaneId,
        session_id: SessionId,
        line: &str,
        in_alt_screen: bool,
    ) -> ActiveCursorContext {
        ActiveCursorContext {
            pane_id,
            session_id,
            pane_bounds: Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0))),
            cursor_rect: Bounds::new(point(px(48.0), px(36.0)), size(px(9.0), px(18.0))),
            line_before_cursor: line.to_string(),
            cwd: None,
            in_alt_screen,
            is_local: true,
            is_prompt_ready: !in_alt_screen,
        }
    }

    #[test]
    fn plugin_host_registers_translations_commands_hooks_and_purges_on_deactivate() {
        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin();
        let id = host.register(domain).unwrap();

        // EN and zh-CN translations live immediately after init
        assert_eq!(host.i18n().t("intellisense.plugin.name"), "IntelliSense");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("intellisense.plugin.name"), "智能补全");

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert!(host.is_active(&id));
        assert!(host.commands().get(&CommandId::from(CMD_TRIGGER)).is_some());
        assert!(host.hook_mask().is_active(HookFlags::ON_INTELLISENSE));
        assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_BLOCK));
        assert!(host.hook_mask().is_active(HookFlags::ON_CWD_CHANGED));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));

        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.commands().get(&CommandId::from(CMD_TRIGGER)).is_none());
        assert!(host.hook_mask().is_empty());
        assert_eq!(
            host.i18n().t("intellisense.plugin.name"),
            "intellisense.plugin.name"
        );
    }

    #[test]
    fn alt_screen_and_empty_line_always_suppress_popup() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // Alt-screen suppresses both auto and manual Ctrl+Space triggers
        let alt_cur = make_cursor(pane, sess, "git st", true);
        let _ = ui.process_keystroke(&make_keystroke("space", true), Some(&alt_cur), false);
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&alt_cur), false)
                .is_none()
        );

        // Empty prompt suppresses popup
        let empty_cur = make_cursor(pane, sess, "   ", false);
        ui.sync_popup_for_cursor(Some(&empty_cur), true);
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn keyboard_navigation_accept_dismiss_and_manual_trigger_work_end_to_end() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();
        let cur = make_cursor(pane, sess, "git ch", false);

        // Auto-sync populates `checkout` / `cherry-pick` once typing intent is armed
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let items = ui.visible_items();
        assert!(items.len() >= 2);
        assert_eq!(items[0].label, "checkout");
        assert_eq!(ui.selected_index(), 0);

        // Down moves to index 1; Up wraps back to index 0
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), 1);
        assert!(
            ui.process_keystroke(&make_keystroke("up", false), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), 0);

        // Escape dismisses and stays dismissed for the same line
        assert!(
            ui.process_keystroke(&make_keystroke("escape", false), Some(&cur), false)
                .is_some()
        );
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_none()
        );

        // Ctrl+Space re-opens manually on the same line
        assert!(
            ui.process_keystroke(&make_keystroke("space", true), Some(&cur), false)
                .is_some()
        );
        assert!(ui.is_popup_visible());

        // Tab accepts `checkout` emitting ONLY the remaining suffix `eckout `
        let actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur), false)
            .expect("tab must be intercepted when popup is visible");
        assert!(!ui.is_popup_visible());
        let sent = actions.iter().find_map(|a| match a {
            HostAction::SendSessionInput { session_id, bytes } => {
                Some((*session_id, bytes.clone()))
            }
            _ => None,
        });
        assert_eq!(sent, Some((sess, b"eckout ".to_vec())));
    }

    #[test]
    fn config_roundtrips_through_toml_and_clamps_bounds() {
        let raw: toml::Value = toml::from_str(
            r"
            enabled = true
            auto_trigger = false
            max_visible_items = 99
            enable_paths = false
            min_prefix_chars = 0
            ",
        )
        .unwrap();
        let cfg = IntelliSenseConfig::from_toml(Some(&raw));
        assert!(cfg.enabled);
        assert!(!cfg.auto_trigger);
        assert_eq!(cfg.max_visible_items, IntelliSenseConfig::MAX_VISIBLE_ITEMS);
        assert!(!cfg.enable_paths);
        assert_eq!(cfg.min_prefix_chars, 1);

        let rt = IntelliSenseConfig::from_toml(Some(&cfg.to_toml_value()));
        assert_eq!(rt, cfg);
    }

    #[test]
    fn accepting_prefix_or_fuzzy_completion_does_not_reopen_before_or_after_pty_echo() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. Exact prefix acceptance (`git ch` -> `git checkout `)
        let cur_before = make_cursor(pane, sess, "git ch", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur_before), false);
        assert!(ui.is_popup_visible());
        let actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur_before), false)
            .expect("tab accepts prefix suggestion");
        assert!(!ui.is_popup_visible());
        assert!(actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));

        // Re-sync BEFORE PTY echoes: still on `git ch` -> MUST stay hidden!
        ui.sync_popup_for_cursor(Some(&cur_before), false);
        assert!(!ui.is_popup_visible());

        // Re-sync AFTER PTY echoes `git checkout ` -> MUST stay hidden!
        let cur_after = make_cursor(pane, sess, "git checkout ", false);
        ui.sync_popup_for_cursor(Some(&cur_after), false);
        assert!(!ui.is_popup_visible());

        // Further typing (`git checkout -`) -> re-opens cleanly for flags!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        let cur_next = make_cursor(pane, sess, "git checkout -", false);
        ui.sync_popup_for_cursor(Some(&cur_next), false);
        assert!(ui.is_popup_visible());

        // 2. Fuzzy acceptance emitting 0x7f DEL bytes (`git cko` -> `\x7f\x7fheckout `)
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        let cur_fuzzy = make_cursor(pane, sess, "git cko", false);
        ui.sync_popup_for_cursor(Some(&cur_fuzzy), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.visible_items()[0].label, "checkout");
        let fuzzy_actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur_fuzzy), false)
            .expect("tab accepts fuzzy suggestion");
        assert!(!ui.is_popup_visible());
        let sent_bytes = fuzzy_actions
            .iter()
            .find_map(|a| match a {
                HostAction::SendSessionInput { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .expect("SendSessionInput bytes");
        assert!(sent_bytes.starts_with(&[0x7f, 0x7f]));
        assert_eq!(
            apply_replacement_bytes("git cko", &sent_bytes),
            "git checkout "
        );

        // Once PTY echoes the resolved `git checkout ` line -> MUST stay hidden!
        ui.sync_popup_for_cursor(Some(&cur_after), false);
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn spontaneous_output_navigation_paste_and_non_prompt_never_popup() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. Spontaneous PTY output without typing intent never opens popup.
        let cur = make_cursor(pane, sess, "git ch", false);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(!ui.is_popup_visible());

        // 2. Up-arrow shell history recall disarms and keeps popup closed.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let actions = ui.notify_input_activity(pane, TerminalInputKind::Navigation);
        assert!(!actions.is_empty());
        assert!(!ui.is_popup_visible());
        let recalled = make_cursor(pane, sess, "git st", false);
        ui.sync_popup_for_cursor(Some(&recalled), false);
        assert!(!ui.is_popup_visible());

        // 3. Paste (ControlOrPaste) disarms and hides popup.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let _ = ui.notify_input_activity(pane, TerminalInputKind::ControlOrPaste);
        assert!(!ui.is_popup_visible());
        ui.sync_popup_for_cursor(Some(&recalled), false);
        assert!(!ui.is_popup_visible());

        // 4. Non-prompt (`is_prompt_ready = false`, e.g. `Do you want to continue? [Y/n] `)
        //    suppresses BOTH auto and manual triggers.
        let mut yn_cur = make_cursor(pane, sess, "Do you want to continue? [Y/n] ", false);
        yn_cur.is_prompt_ready = false;
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&yn_cur), false);
        assert!(!ui.is_popup_visible());
        ui.sync_popup_for_cursor(Some(&yn_cur), true);
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn remote_session_never_suggests_local_paths() {
        let uniq = format!(
            "pawsh_remote_path_suppress_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("pawsh.exe"), b"bin").unwrap();
        std::fs::write(root.join("LICENSE"), b"mit").unwrap();

        let engine = IntelliSenseEngine::default();
        let cfg = IntelliSenseConfig::default();

        // Local session with known CWD suggests paths.
        let local_items = engine.complete_with_options("cd ", root.to_str(), true, &cfg, false);
        assert!(!local_items.iter().any(|i| i.kind == CompletionKind::Path)); // dirs_only!
        let local_cat = engine.complete_with_options("cat ", root.to_str(), true, &cfg, false);
        assert!(local_cat.iter().any(|i| i.label == "pawsh.exe"));

        // Remote SSH session (`is_local = false`) NEVER suggests local filesystem paths.
        let remote_cat = engine.complete_with_options("cat ", root.to_str(), false, &cfg, false);
        assert!(!remote_cat.iter().any(|i| i.kind == CompletionKind::Path));
        let remote_slash = engine.complete_with_options("cat ./", root.to_str(), false, &cfg, true);
        assert!(!remote_slash.iter().any(|i| i.kind == CompletionKind::Path));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enter_never_hijacks_unnavigated_auto_popup_but_accepts_after_nav_or_manual() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();
        let cur = make_cursor(pane, sess, "git ch", false);

        // 1. Auto-open + Enter without navigation -> dismisses & returns None (passes through).
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());

        // 2. Auto-open + Down + Enter -> accepts selected item 1!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_some()
        );
        let expected_label = ui.visible_items()[1].insert_text.clone();
        let nav_actions = ui
            .process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
            .expect("Enter must accept after explicit Down navigation");
        assert!(!ui.is_popup_visible());
        assert!(nav_actions.iter().any(|a| match a {
            HostAction::SendSessionInput { bytes, .. } => {
                apply_replacement_bytes("git ch", bytes).trim() == format!("git {expected_label}")
            }
            _ => false,
        }));

        // 3. Auto-open + Tab -> always accepts item 0!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let tab_actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur), false)
            .expect("Tab always accepts");
        assert!(tab_actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));

        // 4. Manual Ctrl+Space + Enter -> accepts item 0!
        let _ = ui.process_keystroke(&make_keystroke("space", true), Some(&cur), false);
        assert!(ui.is_popup_visible());
        let manual_actions = ui
            .process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
            .expect("Enter must accept after manual Ctrl+Space");
        assert!(manual_actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));
    }

    #[test]
    fn whoami_with_nix_store_history_produces_no_scattered_noise() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record(
                "ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-mihomo-manager-cli",
            );
            g.record("cat /nix/store/b2d42gh84zz1zhf6wgwj5s32p6sj2pjk-home-manager-generation/bin");
            g.record("free -h; swapon --show; cat /proc/meminfo | grep -iE \"Comm\"");
            g.record("/nix/store/9kh1shla0ggiclqf9fcrzlpwl9d6m9yh-mihomo-manager-cli status");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();
        assert_eq!(
            engine.complete_with_options("whoami", None, true, &cfg, false),
            []
        );
        assert_eq!(
            engine.complete_with_options("whoami", None, true, &cfg, true),
            []
        );
    }
}
