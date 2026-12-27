//! Multi-Window Command Broadcast plugin (`pawsh.broadcast`) for Pawsh.
//!
//! Discovers open terminal panes across tabs and multiple windows via [`WorkspaceHub`]
//! (falling back to single-window `WorkspaceRenderView::all_sessions`), presents a dedicated
//! bottom Broadcast Bar with multi-select target chips, unified command input + history,
//! production safety confirmation guard, and per-pane `"BROADCAST"` indicator overlays.

pub mod bar;
pub mod i18n;
pub mod state;

pub use state::{
    BroadcastConfig, BroadcastMessage, BroadcastState, collect_targets, is_prod_env_tag,
    resolve_workspace_hub,
};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use parking_lot::{Mutex, RwLock};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    BroadcastTargetInfo, CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    PawshPlugin, PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, TerminalBarDock,
    TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::TextEditOutcome;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{HostActionSink, IconName, PaneOverlayContext, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.broadcast";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
pub const CMD_TOGGLE_BROADCAST: &str = "broadcast.toggle";
pub const CMD_SELECT_ALL: &str = "broadcast.select_all";
pub const CMD_SELECT_WINDOW: &str = "broadcast.select_window";
pub const CMD_CLEAR_TARGETS: &str = "broadcast.clear_targets";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::TERMINAL_BAR_UI
    .union(PluginCapabilities::PANE_OVERLAY_UI)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SERVICES)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.broadcast`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(BroadcastState::default()));
    (
        Box::new(BroadcastPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(BroadcastUiPlugin {
            shared,
            bar_presence: Arc::new(Mutex::new(PresenceController::new(
                false,
                &MotionPolicy::instant(),
            ))),
        }),
    )
}

/// Zero-UI lifecycle plugin registering `en`/`zh-CN` translations, commands, keybindings, and hooks.
pub struct BroadcastPlugin {
    shared: Arc<RwLock<BroadcastState>>,
}

impl PawshPlugin for BroadcastPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Broadcast",
            version: env!("CARGO_PKG_VERSION"),
            description: "Multi-select terminal panes across tabs and windows and broadcast commands from a single input bar.",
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
        self.shared.write().activate_with(ctx.raw_config());
        ctx.subscribe_hooks(
            HookFlags::ON_LOCALE_CHANGED
                | HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_ACTIVE_PANE_CHANGED,
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_BROADCAST, PLUGIN_ID, "Toggle Broadcast Mode")
                .with_description("Open or close the multi-window command broadcast bar")
                .with_category("Terminal")
                .with_icon(IconName::Radio.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-b", "ctrl-alt-b"))
                .with_shortcut_hints("⌘⇧B", "Ctrl+Alt+B"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_SELECT_ALL, PLUGIN_ID, "Broadcast: Select All Terminals")
                .with_description(
                    "Select every open terminal pane across all windows as broadcast targets",
                )
                .with_category("Terminal")
                .with_icon(IconName::Radio.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_SELECT_WINDOW,
                PLUGIN_ID,
                "Broadcast: Select Current Window Terminals",
            )
            .with_description("Select all terminal panes in the current window for broadcasting")
            .with_category("Terminal")
            .with_icon(IconName::CheckSquare.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_CLEAR_TARGETS,
                PLUGIN_ID,
                "Broadcast: Clear Selected Targets",
            )
            .with_description("Deselect all broadcast targets")
            .with_category("Terminal")
            .with_icon(IconName::Close.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = BroadcastConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::ActivePaneChanged(_)
            | HostEvent::ActiveTabChanged(_)
            | HostEvent::SessionOpened { .. } => {
                let mut guard = self.shared.write();
                let cleared = if guard.input_focused {
                    guard.input_focused = false;
                    true
                } else {
                    false
                };
                if cleared || matches!(event, HostEvent::SessionOpened { .. }) {
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => {
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.broadcast`.
pub struct BroadcastUiPlugin {
    shared: Arc<RwLock<BroadcastState>>,
    bar_presence: Arc<Mutex<PresenceController>>,
}

