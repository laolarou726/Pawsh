//! Core GPUI actions, dynamic plugin keybinding synchronization, Core command palette
//! registration, and the unified deferred [`HostAction`] / [`CoreTerminalAction`] dispatcher.

use crate::core_settings::{CoreTerminalAction, TAB_PLUGINS, TAB_TERMINAL};
use crate::workbench::PawshWorkbench;
use gpui::{App, ClipboardItem, Context, KeyBinding, Window, actions};
use pawsh_core::{PluginId, SessionTarget, SplitDirection, TerminalInputEvent};
use pawsh_plugin_api::{CommandId, CommandRegistry, CommandSpec, HostAction, HostEvent};
use pawsh_ui::DispatchPluginCommand;
use pawsh_ui::icons::IconName;
use std::collections::VecDeque;

/// Synthetic owner ID for built-in Core commands exposed to Command Palette plugins.
pub const CORE_OWNER_ID: &str = "pawsh.core";

actions!(
    pawsh,
    [
        Quit,
        NewLocalTab,
        CloseTab,
        NextTab,
        PrevTab,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        ToggleSettings,
        FontZoomIn,
        FontZoomOut,
        FontZoomReset,
        CopySelection,
        PasteClipboard,
        ClearScrollback,
        ScrollPageUp,
        ScrollPageDown,
        ScrollToBottom,
    ]
);

/// Registers Core's built-in commands in `CommandRegistry` so command palette plugins can
/// discover and invoke Core terminal capabilities even when all other plugins are disabled.
pub fn register_core_commands(registry: &mut CommandRegistry) {
    let owner = PluginId::new(CORE_OWNER_ID);
    let specs = [
        CommandSpec::new("core.new_tab", owner.clone(), "New Local Terminal Tab")
            .with_description("Open a fresh local shell tab")
            .with_category("Terminal")
            .with_icon(IconName::Plus.asset_path())
            .with_shortcut_hints("⌘T", "Ctrl+Shift+T"),
        CommandSpec::new("core.close_tab", owner.clone(), "Close Current Tab")
            .with_description("Close the active terminal tab")
            .with_category("Terminal")
            .with_icon(IconName::Close.asset_path())
            .with_shortcut_hints("⌘W", "Ctrl+Shift+W"),
        CommandSpec::new("core.toggle_settings", owner.clone(), "Open Preferences")
            .with_description("Configure typography, cursor, scrollback, and plugins")
            .with_category("Preferences")
            .with_icon(IconName::Settings.asset_path())
            .with_shortcut_hints("⌘,", "Ctrl+,"),
        CommandSpec::new("core.open_plugins", owner.clone(), "Manage Plugins")
            .with_description("Enable or disable individual Pawsh plugins live")
            .with_category("Preferences")
            .with_icon(IconName::Sliders.asset_path()),
        CommandSpec::new("core.clear_scrollback", owner.clone(), "Clear Scrollback")
            .with_description("Clear scrollback history in the focused terminal")
            .with_category("Terminal")
            .with_icon(IconName::Trash.asset_path())
            .with_shortcut_hints("⌘⇧L", "Ctrl+Shift+L"),
        CommandSpec::new("core.font_zoom_in", owner.clone(), "Zoom In Font")
            .with_description("Increase terminal font size")
            .with_category("View")
            .with_icon(IconName::Type.asset_path())
            .with_shortcut_hints("⌘+", "Ctrl++"),
        CommandSpec::new("core.font_zoom_out", owner.clone(), "Zoom Out Font")
            .with_description("Decrease terminal font size")
            .with_category("View")
            .with_icon(IconName::Type.asset_path())
            .with_shortcut_hints("⌘-", "Ctrl+-"),
        CommandSpec::new("core.font_zoom_reset", owner.clone(), "Reset Font Zoom")
            .with_description("Restore baseline terminal font size")
            .with_category("View")
            .with_icon(IconName::RotateCcw.asset_path())
            .with_shortcut_hints("⌘0", "Ctrl+0"),
    ];

    for spec in specs {
        registry.register(spec);
    }
}

