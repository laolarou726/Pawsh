//! Core GPUI actions, dynamic plugin keybinding synchronization, Core command palette
//! registration, and the unified deferred [`HostAction`] / Core Settings action dispatcher.

mod host_dispatch;
mod keybindings;
mod prompt_actions;
mod settings_actions;
#[cfg(test)]
mod tests;

pub use keybindings::*;
pub use prompt_actions::encode_rerun_command_bytes;

use crate::core_settings::{CoreSettingsSearchAction, TAB_KEYBINDINGS, TAB_PLUGINS, TAB_TERMINAL};
use crate::terminal_pane::TerminalPaneView;
use crate::workbench::PawshWorkbench;
use crate::workbench::close_confirm::CloseConfirmIntent;
use crate::workbench::titlebar::CORE_POPOVER_LOCAL_PROFILES;
use gpui_kit::{ClipboardItem, Context, Window};
use pawsh_core::{KeyCode, Modifiers, SplitDirection, TerminalInputEvent, TerminalKeyEvent};
use pawsh_plugin_api::{CommandId, HookFlags, HostAction, HostEvent, OverlayId, TerminalInputKind};
use pawsh_ui::DispatchPluginCommand;
use std::collections::VecDeque;

impl PawshWorkbench {
    // --- Core GPUI Action Handlers ---