impl BroadcastUiPlugin {
    pub fn with_shared(shared: Arc<RwLock<BroadcastState>>) -> Self {
        Self {
            shared,
            bar_presence: Arc::new(Mutex::new(PresenceController::new(
                false,
                &MotionPolicy::instant(),
            ))),
        }
    }
    /// Pure message handler usable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: BroadcastMessage) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        match msg {
            BroadcastMessage::ToggleMode => {
                if guard.broadcast_open {
                    guard.close_bar();
                } else {
                    guard.broadcast_open = true;
                    guard.input_focused = true;
                    guard.prod_confirmed = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::CloseMode => {
                guard.close_bar();
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::FocusInput => {
                guard.input_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::SetSelection { anchor, cursor } => {
                guard.input_focused = true;
                guard.set_input_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::ToggleTarget(session_id) => {
                guard.toggle_target(session_id);
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::SelectAll(ids)
            | BroadcastMessage::SelectCurrentWindow(ids)
            | BroadcastMessage::SelectNonProd(ids) => {
                guard.set_targets(ids);
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::ClearTargets => {
                guard.selected_sessions.clear();
                guard.prod_confirmed = false;
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::ToggleProdConfirmed => {
                guard.prod_confirmed = !guard.prod_confirmed;
                vec![HostAction::NotifyPluginUi]
            }
            BroadcastMessage::SendCurrentInput { targets, append_cr } => {
                guard.dispatch_current_input(&targets, append_cr)
            }
            BroadcastMessage::SendRawBytes { targets, bytes } => {
                guard.dispatch_raw_bytes(&targets, bytes)
            }
            BroadcastMessage::ClearInput => {
                guard.clear_input();
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Pure keyboard handler callable without a live GPUI window.
    pub fn process_key_down(
        &self,
        keystroke: &Keystroke,
        targets: &[BroadcastTargetInfo],
    ) -> Option<Vec<HostAction>> {
        let mut guard = self.shared.write();
        if !guard.broadcast_open || !guard.input_focused {
            return None;
        }

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            guard.input_focused = false;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "enter" {
            let append_cr = !mods.shift;
            return Some(guard.dispatch_current_input(targets, append_cr));
        }

        if key == "up" {
            if guard.history_prev() {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        if key == "down" {
            if guard.history_next() {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        if key == "left" {
            let word_mod = if cfg!(target_os = "macos") {
                mods.alt && !mods.platform && !mods.control
            } else {
                mods.control && !mods.platform && !mods.alt
            };
            guard.input_edit.move_left(mods.shift, word_mod);
            guard.sync_input_mirrors();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "right" {
            let word_mod = if cfg!(target_os = "macos") {
                mods.alt && !mods.platform && !mods.control
            } else {
                mods.control && !mods.platform && !mods.alt
            };
            guard.input_edit.move_right(mods.shift, word_mod);
            guard.sync_input_mirrors();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "home" {
            guard.input_edit.move_home(mods.shift);
            guard.sync_input_mirrors();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "end" || (key == "e" && mods.control && !mods.platform) {
            guard.input_edit.move_end(mods.shift);
            guard.sync_input_mirrors();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let primary = if cfg!(target_os = "macos") {
            mods.platform && !mods.control && !mods.alt
        } else {
            mods.control && !mods.platform && !mods.alt
        };
        if primary && !mods.shift && key == "a" {
            guard.select_all_input();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        #[cfg(target_os = "macos")]
        if key == "a" && mods.control && !mods.platform {
            guard.input_edit.move_home(mods.shift);
            guard.sync_input_mirrors();
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "u" && mods.control && !mods.platform {
            if guard.clear_input() {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        if key == "backspace" && (mods.platform || mods.control) {
            let changed = if mods.platform {
                guard.delete_to_line_start()
            } else {
                guard.delete_word_backward()
            };
            if changed {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        if key == "backspace" {
            if guard.backspace() {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        if key == "delete" {
            let changed = if mods.control || mods.alt {
                guard.delete_word_forward()
            } else {
                guard.delete_forward()
            };
            if changed {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        // Ctrl+C while input is empty sends raw SIGINT (\x03) to broadcast targets
        if key == "c" && mods.control && !mods.platform && guard.input_edit.is_empty() {
            return Some(guard.dispatch_raw_bytes(targets, vec![0x03]));
        }

        // Let global shortcuts (Cmd/Ctrl+V paste, Cmd+Shift+B toggle, etc.) pass through
        if mods.platform || mods.control {
            return None;
        }

        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        if let Some(text) = text_to_insert {
            guard.insert_str(text);
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        None
    }

    /// Pure clipboard paste handler callable without a live GPUI window.
    pub fn process_paste(&self, text: &str) -> Option<Vec<HostAction>> {
        let mut guard = self.shared.write();
        if !guard.broadcast_open || !guard.input_focused {
            return None;
        }
        let cleaned = text.replace(['\r', '\n'], " ");
        if cleaned.is_empty() {
            return Some(Vec::new());
        }
        guard.insert_str(&cleaned);
        Some(vec![HostAction::NotifyPluginUi])
    }

    /// Pure text input handler for keyboard typing and IME commits.
    pub fn process_text_input(&self, text: &str) -> Option<Vec<HostAction>> {
        let mut guard = self.shared.write();
        if !guard.broadcast_open || !guard.input_focused {
            return None;
        }
        let mut cleaned = String::with_capacity(text.len());
        for ch in text.chars() {
            if matches!(ch, '\r' | '\n' | '\t') {
                cleaned.push(' ');
            } else if !ch.is_control() {
                cleaned.push(ch);
            }
        }
        if cleaned.is_empty() {
            return Some(Vec::new());
        }
        guard.insert_str(&cleaned);
        Some(vec![HostAction::NotifyPluginUi])
    }
}

impl UiPlugin for BroadcastUiPlugin {
    fn id(&self) -> PluginId {
        ACTIONS.id()
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        50
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
            | HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let guard = self.shared.read();
        guard.broadcast_open && guard.input_focused
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        if !guard.active {
            guard.activate_with(config);
        }
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.bar_presence.lock().set_immediate(false);
        self.shared.write().deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::ActivePaneChanged(_)
            | HostEvent::ActiveTabChanged(_)
            | HostEvent::SessionOpened { .. } => {
                let mut guard = self.shared.write();
                let cleared = if guard.input_focused {
                    guard.input_focused = false;
                    true
                } else {
                    false
                };
                if cleared || matches!(event, HostEvent::SessionOpened { .. }) {
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => {
                vec![HostAction::NotifyPluginUi]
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
        let targets = collect_targets(view);
        let mut guard = self.shared.write();
        match command_id.as_str() {
            CMD_TOGGLE_BROADCAST => {
                if guard.broadcast_open {
                    guard.close_bar();
                } else {
                    guard.open_bar(&targets, view.window_id);
                }
                vec![HostAction::NotifyPluginUi]
            }
            CMD_SELECT_ALL => {
                guard.broadcast_open = true;
                guard.set_targets(targets.iter().map(|t| t.session_id));
                vec![HostAction::NotifyPluginUi]
            }
            CMD_SELECT_WINDOW => {
                guard.broadcast_open = true;
                let ids: Vec<_> = targets
                    .iter()
                    .filter(|t| t.window_id == view.window_id)
                    .map(|t| t.session_id)
                    .collect();
                guard.set_targets(ids);
                vec![HostAction::NotifyPluginUi]
            }
            CMD_CLEAR_TARGETS => {
                guard.selected_sessions.clear();
                guard.prod_confirmed = false;
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<BroadcastMessage>() else {
            return Vec::new();
        };
        self.process_message(*action)
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let targets = collect_targets(view);
        {
            let mut guard = self.shared.write();
            if !guard.broadcast_open || !guard.input_focused {
                return None;
            }
            // Preserve empty-buffer Ctrl+C sending raw SIGINT (\x03) to broadcast targets.
            if keystroke.key == "c"
                && keystroke.modifiers.control
                && !keystroke.modifiers.platform
                && !keystroke.modifiers.shift
                && guard.input_edit.is_empty()
            {
                return Some(guard.dispatch_raw_bytes(&targets, vec![0x03]));
            }
            match guard.input_edit.handle_keystroke(keystroke, cx, false) {
                TextEditOutcome::TextChanged => {
                    guard.sync_input_mirrors();
                    guard.history_index = None;
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::SelectionChanged => {
                    guard.sync_input_mirrors();
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
        }
        self.process_key_down(keystroke, &targets)
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let guard = self.shared.read();
        if !guard.broadcast_open || !guard.input_focused {
            return None;
        }
        Some(guard.input_edit.copy_text(false).unwrap_or_default())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        self.process_paste(text)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        self.process_text_input(text)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.broadcast.toggle".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: i18n::BroadcastKey::TitlebarLabel.key().to_string(),
            icon_path: Some(IconName::Radio.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        vec![bar::render_titlebar_toggle(&guard, view, sink)]
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if dock != TerminalBarDock::Bottom {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        bar::render_broadcast_bar_with_presence(&guard, &self.bar_presence, view, sink)
            .into_iter()
            .collect()
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        let guard = self.shared.read();
        if !guard.active || !guard.broadcast_open {
            return Vec::new();
        }
        bar::render_pane_broadcast_overlay(&guard, ctx, view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;
    use parking_lot::Mutex;
    use pawsh_core::{Locale, PaneId, SessionId, TabId, WindowId};
    use pawsh_plugin_api::{PluginHost, ServiceRegistry, WorkspaceHub};
    use std::collections::HashSet;
    use std::path::PathBuf;

    struct MockWorkspaceHub {
        targets: Vec<BroadcastTargetInfo>,
        sent: Mutex<Vec<(Vec<SessionId>, Vec<u8>)>>,
    }

    impl WorkspaceHub for MockWorkspaceHub {
        fn list_targets(&self) -> Vec<BroadcastTargetInfo> {
            self.targets.clone()
        }

        fn send_bytes(&self, session_ids: &[SessionId], bytes: &[u8]) -> usize {
            self.sent
                .lock()
                .push((session_ids.to_vec(), bytes.to_vec()));
            session_ids.len()
        }
    }

    fn sample_target(win: WindowId, label: &str, env_tag: Option<&str>) -> BroadcastTargetInfo {
        BroadcastTargetInfo {
            window_id: win,
            window_title: format!("Win-{}", win.as_u64() % 100),
            tab_id: TabId::new(),
            tab_title: label.to_string(),
            pane_id: PaneId::new(),
            session_id: SessionId::new(),
            label: label.to_string(),
            transport_id: "ssh".to_string(),
            env_tag: env_tag.map(str::to_string),
            connected: true,
        }
    }

    fn keystroke(key: &str, ch: Option<&str>, mods: Modifiers) -> Keystroke {
        Keystroke {
            modifiers: mods,
            key: key.to_string(),
            key_char: ch.map(str::to_string),
        }
    }

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        let en_entries = i18n::BUNDLE_EN.collect_entries();
        let zh_entries = i18n::BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(en_keys.len(), en_entries.len());
        assert_eq!(zh_keys.len(), zh_entries.len());
        assert_eq!(en_keys, zh_keys);
        for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
            assert_ne!(v.trim(), "");
        }
        let cmd_en_entries = i18n::CMD_BUNDLE_EN.collect_entries();
        let cmd_zh_entries = i18n::CMD_BUNDLE_ZH_CN.collect_entries();
        let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(cmd_en, cmd_zh);
    }

    #[test]
    fn mock_workspace_hub_discovers_multi_window_targets_and_enforces_prod_guard() {
        let win_a = WindowId::new();
        let win_b = WindowId::new();
        let t_dev = sample_target(win_a, "dev-api-1", Some("dev"));
        let t_prod = sample_target(win_b, "prod-db-1", Some("prod"));

        let hub: Arc<dyn WorkspaceHub> = Arc::new(MockWorkspaceHub {
            targets: vec![t_dev.clone(), t_prod.clone()],
            sent: Mutex::new(Vec::new()),
        });
        let services = ServiceRegistry::new();
        services.register_core::<Arc<dyn WorkspaceHub>>(Arc::new(Arc::clone(&hub)));

        let resolved = resolve_workspace_hub(&services).expect("resolve WorkspaceHub");
        let targets = resolved.list_targets();
        assert_eq!(targets.len(), 2);

        let shared = Arc::new(RwLock::new(BroadcastState::default()));
        let ui = BroadcastUiPlugin::with_shared(Arc::clone(&shared));
        shared.write().activate_with(None);
        shared.write().open_bar(&targets, win_a);

        // Auto-select picked current window (win_a -> t_dev only)
        assert_eq!(
            shared.read().active_selected_ids(&targets),
            vec![t_dev.session_id]
        );
        assert!(!shared.read().is_blocked_by_prod_guard(&targets));

        // Typing "uptime" + Enter broadcasts to t_dev immediately
        ui.process_paste("uptime");
        let actions = ui
            .process_key_down(&keystroke("enter", None, Modifiers::none()), &targets)
            .expect("enter consumed");
        match &actions[0] {
            HostAction::SendBroadcastInput { session_ids, bytes } => {
                assert_eq!(session_ids, &vec![t_dev.session_id]);
                assert_eq!(bytes, b"uptime\r");
                assert_eq!(resolved.send_bytes(session_ids, bytes), 1);
            }
            other => panic!("expected SendBroadcastInput, got {other:?}"),
        }

        // Now select BOTH dev (win_a) and prod (win_b) across windows
        ui.process_message(BroadcastMessage::SelectAll(vec![
            t_dev.session_id,
            t_prod.session_id,
        ]));
        assert_eq!(shared.read().selected_prod_count(&targets), 1);
        assert!(shared.read().is_blocked_by_prod_guard(&targets));

        // Sending while prod unconfirmed MUST be blocked!
        ui.process_paste("rm -rf /tmp/cache");
        let blocked = ui
            .process_key_down(&keystroke("enter", None, Modifiers::none()), &targets)
            .unwrap();
        assert!(
            !blocked
                .iter()
                .any(|a| matches!(a, HostAction::SendBroadcastInput { .. }))
        );
        // Input buffer preserved so operator doesn't lose command
        assert_eq!(shared.read().input_buffer, "rm -rf /tmp/cache");

        // Arm production confirmation -> sending succeeds across both windows!
        ui.process_message(BroadcastMessage::ToggleProdConfirmed);
        assert!(!shared.read().is_blocked_by_prod_guard(&targets));
        let sent = ui
            .process_key_down(&keystroke("enter", None, Modifiers::none()), &targets)
            .unwrap();
        match &sent[0] {
            HostAction::SendBroadcastInput { session_ids, bytes } => {
                assert_eq!(session_ids, &vec![t_dev.session_id, t_prod.session_id]);
                assert_eq!(bytes, b"rm -rf /tmp/cache\r");
            }
            other => panic!("expected SendBroadcastInput, got {other:?}"),
        }

        // Up arrow recalls command history
        ui.process_key_down(&keystroke("up", None, Modifiers::none()), &targets);
        assert_eq!(shared.read().input_buffer, "rm -rf /tmp/cache");
        ui.process_key_down(&keystroke("up", None, Modifiers::none()), &targets);
        assert_eq!(shared.read().input_buffer, "uptime");
        ui.process_key_down(&keystroke("down", None, Modifiers::none()), &targets);
        assert_eq!(shared.read().input_buffer, "rm -rf /tmp/cache");
    }

    #[test]
    fn utf8_cursor_editing_and_shift_enter_raw_send_work_cleanly() {
        let win = WindowId::new();
        let target = sample_target(win, "local", None);
        let targets = vec![target];
        let shared = Arc::new(RwLock::new(BroadcastState::default()));
        let ui = BroadcastUiPlugin::with_shared(Arc::clone(&shared));
        shared.write().activate_with(None);
        shared.write().open_bar(&targets, win);

        ui.process_paste("echo 你好");
        ui.process_key_down(&keystroke("left", None, Modifiers::none()), &targets);
        ui.process_key_down(&keystroke("a", Some("!"), Modifiers::none()), &targets);
        assert_eq!(shared.read().input_buffer, "echo 你!好");
        ui.process_key_down(&keystroke("backspace", None, Modifiers::none()), &targets);
        assert_eq!(shared.read().input_buffer, "echo 你好");

        // Shift+Enter sends without trailing '\r'
        let actions = ui
            .process_key_down(&keystroke("enter", None, Modifiers::shift()), &targets)
            .unwrap();
        match &actions[0] {
            HostAction::SendBroadcastInput { bytes, .. } => {
                assert_eq!(bytes, "echo 你好".as_bytes());
            }
            other => panic!("expected SendBroadcastInput, got {other:?}"),
        }

        // Ctrl+C on empty input broadcasts SIGINT (\x03)
        let sigint = ui
            .process_key_down(&keystroke("c", None, Modifiers::control()), &targets)
            .unwrap();
        match &sigint[0] {
            HostAction::SendBroadcastInput { bytes, .. } => {
                assert_eq!(bytes, &vec![0x03]);
            }
            other => panic!("expected SIGINT SendBroadcastInput, got {other:?}"),
        }
    }

    #[test]
    fn lifecycle_registers_commands_hooks_translations_and_cleans_closed_sessions() {
        let shared = Arc::new(RwLock::new(BroadcastState::default()));
        let domain = BroadcastPlugin {
            shared: Arc::clone(&shared),
        };
        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).unwrap();

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        let cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_BROADCAST))
            .expect("broadcast.toggle registered");
        assert_eq!(cmd.keybindings.len(), 1);
        assert_eq!(cmd.keybindings[0].macos, Some("cmd-shift-b"));
        assert_eq!(cmd.keybindings[0].other, Some("ctrl-alt-b"));
        assert_eq!(cmd.shortcut_hint_other.as_deref(), Some("Ctrl+Alt+B"));
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));
        assert!(
            host.hook_mask()
                .is_active(HookFlags::ON_ACTIVE_PANE_CHANGED)
        );

        assert_eq!(host.i18n().t("broadcast.bar.badge"), "BROADCAST");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("broadcast.bar.badge"), "广播");

        // Focusing a terminal pane blurs broadcast input so keystrokes return to the terminal.
        shared.write().broadcast_open = true;
        shared.write().input_focused = true;
        let emitted = host.dispatch_host_event(&HostEvent::ActivePaneChanged(PaneId::new()));
        assert!(!shared.read().input_focused);
        assert!(
            emitted
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        let sid = SessionId::new();
        shared.write().selected_sessions.insert(sid);
        host.dispatch_host_event(&HostEvent::SessionClosed { session_id: sid });
        assert!(!shared.read().selected_sessions.contains(&sid));

        host.deactivate_plugin(&id).unwrap();
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.commands().all(), []);
    }

    #[test]
    fn broadcast_input_selection_copy_paste_and_ime_work() {
        let shared = Arc::new(RwLock::new(BroadcastState::default()));
        let ui = BroadcastUiPlugin::with_shared(Arc::clone(&shared));
        let win = WindowId::new();
        let target = sample_target(win, "dev-1", Some("dev"));
        let targets = vec![target];

        shared.write().activate_with(None);
        shared.write().open_bar(&targets, win);
        shared.write().input_focused = true;

        assert!(ui.process_text_input("echo hello").is_some());
        assert_eq!(shared.read().input_buffer, "echo hello");

        // Select "hello" and verify copy_text + replace via paste
        ui.process_message(BroadcastMessage::SetSelection {
            anchor: Some(5),
            cursor: 10,
        });
        assert_eq!(
            shared.read().input_edit.copy_text(false).as_deref(),
            Some("hello")
        );
        assert!(ui.process_paste("world").is_some());
        assert_eq!(shared.read().input_buffer, "echo world");

        // Select all via Cmd+A (macOS) / Ctrl+A (Windows/Linux) and replace with CJK IME commit
        let primary_mod = if cfg!(target_os = "macos") {
            Modifiers::command()
        } else {
            Modifiers::control()
        };
        assert!(
            ui.process_key_down(&keystroke("a", None, primary_mod), &targets)
                .is_some()
        );
        assert_eq!(
            shared.read().input_edit.copy_text(false).as_deref(),
            Some("echo world")
        );
        assert!(ui.process_text_input("测试广播").is_some());
        assert_eq!(shared.read().input_buffer, "测试广播");
        assert_eq!(shared.read().cursor_byte, "测试广播".len());
    }
}