/// Rebuilds the active GPUI keymap cleanly from Core shortcuts + all active plugin keybindings.
///
/// Called once on startup and again whenever any plugin is toggled ON or OFF live so
/// disabled plugins leave zero dangling shortcuts.
pub fn sync_keybindings(commands: &CommandRegistry, cx: &mut App) {
    cx.clear_key_bindings();

    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-t", NewLocalTab, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-w", CloseTab, None),
        KeyBinding::new("cmd-]", NextTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("cmd-[", PrevTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("cmd-1", SelectTab1, None),
        KeyBinding::new("cmd-2", SelectTab2, None),
        KeyBinding::new("cmd-3", SelectTab3, None),
        KeyBinding::new("cmd-4", SelectTab4, None),
        KeyBinding::new("cmd-5", SelectTab5, None),
        KeyBinding::new("cmd-6", SelectTab6, None),
        KeyBinding::new("cmd-7", SelectTab7, None),
        KeyBinding::new("cmd-8", SelectTab8, None),
        KeyBinding::new("cmd-9", SelectTab9, None),
        KeyBinding::new("cmd-,", ToggleSettings, None),
        KeyBinding::new("cmd-=", FontZoomIn, None),
        KeyBinding::new("cmd-+", FontZoomIn, None),
        KeyBinding::new("cmd--", FontZoomOut, None),
        KeyBinding::new("cmd-0", FontZoomReset, None),
        KeyBinding::new("cmd-c", CopySelection, None),
        KeyBinding::new("cmd-v", PasteClipboard, None),
        KeyBinding::new("cmd-shift-l", ClearScrollback, None),
        KeyBinding::new("shift-pageup", ScrollPageUp, None),
        KeyBinding::new("shift-pagedown", ScrollPageDown, None),
        KeyBinding::new("shift-end", ScrollToBottom, None),
    ]);

    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-q", Quit, None),
        KeyBinding::new("ctrl-shift-t", NewLocalTab, None),
        KeyBinding::new("ctrl-shift-w", CloseTab, None),
        KeyBinding::new("ctrl-alt-w", CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-pagedown", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("ctrl-pageup", PrevTab, None),
        KeyBinding::new("alt-1", SelectTab1, None),
        KeyBinding::new("alt-2", SelectTab2, None),
        KeyBinding::new("alt-3", SelectTab3, None),
        KeyBinding::new("alt-4", SelectTab4, None),
        KeyBinding::new("alt-5", SelectTab5, None),
        KeyBinding::new("alt-6", SelectTab6, None),
        KeyBinding::new("alt-7", SelectTab7, None),
        KeyBinding::new("alt-8", SelectTab8, None),
        KeyBinding::new("alt-9", SelectTab9, None),
        KeyBinding::new("ctrl-,", ToggleSettings, None),
        KeyBinding::new("ctrl-=", FontZoomIn, None),
        KeyBinding::new("ctrl-shift-=", FontZoomIn, None),
        KeyBinding::new("ctrl--", FontZoomOut, None),
        KeyBinding::new("ctrl-shift--", FontZoomOut, None),
        KeyBinding::new("ctrl-0", FontZoomReset, None),
        KeyBinding::new("ctrl-shift-c", CopySelection, None),
        KeyBinding::new("ctrl-shift-v", PasteClipboard, None),
        KeyBinding::new("ctrl-shift-l", ClearScrollback, None),
        KeyBinding::new("shift-pageup", ScrollPageUp, None),
        KeyBinding::new("shift-pagedown", ScrollPageDown, None),
        KeyBinding::new("shift-end", ScrollToBottom, None),
    ]);

    let plugin_bindings: Vec<KeyBinding> = commands
        .active_keybindings()
        .into_iter()
        .map(|(cmd_id, chord, context)| {
            KeyBinding::new(
                chord,
                DispatchPluginCommand {
                    command_id: cmd_id.as_str().to_string(),
                },
                context,
            )
        })
        .collect();

    if !plugin_bindings.is_empty() {
        cx.bind_keys(plugin_bindings);
    }
}

