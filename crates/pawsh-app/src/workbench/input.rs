//! Layered keyboard routing for `PawshWorkbench`:
//! 1. Core Settings custom font input (only while focused)
//! 2. Active UI plugins (`UiExtensionRegistry::handle_key_down`, O(1) skipped when 0 plugins active)
//! 3. `Escape` dismissal of open popover / overlay / settings drawer
//! 4. Direct passthrough to the focused `Entity<TerminalPaneView>` (zero workbench re-render!)

use crate::core_settings::{CoreTerminalAction, TAB_TERMINAL};
use crate::terminal_pane::input::keystroke_to_terminal_input;
use crate::workbench::PawshWorkbench;
use gpui::{Context, KeyDownEvent, Window};
use pawsh_plugin_api::{HookFlags, HostEvent};
use std::collections::VecDeque;

impl PawshWorkbench {
    pub fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;

        // 1. Core Preferences -> Terminal custom font input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
            && self.handle_core_font_input_key(ks, window, cx)
        {
            return;
        }

        // 2. Active plugin UI keyboard handlers (modals, command palette, sidebar filter, settings tabs)
        let plugin_handled = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_key_down(ks, view, window, cx)
        });
        if let Some(actions) = plugin_handled {
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 3. Global Escape closes floating popovers -> modal overlays -> settings modal cleanly.
        if ks.key == "escape"
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            if self.state.active_popover.take().is_some() {
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
                return;
            }
            if self.state.active_overlay.take().is_some() {
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
                return;
            }
            if self.state.settings_open {
                self.state.settings_open = false;
                self.settings_motion.set_open(false);
                self.state.terminal_ui.font_input_focused = false;
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
                return;
            }
        }

        // Do not leak terminal keystrokes while a blocking modal overlay or Preferences modal is displayed.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            return;
        }

        // 4. Direct passthrough to focused terminal pane (does NOT call workbench `cx.notify()`
        //    unless an IntelliSense plugin is actively subscribed!).
        if let Some(input_ev) = keystroke_to_terminal_input(ks)
            && let Some((pane_id, session_id)) = self.state.active_pane_and_session()
            && let Some(pane) = self.pane_views.get(&pane_id).cloned()
        {
            pane.update(cx, |pane, cx| {
                pane.send_input(&input_ev, cx);
            });

            if self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            {
                let mut follow = VecDeque::new();
                self.broadcast_host_event(
                    &HostEvent::TerminalInputActivity {
                        session_id,
                        pane_id,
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

    fn handle_core_font_input_key(
        &mut self,
        ks: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if ks.modifiers.platform || ks.modifiers.control {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.font_input_focused = false;
                cx.notify();
                true
            }
            "enter" => {
                let pending = self.state.terminal_ui.font_input.trim().to_string();
                if pending.is_empty() {
                    self.state.terminal_ui.font_input_focused = false;
                    cx.notify();
                } else {
                    self.handle_core_terminal_action(
                        CoreTerminalAction::AddFontFallback(pending),
                        window,
                        cx,
                    );
                }
                true
            }
            "backspace" => {
                self.state.terminal_ui.font_input.pop();
                cx.notify();
                true
            }
            "space" => {
                self.state.terminal_ui.font_input.push(' ');
                cx.notify();
                true
            }
            _ => {
                if let Some(ch) = &ks.key_char
                    && !ch.is_empty()
                    && !ch.chars().any(char::is_control)
                {
                    self.state.terminal_ui.font_input.push_str(ch);
                    cx.notify();
                    return true;
                }
                false
            }
        }
    }
}