    pub fn act_quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.request_window_close(CloseConfirmIntent::QuitApp, window, cx);
    }

    pub fn act_new_local_tab(
        &mut self,
        _: &NewLocalTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
    }

    pub fn act_open_folder_tab(
        &mut self,
        _: &OpenFolderTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.open_workspace_folder_picker_for_target(None, None, window, cx);
    }

    pub fn act_toggle_local_profiles(
        &mut self,
        _: &ToggleLocalProfiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.dispatch_host_action(
            HostAction::TogglePopover(OverlayId::new(CORE_POPOVER_LOCAL_PROFILES)),
            window,
            cx,
        );
    }

    pub fn act_open_profile_index(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        if let Some(profile) = self.state.local_profiles.profiles.get(index) {
            let target = profile.to_session_target();
            self.open_local_session_with_policy(Some(target), None, window, cx);
        }
    }

    pub fn act_new_window(&mut self, _: &NewWindow, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.dispatch_host_action(HostAction::OpenNewWindow, window, cx);
    }

    pub fn act_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        let active = self.state.active_tab;
        self.dispatch_host_action(HostAction::CloseTab(active), window, cx);
    }

    pub fn act_reopen_closed_tab(
        &mut self,
        _: &ReopenClosedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        self.reopen_last_closed_tab(window, cx);
    }

    pub fn act_toggle_always_on_top(
        &mut self,
        _: &ToggleAlwaysOnTop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        self.toggle_always_on_top(window, cx);
    }

    pub fn act_toggle_quake_window(
        &mut self,
        _: &ToggleQuakeWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        self.toggle_quake_window(window, cx);
    }

    pub fn act_next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.cycle_tab(true, window, cx);
    }

    pub fn act_prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.cycle_tab(false, window, cx);
    }

    pub fn act_select_tab_index(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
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
        if self.overlays.close_confirm_open {
            return;
        }
        self.dispatch_host_action(HostAction::ToggleSettings, window, cx);
    }

    pub fn act_font_zoom_in(
        &mut self,
        _: &FontZoomIn,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.adjust_font_size(0.5, cx);
    }

    pub fn act_font_zoom_out(
        &mut self,
        _: &FontZoomOut,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.adjust_font_size(-0.5, cx);
    }

    pub fn act_font_zoom_reset(
        &mut self,
        _: &FontZoomReset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.reset_font_zoom(cx);
    }

    pub fn act_copy(&mut self, _: &CopySelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open
            || self.overlays.clear_history_confirm_open
            || self.overlays.workspace_trust_modal.is_some()
            || self.overlays.manage_launch_configs_open
        {
            return;
        }
        if let Some(modal) = self.overlays.save_launch_config_modal.as_ref() {
            let active = if modal.focus_field == 0 {
                &modal.name_input
            } else {
                &modal.desc_input
            };
            if let Some(selected) = active.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if let Some(overlay) = &self.overlays.history_overlay {
            if let Some(selected) = overlay.query.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            } else if let Some(rec) = overlay.selected_record() {
                cx.write_to_clipboard(ClipboardItem::new_string(rec.command.clone()));
            }
            return;
        }
        // 0. Core Preferences global search bar
        if self.state.settings_open && self.state.settings_search_ui.search_focused {
            if let Some(selected) = self.state.settings_search_ui.search_input.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        // 1. Core Settings terminal inputs & Keybindings search input
        if self.state.settings_open && self.state.active_settings_tab == TAB_TERMINAL {
            let copied = if self.state.terminal_ui.font_input_focused {
                Some(self.state.terminal_ui.font_input.copy_text(false))
            } else if self.state.terminal_ui.font_features_focused {
                Some(self.state.terminal_ui.font_features_input.copy_text(false))
            } else if self.state.terminal_ui.audio_bell_path_focused {
                Some(
                    self.state
                        .terminal_ui
                        .audio_bell_path_input
                        .copy_text(false),
                )
            } else if self.state.terminal_ui.term_focused {
                Some(self.state.terminal_ui.term_input.copy_text(false))
            } else if self.state.terminal_ui.word_separators_focused {
                Some(
                    self.state
                        .terminal_ui
                        .word_separators_input
                        .copy_text(false),
                )
            } else if self.state.terminal_ui.log_dir_focused {
                Some(self.state.terminal_ui.log_dir_input.copy_text(false))
            } else if self.state.terminal_ui.working_dir_focused {
                Some(self.state.terminal_ui.working_dir_input.copy_text(false))
            } else if self.state.terminal_ui.history_exclude_focused {
                Some(
                    self.state
                        .terminal_ui
                        .history_exclude_input
                        .copy_text(false),
                )
            } else {
                None
            };
            if let Some(selected_opt) = copied {
                if let Some(selected) = selected_opt
                    && !selected.is_empty()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
                return;
            }
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_KEYBINDINGS
            && self.state.keybindings_ui.search_focused
        {
            if let Some(selected) = self.state.keybindings_ui.search_input.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.search_focused
        {
            if let Some(selected) = self.state.plugins_ui.search_input.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.browser.has_focused_input()
        {
            let input = if self.state.plugins_ui.browser.index_url_focused {
                &self.state.plugins_ui.browser.index_url_input
            } else {
                &self.state.plugins_ui.browser.install_source_input
            };
            if let Some(selected) = input.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if let Some(drawer) = self.overlays.external_drawer.as_ref()
            && let Some(field_key) = drawer.focused_field.as_ref()
            && let Some(input) = drawer.text_fields.get(field_key)
        {
            if let Some(selected) = input.copy_text(false)
                && !selected.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }

        // 2. Active plugin UI text input (returns Some("") to consume focus with empty selection)
        let plugin_copy = self.with_render_view(window, cx, |ui_ext, view, _window, _cx| {
            ui_ext.handle_copy(view)
        });
        if let Some(copied) = plugin_copy {
            if !copied.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(copied));
            }
            return;
        }

        // 3. Do not copy obscured terminal text while a modal overlay or Preferences is displayed.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            return;
        }

        // 4. Focused terminal or graphical desktop pane
        if let Some((pane_id, _)) = self.state.active_pane_and_session() {
            if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
                && let Some(text) = pane.update(cx, TerminalPaneView::copy_selection_and_clear)
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            } else if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                desktop.update(
                    cx,
                    crate::desktop_pane::DesktopPaneView::flush_remote_clipboard_now,
                );
            }
        }
    }

    pub fn act_paste(&mut self, _: &PasteClipboard, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open
            || self.overlays.clear_history_confirm_open
            || self.overlays.workspace_trust_modal.is_some()
            || self.overlays.manage_launch_configs_open
        {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if self.overlays.save_launch_config_modal.is_some() {
            self.handle_save_launch_config_committed_text(&text, cx);
            return;
        }
        if self.overlays.history_overlay.is_some() {
            self.handle_history_overlay_committed_text(&text, cx);
            return;
        }

        // 0. Core Preferences global search bar
        if self.state.settings_open && self.state.settings_search_ui.search_focused {
            if self
                .state
                .settings_search_ui
                .search_input
                .insert_single_line(&text)
            {
                self.state.settings_search_ui.mark_query_changed();
                cx.notify();
            }
            return;
        }

        // 1. Core Settings terminal inputs & Keybindings search input
        if self.state.settings_open && self.state.active_settings_tab == TAB_TERMINAL {
            let pasted = if self.state.terminal_ui.font_input_focused {
                Some(self.state.terminal_ui.font_input.insert_single_line(&text))
            } else if self.state.terminal_ui.font_features_focused {
                Some(
                    self.state
                        .terminal_ui
                        .font_features_input
                        .insert_single_line(&text),
                )
            } else if self.state.terminal_ui.audio_bell_path_focused {
                Some(
                    self.state
                        .terminal_ui
                        .audio_bell_path_input
                        .insert_single_line(&text),
                )
            } else if self.state.terminal_ui.term_focused {
                Some(self.state.terminal_ui.term_input.insert_single_line(&text))
            } else if self.state.terminal_ui.word_separators_focused {
                Some(
                    self.state
                        .terminal_ui
                        .word_separators_input
                        .insert_single_line(&text),
                )
            } else if self.state.terminal_ui.log_dir_focused {
                let changed = self
                    .state
                    .terminal_ui
                    .log_dir_input
                    .insert_single_line(&text);
                if changed {
                    self.state.terminal_ui.log_dir_dirty = true;
                    self.state.terminal_ui.log_dir_error = None;
                    self.state.terminal_ui.log_dir_status = None;
                }
                Some(changed)
            } else if self.state.terminal_ui.working_dir_focused {
                let changed = self
                    .state
                    .terminal_ui
                    .working_dir_input
                    .insert_single_line(&text);
                if changed {
                    self.state.terminal_ui.working_dir_dirty = true;
                    self.state.terminal_ui.working_dir_error = None;
                    self.state.terminal_ui.working_dir_status = None;
                }
                Some(changed)
            } else if self.state.terminal_ui.history_exclude_focused {
                let changed = self
                    .state
                    .terminal_ui
                    .history_exclude_input
                    .insert_single_line(&text);
                if changed {
                    self.state.terminal_ui.history_exclude_error = None;
                }
                Some(changed)
            } else {
                None
            };
            if let Some(changed) = pasted {
                if changed {
                    cx.notify();
                }
                return;
            }
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_KEYBINDINGS
            && self.state.keybindings_ui.search_focused
        {
            if self
                .state
                .keybindings_ui
                .search_input
                .insert_single_line(&text)
            {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.search_focused
        {
            if self.state.plugins_ui.search_input.insert_single_line(&text) {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.handle_plugin_browser_committed_text(&text, cx)
        {
            return;
        }
        if !self.state.settings_open && self.handle_external_drawer_committed_text(&text, cx) {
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

        // 3. Do not leak clipboard paste into the terminal while a modal or Preferences is open.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            return;
        }

        // 4. Focused terminal or graphical desktop pane
        if let Some((pane_id, session_id)) = self.state.active_pane_and_session() {
            if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                desktop.update(cx, |p, _| p.handle_host_paste(text));
                return;
            }
            if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                let should_arm_paste = !pane.read(cx).in_alt_screen()
                    && !pane.read(cx).pane_in_mode()
                    && !pane.read(cx).bracketed_paste_enabled()
                    && text.contains(['\r', '\n'])
                    && self.should_capture_non_osc133_prompt_history(session_id);
                let armed = should_arm_paste
                    && pane
                        .read(cx)
                        .arm_prompt_command_capture(text.starts_with(' '));
                pane.update(cx, |pane, cx| {
                    pane.paste_text(text.clone(), cx);
                });
                if armed && pane.read(cx).has_pending_paste() {
                    pane.read(cx).cancel_prompt_command_capture();
                }
                self.sessions
                    .command_line_tracker
                    .push_paste(session_id, &text);
                if self
                    .services
                    .plugin_host
                    .hook_mask()
                    .is_active(HookFlags::ON_INTELLISENSE)
                {
                    let mut follow = VecDeque::new();
                    self.broadcast_host_event(
                        &HostEvent::TerminalInputActivity {
                            session_id,
                            pane_id,
                            kind: TerminalInputKind::ControlOrPaste,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                    if !follow.is_empty() {
                        self.dispatch_host_actions(follow.into(), window, cx);
                    }
                }
            }
        }
    }

    pub fn act_select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open
            || self.overlays.clear_history_confirm_open
            || self.overlays.workspace_trust_modal.is_some()
            || self.overlays.manage_launch_configs_open
        {
            return;
        }
        if let Some(modal) = self.overlays.save_launch_config_modal.as_mut() {
            modal.active_edit_mut().select_all();
            cx.notify();
            return;
        }
        if let Some(overlay) = self.overlays.history_overlay.as_mut() {
            overlay.query.select_all();
            cx.notify();
            return;
        }
        if self.state.active_overlay.is_some() || self.state.settings_open {
            return;
        }
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, TerminalPaneView::select_all);
        }
    }

    pub fn act_clear_scrollback(
        &mut self,
        _: &ClearScrollback,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        self.clear_active_scrollback(cx);
    }

    pub fn act_scroll_page_up(
        &mut self,
        _: &ScrollPageUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, TerminalPaneView::scroll_page_up);
        }
    }

    pub fn act_scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, TerminalPaneView::scroll_page_down);
        }
    }

    pub fn act_scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open {
            return;
        }
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, TerminalPaneView::scroll_to_bottom);
        }
    }

    pub fn act_dispatch_plugin_command(
        &mut self,
        action: &DispatchPluginCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        if action.command_id == "search.open"
            && self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.keybindings_ui.recording_action_id.is_none()
        {
            self.handle_core_settings_search_action(
                CoreSettingsSearchAction::FocusSearch { select_all: true },
                window,
                cx,
            );
            return;
        }
        if action.command_id == "intellisense.trigger" {
            // Never trigger IntelliSense while a modal, settings dialog, or popover owns focus.
            if self.state.settings_open
                || self.state.active_overlay.is_some()
                || self.state.active_popover.is_some()
            {
                return;
            }
            if let Some((pane_id, _)) = self.state.active_pane_and_session()
                && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
            {
                let (in_alt_screen, pane_in_mode) = {
                    let p = pane.read(cx);
                    (p.in_alt_screen(), p.pane_in_mode())
                };
                if in_alt_screen || pane_in_mode {
                    // Forward Ctrl+Space (`\x00` in legacy mode, `CSI 32;5u` in Kitty keyboard
                    // mode) directly to the active pane so tmux/vim/emacs or in-pane interactive
                    // modes receive it instead of IntelliSense swallowing it.
                    let ctrl_space = TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                        KeyCode::Char(' '),
                        Modifiers::CTRL,
                    ));
                    pane.update(cx, |p, cx| p.send_input(&ctrl_space, cx));
                    return;
                }
            }
        }
        let cmd_id = CommandId::new(action.command_id.clone());
        self.dispatch_host_action(HostAction::InvokeCommand(cmd_id), window, cx);
    }

    pub(super) fn clear_active_scrollback(&mut self, cx: &mut Context<Self>) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, TerminalPaneView::clear_scrollback);
        }
    }

    #[allow(
        dead_code,
        reason = "internal workbench helper retained for programmatic split-pane actions and tests"
    )]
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