impl PawshWorkbench {
    /// Processes a single [`HostAction`] plus any follow-up actions emitted by plugins in FIFO order.
    pub fn dispatch_host_action(
        &mut self,
        initial: HostAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut queue = VecDeque::new();
        queue.push_back(initial);
        self.drain_action_queue(&mut queue, window, cx);
    }

    /// Processes a batch of [`HostAction`]s (e.g. from plugin lifecycle, command, or input hooks).
    pub fn dispatch_host_actions(
        &mut self,
        actions: Vec<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if actions.is_empty() {
            return;
        }
        let mut queue: VecDeque<HostAction> = actions.into();
        self.drain_action_queue(&mut queue, window, cx);
    }

    fn drain_action_queue(
        &mut self,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Bound iterations to protect against accidental plugin feedback loops.
        let mut steps = 0usize;
        while let Some(action) = queue.pop_front() {
            steps += 1;
            if steps > 128 {
                tracing::warn!("host action queue limit reached; dropping remaining follow-up actions");
                break;
            }
            self.execute_single_action(action, queue, window, cx);
        }
    }

    fn execute_single_action(
        &mut self,
        action: HostAction,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            HostAction::OpenTab(target) => {
                self.open_new_tab(target, window, cx);
            }
            HostAction::OpenLocalTab => {
                self.open_new_tab(SessionTarget::local_default(), window, cx);
            }
            HostAction::CloseTab(tab_id) => {
                self.close_tab_by_id(tab_id, window, cx);
            }
            HostAction::SelectTab(tab_id) => {
                self.select_tab_by_id(tab_id, window, cx);
            }
            HostAction::ReconnectSession(session_id) => {
                self.reconnect_session(session_id, window, cx);
            }
            HostAction::ReconnectActiveSession => {
                if let Some((_, sid)) = self.state.active_pane_and_session() {
                    self.reconnect_session(sid, window, cx);
                }
            }
            HostAction::SendTransportControl {
                session_id,
                control,
            } => {
                if let Err(err) = self.sessions.send_control(session_id, control) {
                    tracing::debug!(%session_id, %err, "transport control dispatch failed");
                }
            }
            HostAction::SplitPane {
                pane_id,
                direction,
                target,
            } => {
                self.split_pane_with_target(pane_id, direction, target, window, cx);
            }
            HostAction::SplitActive { direction, target } => {
                if let Some((pane_id, _)) = self.state.active_pane_and_session() {
                    let chosen = target.unwrap_or_else(SessionTarget::local_default);
                    self.split_pane_with_target(pane_id, direction, chosen, window, cx);
                }
            }
            HostAction::ClosePane(pane_id) => {
                self.close_pane_by_id(pane_id, window, cx);
            }
            HostAction::FocusPane(pane_id) => {
                self.focus_pane_by_id(pane_id, window, cx);
            }
            HostAction::FocusSession { tab_id, pane_id } => {
                self.select_tab_by_id(tab_id, window, cx);
                self.focus_pane_by_id(pane_id, window, cx);
            }
            HostAction::TogglePaneZoom(pane_id) => {
                self.state.zoomed_pane = if self.state.zoomed_pane == Some(pane_id) {
                    None
                } else {
                    Some(pane_id)
                };
                self.sync_all_pane_focus_and_visibility(cx);
                cx.notify();
            }
            HostAction::SetSplitRatio {
                tab_id,
                path,
                ratio,
            } => {
                if let Some(tab) = self.state.tabs.iter_mut().find(|t| t.id == tab_id)
                    && tab.layout.set_ratio_at_path(&path, ratio)
                {
                    cx.notify();
                }
            }
            HostAction::PromoteSplitsToTabs => {
                if self.state.promote_splits_to_tabs() {
                    self.sync_all_pane_focus_and_visibility(cx);
                    cx.notify();
                }
            }
            HostAction::OpenOverlay(id) => {
                self.state.active_popover = None;
                self.state.active_overlay = Some(id);
                self.state.terminal_ui.font_input_focused = false;
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            HostAction::CloseOverlay => {
                if self.state.active_overlay.take().is_some() {
                    self.sync_pane_scroll_suppression(cx);
                    cx.notify();
                }
            }
            HostAction::ToggleOverlay(id) => {
                self.state.active_popover = None;
                if self.state.active_overlay.as_ref() == Some(&id) {
                    self.state.active_overlay = None;
                } else {
                    self.state.active_overlay = Some(id);
                    self.state.terminal_ui.font_input_focused = false;
                }
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            HostAction::OpenPopover(id) => {
                self.state.active_popover = Some(id);
                cx.notify();
            }
            HostAction::ClosePopover => {
                if self.state.active_popover.take().is_some() {
                    cx.notify();
                }
            }
            HostAction::TogglePopover(id) => {
                if self.state.active_popover.as_ref() == Some(&id) {
                    self.state.active_popover = None;
                } else {
                    self.state.active_popover = Some(id);
                }
                cx.notify();
            }
            HostAction::ToggleSettings => {
                let next = !self.state.settings_open;
                self.state.settings_open = next;
                self.settings_motion.set_open(next);
                if !next {
                    self.state.terminal_ui.font_input_focused = false;
                }
                cx.notify();
            }
            HostAction::OpenSettingsTab(slug) => {
                self.state.settings_open = true;
                self.settings_motion.set_open(true);
                self.state.active_settings_tab = slug;
                self.state.terminal_ui.font_input_focused = false;
                cx.notify();
            }
            HostAction::CloseSettings => {
                if self.state.settings_open {
                    self.state.settings_open = false;
                    self.settings_motion.set_open(false);
                    self.state.terminal_ui.font_input_focused = false;
                    cx.notify();
                }
            }
            HostAction::SetPluginEnabled { plugin_id, enabled } => {
                self.set_plugin_enabled_live(plugin_id, enabled, queue, window, cx);
            }
            HostAction::SavePluginConfig { plugin_id, config } => {
                self.state
                    .config
                    .plugins
                    .set_raw(plugin_id.as_str(), config.clone());
                self.plugin_host.notify_config_changed(&plugin_id, &config);
                self.schedule_debounced_save(cx);
            }
            HostAction::NotifyAppearanceChanged => {
                self.refresh_appearance(window, cx);
                self.broadcast_host_event(&HostEvent::AppearanceChanged, queue, window, cx);
            }
            HostAction::RefreshWindowSurface => {
                self.ui_extensions
                    .apply_window_surface(window, self.theme.palette.is_light);
                cx.notify();
            }
            HostAction::NotifyPluginUi => {
                cx.notify();
            }
            HostAction::ResetFontZoom => {
                self.reset_font_zoom(cx);
            }
            HostAction::InvokeCommand(cmd_id) => {
                self.invoke_command(&cmd_id, queue, window, cx);
            }
            HostAction::WriteClipboard(text) => {
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            HostAction::WindowMinimize => {
                window.minimize_window();
            }
            HostAction::WindowMaximize => {
                window.zoom_window();
            }
            HostAction::WindowClose => {
                self.sessions.close_all();
                window.remove_window();
            }
            HostAction::PluginMessage { plugin_id, payload } => {
                let emitted = self
                    .ui_extensions
                    .handle_message(&plugin_id, payload, window, cx);
                queue.extend(emitted);
                cx.notify();
            }
        }
    }

    fn set_plugin_enabled_live(
        &mut self,
        plugin_id: PluginId,
        enabled: bool,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .config
            .plugins
            .set_enabled(plugin_id.as_str(), enabled);
        let root_dir = self.state.config_store.root_dir().to_path_buf();

        if enabled {
            match self
                .plugin_host
                .activate_plugin(&plugin_id, &self.state.config.plugins, &root_dir)
            {
                Ok(()) => {
                    let raw_cfg = self.state.config.plugins.raw_settings(plugin_id.as_str());
                    let ui_actions =
                        self.ui_extensions
                            .activate(&plugin_id, raw_cfg, &root_dir, window, cx);
                    queue.extend(ui_actions);
                    self.broadcast_host_event(
                        &HostEvent::PluginEnabled(plugin_id),
                        queue,
                        window,
                        cx,
                    );
                }
                Err(err) => {
                    tracing::warn!(plugin = %plugin_id, %err, "failed to activate plugin");
                }
            }
        } else {
            let ui_actions = self.ui_extensions.deactivate(&plugin_id, window, cx);
            queue.extend(ui_actions);
            if let Err(err) = self.plugin_host.deactivate_plugin(&plugin_id) {
                tracing::warn!(plugin = %plugin_id, %err, "failed to deactivate plugin cleanly");
            }
            self.broadcast_host_event(&HostEvent::PluginDisabled(plugin_id), queue, window, cx);
        }

        // Rebuild GPUI keybindings immediately so disabled plugins have zero active shortcuts.
        sync_keybindings(self.plugin_host.commands(), cx);

        // Recompute appearance, motion policy, and OS window surface (restores opaque when 0 surface plugins).
        self.refresh_appearance(window, cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    fn invoke_command(
        &mut self,
        cmd_id: &CommandId,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Core built-in commands
        match cmd_id.as_str() {
            "core.new_tab" => {
                queue.push_back(HostAction::OpenLocalTab);
                return;
            }
            "core.close_tab" => {
                queue.push_back(HostAction::CloseTab(self.state.active_tab));
                return;
            }
            "core.toggle_settings" => {
                queue.push_back(HostAction::ToggleSettings);
                return;
            }
            "core.open_plugins" => {
                queue.push_back(HostAction::OpenSettingsTab(TAB_PLUGINS.to_string()));
                return;
            }
            "core.clear_scrollback" => {
                self.clear_active_scrollback(cx);
                return;
            }
            "core.font_zoom_in" => {
                self.adjust_font_size(0.5, cx);
                return;
            }
            "core.font_zoom_out" => {
                self.adjust_font_size(-0.5, cx);
                return;
            }
            "core.font_zoom_reset" => {
                self.reset_font_zoom(cx);
                return;
            }
            _ => {}
        }

        let Some(owner) = self.plugin_host.commands().owner_of(cmd_id).cloned() else {
            return;
        };

        let emitted = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_command(&owner, cmd_id, view, window, cx)
        });
        queue.extend(emitted);
        cx.notify();
    }

    /// Handles actions emitted by Core's built-in `Terminal` preferences tab.
    pub fn handle_core_terminal_action(
        &mut self,
        action: CoreTerminalAction,
        cx: &mut Context<Self>,
    ) {
        let mut persist = false;
        let mut update_panes = false;

        match action {
            CoreTerminalAction::AddFontFallback(family) => {
                if self.state.config.terminal.add_font_fallback(&family) {
                    self.state.terminal_ui.font_input.clear();
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::RemoveFontAt(idx) => {
                if self.state.config.terminal.remove_font_at(idx) {
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::MoveFont { from, to } => {
                if self.state.config.terminal.move_font(from, to) {
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::ResetFontChain => {
                self.state.config.terminal.reset_font_chain();
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetFontSize(sz) => {
                let clamped = sz.clamp(10.0, 24.0);
                self.state.config.terminal.font_size = clamped;
                self.state.base_font_size = clamped;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetLineHeight(lh) => {
                self.state.config.terminal.line_height = lh.clamp(1.0, 1.8);
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorStyle(style) => {
                self.state.config.terminal.cursor_style = style;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorBlink(enabled) => {
                self.state.config.terminal.cursor_blink = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetBoldAsBright(enabled) => {
                self.state.terminal_ui.bold_as_bright = enabled;
                update_panes = true;
            }
            CoreTerminalAction::SetCopyOnSelect(enabled) => {
                self.state.config.terminal.copy_on_select = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetScrollbackLines(lines) => {
                let clamped = lines.clamp(100, 100_000);
                self.state.config.terminal.scrollback_lines = clamped;
                self.sessions.set_scrollback_all(clamped);
                persist = true;
            }
            CoreTerminalAction::SetFontInputFocus(focused) => {
                self.state.terminal_ui.font_input_focused = focused;
            }
        }

        if update_panes {
            self.push_appearance_to_all_panes(cx);
        }
        if persist {
            self.schedule_debounced_save(cx);
        }
        cx.notify();
    }

    // --- Core GPUI Action Handlers ---

    pub fn act_quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        self.plugin_host.shutdown_all();
        self.sessions.close_all();
        cx.quit();
    }

    pub fn act_new_local_tab(
        &mut self,
        _: &NewLocalTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
    }

    pub fn act_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.state.active_tab;
        self.dispatch_host_action(HostAction::CloseTab(active), window, cx);
    }

    pub fn act_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, window, cx);
    }

    pub fn act_prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, window, cx);
    }

    pub fn act_select_tab_index(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.state.tabs.get(index) {
            let tab_id = tab.id;
            self.select_tab_by_id(tab_id, window, cx);
        }
    }

    pub fn act_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_host_action(HostAction::ToggleSettings, window, cx);
    }

    pub fn act_font_zoom_in(&mut self, _: &FontZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        self.adjust_font_size(0.5, cx);
    }

    pub fn act_font_zoom_out(
        &mut self,
        _: &FontZoomOut,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.adjust_font_size(-0.5, cx);
    }

    pub fn act_font_zoom_reset(
        &mut self,
        _: &FontZoomReset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_font_zoom(cx);
    }

    pub fn act_copy(&mut self, _: &CopySelection, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id)
            && let Some(text) = pane.read(cx).selected_text()
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn act_paste(&mut self, _: &PasteClipboard, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }

        // 1. Core Settings custom font input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
        {
            let clean = text.replace(['\r', '\n'], "");
            self.state.terminal_ui.font_input.push_str(&clean);
            cx.notify();
            return;
        }

        // 2. Active plugin UI input
        let plugin_paste = self.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
            ui_ext.handle_paste(&text, view)
        });
        if let Some(actions) = plugin_paste {
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 3. Focused terminal pane
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| {
                pane.send_input(&TerminalInputEvent::Paste(text), cx);
            });
        }
    }

    pub fn act_clear_scrollback(
        &mut self,
        _: &ClearScrollback,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_active_scrollback(cx);
    }

    pub fn act_scroll_page_up(
        &mut self,
        _: &ScrollPageUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| pane.scroll_page_up(cx));
        }
    }

    pub fn act_scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| pane.scroll_page_down(cx));
        }
    }

    pub fn act_scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| pane.scroll_to_bottom(cx));
        }
    }

    pub fn act_dispatch_plugin_command(
        &mut self,
        action: &DispatchPluginCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd_id = CommandId::new(action.command_id.clone());
        self.dispatch_host_action(HostAction::InvokeCommand(cmd_id), window, cx);
    }

    fn clear_active_scrollback(&mut self, cx: &mut Context<Self>) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| pane.clear_scrollback(cx));
        }
    }

    #[allow(dead_code)]
    pub(crate) fn split_active_default(
        &mut self,
        direction: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_host_action(
            HostAction::SplitActive {
                direction,
                target: None,
            },
            window,
            cx,
        );
    }
}
