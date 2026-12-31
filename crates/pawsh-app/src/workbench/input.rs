//! Layered keyboard and IME text input routing for `PawshWorkbench`:
//! 1. Core Settings custom font input (only while focused)
//! 2. Active UI plugins (`UiExtensionRegistry::handle_key_down` / `handle_text_input`, O(1) skipped when 0 plugins active)
//! 3. `Escape` dismissal of open popover / overlay / settings drawer
//! 4. Direct passthrough to the focused `Entity<TerminalPaneView>` (zero workbench re-render!)

use crate::core_settings::{
    CoreKeybindingsAction, CoreSettingsSearchAction, CoreTerminalAction, CoreWorkspaceAction,
    TAB_KEYBINDINGS, TAB_PLUGINS, TAB_TERMINAL, TAB_WORKSPACE, TerminalAdvancedAction,
    keybindings_tab::format_gpui_keystroke_as_chord, ordered_settings_tabs,
    resolve_active_settings_tab,
};
use crate::terminal_pane::font_plan::parse_font_features_list;
use crate::terminal_pane::input::{KeyInputPolicy, key_down_to_terminal_input_with_policy};
use crate::workbench::PawshWorkbench;
use crate::workbench::a11y::{
    A11Y_NODE_CLOSE_CONFIRM_CANCEL, A11Y_NODE_CLOSE_CONFIRM_CONFIRM,
    A11Y_NODE_CLOSE_CONFIRM_REMEMBER, A11Y_NODE_COMMAND_GUARD_CANCEL,
    A11Y_NODE_COMMAND_GUARD_CLEAR, A11Y_NODE_COMMAND_GUARD_EXECUTE, A11Y_NODE_COMMAND_GUARD_INPUT,
    A11Y_NODE_MCP_APPROVAL_APPROVE, A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
    A11Y_NODE_MCP_APPROVAL_DENY, A11Y_NODE_PASTE_CONFIRM_CANCEL, A11Y_NODE_PASTE_CONFIRM_PASTE,
    A11Y_NODE_PASTE_CONFIRM_SINGLE, A11Y_NODE_PROFILE_EDITOR_CANCEL,
    A11Y_NODE_PROFILE_EDITOR_CONTENT, A11Y_NODE_PROFILE_EDITOR_SAVE, A11Y_NODE_SETTINGS_CLOSE,
    A11Y_NODE_SETTINGS_NAV, A11Y_NODE_TRANSFER_CANCEL, A11Y_NODE_TRANSFER_CHOOSE,
};
use crate::workbench::command_guard::{CommandGuardAction, SessionCommandLineTracker};
use crate::workbench::mcp_approval::McpApprovalAction;
use crate::workbench::transfer_modal::TransferModalAction;
use gpui_kit::{
    AnyElement, Bounds, ClipboardItem, Context, EntityInputHandler, IntoElement, KeyDownEvent,
    KeyUpEvent, Keystroke, ParentElement, Pixels, Point, Size, Styled, UTF16Selection, Window, div,
    point, px, size,
};
use pawsh_components::TextEditOutcome;
use pawsh_config::AudioBellMode;
use pawsh_core::{
    KeyCode, KeyEventKind, Modifiers as TermModifiers, SessionId, TerminalInputEvent,
};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandInterceptDecision, HookFlags, HostEvent, TerminalInputKind,
};
use pawsh_ui::ResolvedTheme;
use pawsh_ui::a11y::FocusKeyEvent;
use pawsh_ui::ui_rem;
use std::collections::VecDeque;
use std::ops::Range;

/// Extracts `(code, modifiers)` from a non-release [`TerminalInputEvent::Key`] or
/// [`TerminalInputEvent::KeyEvent`]. Release events return `None` so key-up never double-triggers
/// classification, command-guard Enter interception, or command-line tracking.
#[inline]
fn extract_active_key(event: &TerminalInputEvent) -> Option<(KeyCode, TermModifiers)> {
    match event {
        TerminalInputEvent::Key { code, modifiers } => Some((*code, *modifiers)),
        TerminalInputEvent::KeyEvent(ev) if ev.kind != KeyEventKind::Release => {
            Some((ev.code, ev.modifiers))
        }
        _ => None,
    }
}

/// Returns `true` when `event` is a non-release unmodified Enter press (supporting both
/// legacy `Key` and Kitty-protocol `KeyEvent`).
#[inline]
pub(crate) fn is_plain_enter_input(event: &TerminalInputEvent) -> bool {
    matches!(
        extract_active_key(event),
        Some((KeyCode::Enter, modifiers)) if modifiers.is_empty()
    )
}

/// Returns `true` when `event` is a line-cancelling control key (`Ctrl+C`, `Ctrl+U`, `Ctrl+D`, `Ctrl+L`).
#[inline]
fn is_line_cancel_control_key(event: &TerminalInputEvent) -> bool {
    matches!(
        extract_active_key(event),
        Some((KeyCode::Char(ch), modifiers))
            if modifiers.contains(TermModifiers::CTRL)
                && !modifiers.intersects(TermModifiers::ALT | TermModifiers::SUPER)
                && matches!(ch.to_ascii_lowercase(), 'c' | 'u' | 'd' | 'l')
    )
}

/// Synchronizes the fallback per-session command-line tracker on editing/control keys across
/// both `TerminalInputEvent::Key` and `TerminalInputEvent::KeyEvent` (ignoring `Release`).
pub(crate) fn sync_command_line_tracker_for_input(
    tracker: &mut SessionCommandLineTracker,
    session_id: SessionId,
    event: &TerminalInputEvent,
) {
    let Some((code, modifiers)) = extract_active_key(event) else {
        return;
    };
    match code {
        KeyCode::Backspace if modifiers.is_empty() => {
            tracker.backspace(session_id);
        }
        KeyCode::Enter => {
            tracker.clear(session_id);
        }
        KeyCode::Char(ch)
            if modifiers.contains(TermModifiers::CTRL)
                && !modifiers.intersects(TermModifiers::ALT | TermModifiers::SUPER)
                && matches!(ch.to_ascii_lowercase(), 'c' | 'u' | 'd' | 'l') =>
        {
            tracker.clear(session_id);
        }
        _ => {}
    }
}

/// Classifies a terminal input event so IntelliSense can distinguish typing intent
/// from deletion, command submission, history/cursor navigation, shortcuts, and paste.
#[allow(
    clippy::match_same_arms,
    reason = "explicit arms document distinct input variants mapped to ControlOrPaste"
)]
pub(crate) fn classify_terminal_input(event: &TerminalInputEvent) -> TerminalInputKind {
    match event {
        TerminalInputEvent::Text(_) => TerminalInputKind::Text,
        TerminalInputEvent::Paste(_) => TerminalInputKind::ControlOrPaste,
        TerminalInputEvent::Key { .. } | TerminalInputEvent::KeyEvent(_) => {
            let Some((code, modifiers)) = extract_active_key(event) else {
                return TerminalInputKind::ControlOrPaste;
            };
            if modifiers.intersects(TermModifiers::CTRL | TermModifiers::ALT | TermModifiers::SUPER)
            {
                return TerminalInputKind::ControlOrPaste;
            }
            match code {
                KeyCode::Backspace | KeyCode::Delete => TerminalInputKind::Delete,
                KeyCode::Enter => TerminalInputKind::Submit,
                KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::PageUp
                | KeyCode::PageDown => TerminalInputKind::Navigation,
                KeyCode::Char(_) => TerminalInputKind::Text,
                _ => TerminalInputKind::ControlOrPaste,
            }
        }
        _ => TerminalInputKind::ControlOrPaste,
    }
}

/// Returns `true` when `event` represents printable character input that should be delegated
/// to GPUI's platform layer and delivered exactly once to [`EntityInputHandler::replace_text_in_range`].
///
/// Non-printable keys (Enter, Backspace, Tab, Escape, Arrows, Function keys) and modified
/// shortcuts (`Ctrl+`, `Alt+`, `Cmd+`, `Fn+`) remain on the `on_key_down` path, unless
/// `allow_alt_compose` is `true` (macOS Option key composing layout characters such as `@`, `€`,
/// `{`, `}`, `[`, `]`, `\`, `|`, `~`, and dead-key accents when Option-as-Alt is disabled for
/// that Option key).
#[inline]
pub(crate) fn should_delegate_key_down_to_input_handler_with_option_compose(
    event: &KeyDownEvent,
    allow_alt_compose: bool,
) -> bool {
    if event.prefer_character_input {
        return true;
    }
    let m = &event.keystroke.modifiers;
    if m.control || m.platform || m.function {
        return false;
    }
    if m.alt && !allow_alt_compose {
        return false;
    }
    event
        .keystroke
        .key_char
        .as_deref()
        .is_some_and(|ch| !ch.is_empty() && !ch.chars().any(char::is_control))
}

/// Variant of [`should_delegate_key_down_to_input_handler_with_option_compose`] with
/// `allow_alt_compose = false` (treating `Alt` as a shortcut/Meta modifier).
#[inline]
pub(crate) fn should_delegate_key_down_to_input_handler(event: &KeyDownEvent) -> bool {
    should_delegate_key_down_to_input_handler_with_option_compose(event, false)
}

/// Converts a UTF-16 code-unit `range` into a clamped UTF-16 range and corresponding UTF-8 slice
/// without ever splitting multi-byte characters or surrogate pairs.
pub(crate) fn slice_utf16_range(text: &str, range_utf16: Range<usize>) -> (Range<usize>, String) {
    let mut start_u16 = 0usize;
    let mut end_u16 = 0usize;
    let mut start_u8 = text.len();
    let mut end_u8 = text.len();
    let mut seen_start = false;
    let mut seen_end = false;
    let mut cur_u16 = 0usize;

    for (byte_idx, ch) in text.char_indices() {
        let ch_u16 = ch.len_utf16();
        let next_u16 = cur_u16 + ch_u16;
        if !seen_start && cur_u16 >= range_utf16.start {
            start_u16 = cur_u16;
            start_u8 = byte_idx;
            seen_start = true;
        }
        if !seen_end && cur_u16 >= range_utf16.end {
            end_u16 = cur_u16;
            end_u8 = byte_idx;
            seen_end = true;
            break;
        }
        // Snap mid-surrogate requests cleanly to the char boundary.
        if !seen_start && range_utf16.start < next_u16 {
            start_u16 = cur_u16;
            start_u8 = byte_idx;
            seen_start = true;
        }
        if !seen_end && range_utf16.end < next_u16 {
            end_u16 = next_u16;
            end_u8 = byte_idx + ch.len_utf8();
            seen_end = true;
            break;
        }
        cur_u16 = next_u16;
    }

    if !seen_start {
        start_u16 = cur_u16;
        start_u8 = text.len();
    }
    if !seen_end {
        end_u16 = cur_u16;
        end_u8 = text.len();
    }
    if end_u8 < start_u8 {
        end_u8 = start_u8;
        end_u16 = start_u16;
    }

    (start_u16..end_u16, text[start_u8..end_u8].to_string())
}

/// Computes a valid fallback IME anchor rectangle inside `element_bounds` when no terminal
/// cursor rect is active (e.g. while a modal, settings tab, or plugin input owns focus).
pub(crate) fn fallback_ime_bounds(element_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let w = f32::from(element_bounds.size.width).max(1.0);
    let h = f32::from(element_bounds.size.height).max(1.0);
    let anchor_x = f32::from(element_bounds.origin.x) + w * 0.5;
    let anchor_y = f32::from(element_bounds.origin.y) + (h * 0.3).min(80.0);
    Bounds::new(point(px(anchor_x), px(anchor_y)), size(px(2.0), px(20.0)))
}

/// Renders a crisp floating inline IME preedit composition pill anchored at the active cursor
/// rect (when available) or top-center below the titlebar for modal/plugin inputs.
pub(crate) fn render_ime_preedit_overlay(
    marked_text: &str,
    cursor_anchor: Option<Bounds<Pixels>>,
    viewport: Size<Pixels>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let vp_w = f32::from(viewport.width).max(120.0);
    let vp_h = f32::from(viewport.height).max(80.0);

    let anchored_pos = cursor_anchor.map(|rect| {
        let raw_x = f32::from(rect.origin.x);
        let raw_y = f32::from(rect.origin.y);
        let x = raw_x.clamp(8.0, (vp_w - 96.0).max(8.0));
        let y = raw_y.clamp(8.0, (vp_h - 32.0).max(8.0));
        (x, y)
    });
    let max_pill_w = anchored_pos.map_or_else(
        || (vp_w - 24.0).max(80.0),
        |(x, _)| (vp_w - x - 8.0).max(60.0),
    );

    let pill = div()
        .relative()
        .overflow_hidden()
        .px(px(7.0))
        .py(px(2.0))
        .pb(px(4.0))
        .rounded(px(4.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.border)
        .text_size(ui_rem(13.0))
        .text_color(theme.text)
        .whitespace_nowrap()
        .max_w(px(max_pill_w))
        .truncate()
        .shadow_md()
        .child(marked_text.to_string())
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.0))
                .bg(theme.accent),
        );

    if let Some((x, y)) = anchored_pos {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .child(pill)
            .into_any_element()
    } else {
        div()
            .absolute()
            .top(px(48.0))
            .left_0()
            .right_0()
            .flex()
            .flex_row()
            .justify_center()
            .child(pill)
            .into_any_element()
    }
}

impl PawshWorkbench {
    pub fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // -0. Escape during an active tab/group drag cancels the drag and clears previews cleanly.
        if self.layout.active_tab_drag.is_some()
            && event.keystroke.key == "escape"
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.platform
        {
            self.cancel_active_tab_drag(cx);
            let _ = cx.stop_active_drag(window);
            cx.stop_propagation();
            return;
        }

        // -1.8 Blocking Project Workspace Trust modal (`P5.1`)
        if self.overlays.workspace_trust_modal.is_some() {
            self.handle_workspace_trust_key_down(event, window, cx);
            return;
        }

        // -1.7 Blocking Save Launch Config modal (`P5.1`)
        if self.overlays.save_launch_config_modal.is_some() {
            self.handle_save_launch_config_key_down(event, window, cx);
            return;
        }

        // -1.6 Blocking Manage Launch Configs modal (`P5.1`)
        if self.overlays.manage_launch_configs_open {
            self.handle_manage_launch_configs_key_down(event, window, cx);
            return;
        }

        // -1.55 Blocking Settings Import Preview / Reset All Settings confirmation modals (`P6.4`)
        if self.overlays.settings_bundle_ui.import_preview.is_some() {
            self.handle_settings_import_modal_key_down(event, window, cx);
            return;
        }
        if self.overlays.settings_bundle_ui.reset_confirm_open {
            self.handle_settings_reset_modal_key_down(event, window, cx);
            return;
        }

        // -1.5 Blocking Clear Command History confirmation modal
        if self.overlays.clear_history_confirm_open {
            self.handle_clear_history_confirm_key_down(event, window, cx);
            return;
        }

        // -1.25 Blocking Ctrl+R Command History fuzzy search modal
        if self.overlays.history_overlay.is_some() {
            self.handle_history_overlay_key_down(event, window, cx);
            return;
        }

        // -1.12 Blocking External Plugin Install & Permission Approval modal (`P6.1`)
        if self.state.plugins_ui.browser.pending_approval.is_some() {
            self.handle_plugin_permission_modal_key_down(event, window, cx);
            return;
        }

        // -1.1 Blocking Pawsh MCP Server tool approval modal (`P3.4`) intercepts ALL keystrokes
        //      and NEVER approves on accidental unfocused Enter/Space (must explicitly focus Approve).
        if self.overlays.mcp_approval_pending.is_some() {
            let ks = &event.keystroke;
            let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
            if ks.key == "escape" && no_cmd_mods {
                self.handle_mcp_approval_action(McpApprovalAction::Deny, window, cx);
                cx.stop_propagation();
                return;
            }
            if ks.key == "tab" && no_cmd_mods {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                cx.notify();
                cx.stop_propagation();
                return;
            }
            let focused_node = self.overlays.a11y.focus_manager().focused();
            if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
                match focused_node {
                    Some(A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK) => {
                        self.handle_mcp_approval_action(
                            McpApprovalAction::ToggleConfirmCheckbox,
                            window,
                            cx,
                        );
                    }
                    Some(A11Y_NODE_MCP_APPROVAL_DENY) => {
                        self.handle_mcp_approval_action(McpApprovalAction::Deny, window, cx);
                    }
                    Some(A11Y_NODE_MCP_APPROVAL_APPROVE)
                        if self
                            .overlays
                            .mcp_approval_pending
                            .as_ref()
                            .is_some_and(super::mcp_approval::PendingMcpApproval::can_approve) =>
                    {
                        self.handle_mcp_approval_action(McpApprovalAction::Approve, window, cx);
                    }
                    _ => {}
                }
            }
            cx.stop_propagation();
            return;
        }

        // -1.05 Blocking in-band ZMODEM / trzsz file transfer modal intercepts all keystrokes
        //       so interactive typing never leaks into the hijacked binary protocol stream.
        if self.sessions.active_transfer.is_some() {
            let ks = &event.keystroke;
            let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
            if ks.key == "escape" && no_cmd_mods {
                self.handle_transfer_modal_action(TransferModalAction::Cancel, window, cx);
                cx.stop_propagation();
                return;
            }
            if ks.key == "tab" && no_cmd_mods {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                cx.notify();
                cx.stop_propagation();
                return;
            }
            let focused_node = self.overlays.a11y.focus_manager().focused();
            if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
                match focused_node {
                    Some(A11Y_NODE_TRANSFER_CHOOSE) => {
                        self.handle_transfer_modal_action(
                            TransferModalAction::ChooseFiles,
                            window,
                            cx,
                        );
                    }
                    Some(A11Y_NODE_TRANSFER_CANCEL) => {
                        self.handle_transfer_modal_action(TransferModalAction::Cancel, window, cx);
                    }
                    _ => {}
                }
            }
            cx.stop_propagation();
            return;
        }

        // -1. Blocking dangerous-command confirmation modal (`P0.5`) intercepts ALL keystrokes
        //     before IME/terminal routing so nothing leaks into protected PROD/STAGING sessions.
        if self.overlays.command_guard_pending.is_some() {
            let ks = &event.keystroke;
            let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
            if ks.key == "escape" && no_cmd_mods {
                self.handle_command_guard_action(CommandGuardAction::Cancel, window, cx);
                cx.stop_propagation();
                return;
            }
            if ks.key == "tab" && no_cmd_mods {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                cx.notify();
                cx.stop_propagation();
                return;
            }
            let focused_node = self.overlays.a11y.focus_manager().focused();
            if ks.key == "enter" && no_cmd_mods {
                match focused_node {
                    Some(A11Y_NODE_COMMAND_GUARD_CLEAR) => {
                        self.handle_command_guard_action(
                            CommandGuardAction::CancelAndClearLine,
                            window,
                            cx,
                        );
                    }
                    Some(A11Y_NODE_COMMAND_GUARD_CANCEL) => {
                        self.handle_command_guard_action(CommandGuardAction::Cancel, window, cx);
                    }
                    _ => {
                        if self
                            .overlays
                            .command_guard_pending
                            .as_ref()
                            .is_some_and(super::command_guard::PendingCommandGuard::can_execute)
                        {
                            self.handle_command_guard_action(
                                CommandGuardAction::Execute,
                                window,
                                cx,
                            );
                        }
                    }
                }
                cx.stop_propagation();
                return;
            }
            if ks.key == "space"
                && no_cmd_mods
                && !ks.modifiers.shift
                && matches!(
                    focused_node,
                    Some(
                        A11Y_NODE_COMMAND_GUARD_CLEAR
                            | A11Y_NODE_COMMAND_GUARD_CANCEL
                            | A11Y_NODE_COMMAND_GUARD_EXECUTE
                    )
                )
            {
                match focused_node {
                    Some(A11Y_NODE_COMMAND_GUARD_CLEAR) => {
                        self.handle_command_guard_action(
                            CommandGuardAction::CancelAndClearLine,
                            window,
                            cx,
                        );
                    }
                    Some(A11Y_NODE_COMMAND_GUARD_CANCEL) => {
                        self.handle_command_guard_action(CommandGuardAction::Cancel, window, cx);
                    }
                    Some(A11Y_NODE_COMMAND_GUARD_EXECUTE)
                        if self.overlays.command_guard_pending.as_ref().is_some_and(
                            super::command_guard::PendingCommandGuard::can_execute,
                        ) =>
                    {
                        self.handle_command_guard_action(CommandGuardAction::Execute, window, cx);
                    }
                    _ => {}
                }
                cx.stop_propagation();
                return;
            }
            let wants_typed = self
                .overlays
                .command_guard_pending
                .as_ref()
                .is_some_and(|p| {
                    !p.blocked
                        && p.require_typed_confirmation
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty())
                });
            let input_focused =
                focused_node.is_none() || focused_node == Some(A11Y_NODE_COMMAND_GUARD_INPUT);
            if wants_typed && input_focused {
                if should_delegate_key_down_to_input_handler_with_option_compose(
                    event,
                    cfg!(target_os = "macos"),
                ) {
                    return;
                }
                let mut text_changed = false;
                if let Some(pending) = self.overlays.command_guard_pending.as_mut() {
                    match pending.typed_input.handle_keystroke(ks, cx, false) {
                        TextEditOutcome::TextChanged => {
                            text_changed = true;
                            cx.notify();
                        }
                        TextEditOutcome::SelectionChanged => {
                            cx.notify();
                        }
                        TextEditOutcome::Ignored => {}
                    }
                }
                if text_changed {
                    self.sync_command_guard_a11y_scope_entries();
                }
            }
            cx.stop_propagation();
            return;
        }

        // 0. Blocking close-window confirmation modal intercepts ALL keystrokes (including
        //    printable characters before EntityInputHandler delegation) so nothing leaks into
        //    running terminal shells.
        if self.overlays.close_confirm_open {
            let ks = &event.keystroke;
            let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
            if ks.key == "escape" && no_cmd_mods {
                self.cancel_close_confirm(cx);
            } else if ks.key == "tab" && no_cmd_mods {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                cx.notify();
            } else if ks.key == "space" && no_cmd_mods && !ks.modifiers.shift {
                match self.overlays.a11y.focus_manager().focused() {
                    Some(A11Y_NODE_CLOSE_CONFIRM_REMEMBER) => {
                        self.overlays.close_confirm_remember =
                            !self.overlays.close_confirm_remember;
                        cx.notify();
                    }
                    Some(A11Y_NODE_CLOSE_CONFIRM_CANCEL) => {
                        self.cancel_close_confirm(cx);
                    }
                    Some(A11Y_NODE_CLOSE_CONFIRM_CONFIRM) => {
                        self.confirm_window_close(window, cx);
                    }
                    _ => {}
                }
            } else if ks.key == "enter" && no_cmd_mods {
                if self.overlays.a11y.focus_manager().focused()
                    == Some(A11Y_NODE_CLOSE_CONFIRM_CANCEL)
                {
                    self.cancel_close_confirm(cx);
                } else {
                    self.confirm_window_close(window, cx);
                }
            }
            cx.stop_propagation();
            return;
        }

        // 0.5 Interactive Keybinding Recorder (`P0.2`) intercepts ANY keystroke BEFORE printable
        //     IME delegation so both modified chords (`Ctrl+Alt+K`) and single keys (`F3`) record.
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_KEYBINDINGS
            && let Some(action_id) = self.state.keybindings_ui.recording_action_id.clone()
        {
            let ks = &event.keystroke;
            if ks.key == "escape"
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && !ks.modifiers.platform
            {
                self.handle_core_keybindings_action(
                    CoreKeybindingsAction::CancelRecording,
                    window,
                    cx,
                );
                cx.stop_propagation();
                return;
            }
            if let Some(chord) = format_gpui_keystroke_as_chord(ks) {
                self.handle_core_keybindings_action(
                    CoreKeybindingsAction::CommitChord { action_id, chord },
                    window,
                    cx,
                );
            }
            cx.stop_propagation();
            return;
        }

        // Hardware key fast-path for focused graphical remote desktop panes (VNC/RDP):
        // preserves exact XT scancode + X11 keysym press/release symmetry for ASCII keys
        // while keeping CJK IME composition (`prefer_character_input` / non-ASCII / preedit)
        // and active plugin sidebar inputs working cleanly.
        if !self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.active_popover.is_none()
            && self.layout.ime_marked_text.is_empty()
            && !event.prefer_character_input
            && should_delegate_key_down_to_input_handler(event)
            && let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned()
            && let Some(key_char) = event.keystroke.key_char.as_deref()
            && key_char.is_ascii()
        {
            let plugin_consumed =
                self.with_input_view(false, window, cx, |ui_ext, view, _window, _cx| {
                    ui_ext.handle_text_input(key_char, view)
                });
            if let Some(actions) = plugin_consumed {
                cx.stop_propagation();
                self.dispatch_host_actions(actions, window, cx);
                return;
            }
            if desktop.update(cx, |p, cx| p.send_key_down(event, cx)) {
                cx.stop_propagation();
                return;
            }
        }

        // Delegate printable character typing and IME/dead-key compositions (including macOS
        // Option-composed characters like `@`, `€`, `{`, `}` when Option-as-Alt is disabled for
        // that Option key, or whenever a UI modal/settings/plugin input owns focus) to GPUI's
        // EntityInputHandler WITHOUT stopping propagation so each character commits once.
        let key_policy = KeyInputPolicy::for_keystroke_on_current_platform(
            self.state.config.terminal.option_as_alt,
            event.keystroke.modifiers.alt,
        );
        let active_is_desktop = self
            .state
            .active_pane_and_session()
            .is_some_and(|(pid, _)| self.sessions.desktop_pane_views.contains_key(&pid));
        let allow_alt_compose = if self.state.settings_open
            || self.overlays.profile_editor.is_some()
            || self.state.active_overlay.is_some()
            || self.state.active_popover.is_some()
        {
            cfg!(target_os = "macos")
        } else if active_is_desktop {
            false
        } else {
            key_policy.is_macos && !key_policy.treats_alt_as_meta()
        };
        if should_delegate_key_down_to_input_handler_with_option_compose(event, allow_alt_compose) {
            return;
        }

        let ks = &event.keystroke;

        // Cancel active IME preedit composition cleanly on Escape.
        if !self.layout.ime_marked_text.is_empty() && ks.key == "escape" {
            self.layout.ime_marked_text.clear();
            self.layout.ime_marked_selected_utf16 = 0..0;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // 0.72 Local Terminal Profile Appearance editor modal intercepts all keys cleanly,
        //      routing Tab/Shift+Tab through `FOCUS_SCOPE_PROFILE_EDITOR` with visible focus rings.
        if self.overlays.profile_editor.is_some() {
            let no_cmd = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
            if ks.key == "tab" && no_cmd {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                let next_focus = self.overlays.a11y.focus_manager().focused();
                if let Some(ed) = self.overlays.profile_editor.as_mut() {
                    ed.focused_a11y_node = next_focus;
                    if next_focus != Some(A11Y_NODE_PROFILE_EDITOR_CONTENT) {
                        ed.focused_field = None;
                    }
                }
                cx.notify();
                cx.stop_propagation();
                return;
            }
            let focused_node = self.overlays.a11y.focus_manager().focused();
            if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift))
                && no_cmd
                && matches!(
                    focused_node,
                    Some(A11Y_NODE_PROFILE_EDITOR_CANCEL | A11Y_NODE_PROFILE_EDITOR_SAVE)
                )
            {
                if focused_node == Some(A11Y_NODE_PROFILE_EDITOR_CANCEL) {
                    self.close_profile_appearance_editor(cx);
                } else {
                    self.handle_profile_editor_action(
                        crate::core_settings::CoreProfileEditorAction::Save,
                        window,
                        cx,
                    );
                }
                cx.stop_propagation();
                return;
            }
            if let Some(outcome) = self
                .overlays
                .profile_editor
                .as_mut()
                .map(|ed| ed.handle_key_down(ks, cx))
            {
                match outcome {
                    crate::core_settings::ProfileEditorKeyOutcome::Cancel => {
                        self.close_profile_appearance_editor(cx);
                    }
                    crate::core_settings::ProfileEditorKeyOutcome::Save => {
                        self.handle_profile_editor_action(
                            crate::core_settings::CoreProfileEditorAction::Save,
                            window,
                            cx,
                        );
                    }
                    crate::core_settings::ProfileEditorKeyOutcome::Consumed => {
                        cx.notify();
                    }
                    crate::core_settings::ProfileEditorKeyOutcome::Ignored => {}
                }
            }
            cx.stop_propagation();
            return;
        }

        // 0.75 Global Preferences search shortcut (`Ctrl+F` on Win/Linux, `Cmd+F` on macOS)
        if self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.active_popover.is_none()
            && ks.key == "f"
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && ((cfg!(target_os = "macos") && ks.modifiers.platform && !ks.modifiers.control)
                || (!cfg!(target_os = "macos") && ks.modifiers.control && !ks.modifiers.platform))
        {
            self.handle_core_settings_search_action(
                CoreSettingsSearchAction::FocusSearch { select_all: true },
                window,
                cx,
            );
            cx.stop_propagation();
            return;
        }

        // 0.8 Core Preferences global search input captures editing, navigation, Enter, and Escape
        if self.state.settings_open
            && self.state.settings_search_ui.search_focused
            && self.handle_core_settings_search_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }

        // 1. Core Preferences -> Terminal inputs & Keybindings search input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
            && self.handle_core_font_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_features_focused
            && self.handle_core_font_features_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.audio_bell_path_focused
            && self.handle_core_audio_bell_path_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.term_focused
            && self.handle_core_term_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.word_separators_focused
            && self.handle_core_word_separators_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.log_dir_focused
            && self.handle_core_log_dir_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.working_dir_focused
            && self.handle_core_working_dir_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.history_exclude_focused
            && self.handle_core_history_exclude_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_KEYBINDINGS
            && self.state.keybindings_ui.search_focused
            && self.handle_core_keybindings_search_key(ks, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.search_focused
            && self.handle_core_plugins_search_key(ks, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.browser.has_focused_input()
            && self.handle_plugin_browser_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if !self.state.settings_open && self.handle_external_drawer_input_key(ks, cx) {
            cx.stop_propagation();
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_WORKSPACE
            && (self.state.workspace_ui.width_focused || self.state.workspace_ui.height_focused)
            && self.handle_core_workspace_size_input_key(ks, window, cx)
        {
            cx.stop_propagation();
            return;
        }

        // 1.9 Native Back shortcut (Cmd+[ on macOS, Alt+Left on all platforms) returns from a
        //     drilled-in Sub-menu topic back to its category overview. Runs BEFORE plugin input
        //     handlers so focused plugin inputs inside a drilled sub-section never swallow Back.
        if self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.config.ui.settings_layout_mode.is_sub_menu()
            && !(self.state.settings_search_ui.has_active_query()
                && self.state.settings_search_ui.showing_results)
        {
            let is_alt_left = ks.modifiers.alt
                && !ks.modifiers.control
                && !ks.modifiers.platform
                && !ks.modifiers.shift
                && ks.key == "left";
            let is_cmd_bracket = cfg!(target_os = "macos")
                && ks.modifiers.platform
                && !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.shift
                && ks.key == "[";
            if is_alt_left || is_cmd_bracket {
                let effective = resolve_active_settings_tab(
                    &self.state.active_settings_tab,
                    &self.services.ui_extensions,
                );
                if self
                    .state
                    .settings_search_ui
                    .active_sub_section_for_tab(effective)
                    .is_some()
                {
                    self.exit_settings_sub_section(cx);
                    cx.stop_propagation();
                    return;
                }
            }
        }

        // 2. Active plugin UI keyboard handlers (modals, command palette, sidebar filter, settings tabs)
        let plugin_handled = self.with_input_view(true, window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_key_down(ks, view, window, cx)
        });
        if let Some(actions) = plugin_handled {
            cx.stop_propagation();
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 2.5 Modal focus-trap Tab / Shift+Tab / Arrow / Enter / Space traversal for Preferences
        //     and Plugin Z5 overlays.
        if (self.state.active_overlay.is_some() || self.state.settings_open)
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            if ks.key == "tab" {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if self.state.settings_open && self.state.active_overlay.is_none() {
                let focused_node = self.overlays.a11y.focus_manager().focused();
                if focused_node == Some(A11Y_NODE_SETTINGS_CLOSE)
                    && (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift))
                {
                    self.set_settings_open(false, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if focused_node == Some(A11Y_NODE_SETTINGS_NAV)
                    && matches!(ks.key.as_str(), "up" | "down" | "home" | "end")
                {
                    let tabs = ordered_settings_tabs(&self.services.ui_extensions);
                    if !tabs.is_empty() {
                        let cur = resolve_active_settings_tab(
                            &self.state.active_settings_tab,
                            &self.services.ui_extensions,
                        );
                        let cur_idx = tabs.iter().position(|&s| s == cur).unwrap_or(0);
                        let next_idx = match ks.key.as_str() {
                            "up" => (cur_idx + tabs.len() - 1) % tabs.len(),
                            "down" => (cur_idx + 1) % tabs.len(),
                            "home" => 0,
                            "end" => tabs.len() - 1,
                            _ => cur_idx,
                        };
                        let next_slug = tabs[next_idx].to_string();
                        self.open_settings_tab(next_slug, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                }
            }
        }

        // 3. Global Escape closes inline pane context menu -> popovers -> modal overlays -> settings cleanly.
        if ks.key == "escape"
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            if let Some((pane_id, _)) = self.state.active_pane_and_session() {
                if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
                    && pane.update(
                        cx,
                        crate::terminal_pane::TerminalPaneView::dismiss_context_menu,
                    )
                {
                    cx.stop_propagation();
                    return;
                }
                if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned()
                    && desktop.update(cx, crate::desktop_pane::DesktopPaneView::dismiss_popups)
                {
                    cx.stop_propagation();
                    return;
                }
            }
            if self.state.active_popover.is_some() {
                cx.stop_propagation();
                self.set_active_popover(None, cx);
                cx.notify();
                return;
            }
            if self.state.active_overlay.is_some() {
                cx.stop_propagation();
                self.set_active_overlay(None, cx);
                cx.notify();
                return;
            }
            if self.state.settings_open {
                cx.stop_propagation();
                self.set_settings_open(false, cx);
                cx.notify();
                return;
            }
        }

        // Do not leak terminal keystrokes while a blocking modal overlay or Preferences modal is displayed.
        if self.state.active_overlay.is_some() || self.state.settings_open {
            cx.stop_propagation();
            return;
        }

        // 3.25 In-pane multi-line paste confirmation modal focus-trap Tab / Shift+Tab / Enter / Space traversal.
        if let Some((pane_id, _)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
            && pane.read(cx).has_pending_paste()
            && !pane.read(cx).is_paste_editing()
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.platform
        {
            if ks.key == "tab" {
                let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                    shift: ks.modifiers.shift,
                });
                let next_focus = self.overlays.a11y.focus_manager().focused();
                pane.update(cx, |p, cx| p.set_paste_focused_a11y_node(next_focus, cx));
                cx.stop_propagation();
                return;
            }
            if ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift) {
                match self.overlays.a11y.focus_manager().focused() {
                    Some(A11Y_NODE_PASTE_CONFIRM_CANCEL) => {
                        let _ = pane.update(
                            cx,
                            crate::terminal_pane::TerminalPaneView::cancel_pending_paste,
                        );
                        cx.stop_propagation();
                        return;
                    }
                    Some(A11Y_NODE_PASTE_CONFIRM_SINGLE) => {
                        let _ = pane.update(
                            cx,
                            crate::terminal_pane::TerminalPaneView::confirm_pending_paste_single_line,
                        );
                        cx.stop_propagation();
                        return;
                    }
                    Some(A11Y_NODE_PASTE_CONFIRM_PASTE) => {
                        let _ = pane.update(
                            cx,
                            crate::terminal_pane::TerminalPaneView::confirm_pending_paste,
                        );
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
            }
        }

        // 3.5 Terminal clipboard shortcuts (local PTY & SSH):
        //     - Smart Ctrl+C (Win/Linux): copies & clears active selection; sends SIGINT when empty.
        //     - Configurable Ctrl+V (Win/Linux): pastes clipboard on primary screen (preserves
        //       raw Ctrl+V inside alt-screen TUIs such as vim/nvim).
        //     - Ctrl+Insert: copy active selection; Shift+Insert: paste clipboard.
        if let Some((pane_id, session_id)) = self.state.active_pane_and_session()
            && let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
        {
            let m = &ks.modifiers;
            let key_lower = ks.key.as_str();

            #[cfg(not(target_os = "macos"))]
            if m.control
                && !m.alt
                && !m.shift
                && !m.platform
                && key_lower.eq_ignore_ascii_case("c")
                && self.state.config.terminal.smart_ctrl_c
                && !pane.read(cx).is_vi_mode()
                && pane.read(cx).has_selection()
                && let Some(text) = pane.update(
                    cx,
                    crate::terminal_pane::TerminalPaneView::copy_selection_and_clear,
                )
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.stop_propagation();
                return;
            }

            #[cfg(not(target_os = "macos"))]
            if m.control
                && !m.alt
                && !m.shift
                && !m.platform
                && key_lower.eq_ignore_ascii_case("v")
                && self.state.config.terminal.ctrl_v_paste
                && !pane.read(cx).in_alt_screen()
                && !pane.read(cx).is_vi_mode()
            {
                cx.stop_propagation();
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    let should_arm_paste = !pane.read(cx).pane_in_mode()
                        && !pane.read(cx).bracketed_paste_enabled()
                        && text.contains(['\r', '\n'])
                        && self.should_capture_non_osc133_prompt_history(session_id);
                    let armed = should_arm_paste
                        && pane
                            .read(cx)
                            .arm_prompt_command_capture(text.starts_with(' '));
                    let paste_ev = TerminalInputEvent::Paste(text.clone());
                    pane.update(cx, |p, cx| p.send_input(&paste_ev, cx));
                    if armed && pane.read(cx).has_pending_paste() {
                        pane.read(cx).cancel_prompt_command_capture();
                    }
                    self.sessions
                        .command_line_tracker
                        .push_paste(session_id, &text);
                    self.notify_intellisense_input(
                        session_id,
                        pane_id,
                        TerminalInputKind::ControlOrPaste,
                        window,
                        cx,
                    );
                }
                return;
            }

            if key_lower == "insert" && m.control && !m.alt && !m.shift && !m.platform {
                cx.stop_propagation();
                if let Some(text) = pane.read(cx).selected_text()
                    && !text.is_empty()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                return;
            }

            if key_lower == "insert" && m.shift && !m.control && !m.alt && !m.platform {
                cx.stop_propagation();
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    let should_arm_paste = !pane.read(cx).in_alt_screen()
                        && !pane.read(cx).pane_in_mode()
                        && !pane.read(cx).bracketed_paste_enabled()
                        && text.contains(['\r', '\n'])
                        && self.should_capture_non_osc133_prompt_history(session_id);
                    let armed = should_arm_paste
                        && pane
                            .read(cx)
                            .arm_prompt_command_capture(text.starts_with(' '));
                    let paste_ev = TerminalInputEvent::Paste(text.clone());
                    pane.update(cx, |p, cx| p.send_input(&paste_ev, cx));
                    if armed && pane.read(cx).has_pending_paste() {
                        pane.read(cx).cancel_prompt_command_capture();
                    }
                    self.sessions
                        .command_line_tracker
                        .push_paste(session_id, &text);
                    self.notify_intellisense_input(
                        session_id,
                        pane_id,
                        TerminalInputKind::ControlOrPaste,
                        window,
                        cx,
                    );
                }
                return;
            }
        }

        // 4. Direct passthrough to focused graphical remote desktop pane OR terminal pane
        //    (preserves Kitty `is_held` repeat events and macOS `Cmd+Shift+Space` / `Cmd+Shift+O`
        //    Vi/Hints toggles, and does NOT call workbench `cx.notify()` unless IntelliSense or
        //    Command Guard triggers!).
        if let Some((pane_id, session_id)) = self.state.active_pane_and_session() {
            if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                if desktop.update(cx, |p, cx| p.send_key_down(event, cx)) {
                    cx.stop_propagation();
                }
                return;
            }
            if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                let input_ev = key_down_to_terminal_input_with_policy(event, key_policy);
                let (pane_in_mode, in_alt_screen) = {
                    let p = pane.read(cx);
                    (
                        p.has_pending_paste() || p.is_hints_mode() || p.is_vi_mode(),
                        p.in_alt_screen(),
                    )
                };

                // P2.4 Ctrl+R Pawsh fuzzy command history overlay (primary screen only; never
                // intercepts inside alt-screen apps like vim/less/htop or when ctrl_r_mode = off).
                if !pane_in_mode
                    && !in_alt_screen
                    && self.state.config.history.ctrl_r_mode == pawsh_config::CtrlRMode::Intercept
                    && ks.modifiers.control
                    && !ks.modifiers.alt
                    && !ks.modifiers.shift
                    && !ks.modifiers.platform
                    && ks.key.eq_ignore_ascii_case("r")
                {
                    cx.stop_propagation();
                    self.open_history_search_overlay(window, cx);
                    return;
                }

                // P2.4 Fish-style ghost text acceptance (`Right` / `End` full suffix, `Alt+Right`
                // next word) ONLY when active, cursor at EOL, and NOT in alt-screen.
                if !pane_in_mode
                    && !in_alt_screen
                    && self.state.config.history.ghost_text_enabled
                    && let Some(accepted) =
                        pane.update(cx, |pane, cx| pane.try_accept_ghost_key(ks, cx))
                {
                    cx.stop_propagation();
                    self.sessions
                        .command_line_tracker
                        .push_text(session_id, &accepted);
                    self.notify_intellisense_input(
                        session_id,
                        pane_id,
                        TerminalInputKind::Text,
                        window,
                        cx,
                    );
                    return;
                }

                // P0.5 Production Dangerous-Command Protection: intercept Enter on primary screen
                // whenever an active plugin subscribes to `HookFlags::ON_COMMAND_INTERCEPT` and no
                // in-pane interactive modal/mode owns the Enter key.
                if !pane_in_mode
                    && !in_alt_screen
                    && let Some(ref ev) = input_ev
                    && is_plain_enter_input(ev)
                    && self
                        .services
                        .plugin_host
                        .hook_mask()
                        .is_active(HookFlags::ON_COMMAND_INTERCEPT)
                {
                    let prompt_line = pane
                        .read(cx)
                        .active_prompt_snapshot()
                        .map(|snap| snap.input.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            self.sessions
                                .command_line_tracker
                                .current_line(session_id)
                                .map(ToString::to_string)
                        });
                    if let Some(command) = prompt_line
                        && let Some(meta) = self.state.sessions.get(&session_id).cloned()
                    {
                        let env_style =
                            self.resolve_env_style_for_session(session_id, &meta.target);
                        let env_tag = env_style
                            .as_ref()
                            .map(|s| s.id.clone())
                            .or_else(|| meta.target.env_tag.clone());
                        let ctx = CommandExecutionContext {
                            session_id,
                            pane_id: Some(pane_id),
                            command: command.clone(),
                            cwd: meta.cwd.clone(),
                            transport_id: meta.target.transport_id.clone(),
                            session_label: meta.title.clone(),
                            env_tag,
                            from_paste: false,
                        };
                        let decision = self.services.plugin_host.evaluate_command_intercept(&ctx);
                        if !matches!(decision, CommandInterceptDecision::Allow) {
                            cx.stop_propagation();
                            self.open_command_guard_modal(
                                session_id,
                                pane_id,
                                command,
                                env_style.as_ref(),
                                meta.target.env_tag,
                                decision,
                                ev.clone(),
                                window,
                                cx,
                            );
                            return;
                        }
                    }
                }

                // Arm echo-verified non-OSC-133 prompt command capture BEFORE forwarding Enter
                // to the transport so fast local/LAN SSH echoes never race ahead of arming.
                let armed_prompt_capture = if !pane_in_mode
                    && !in_alt_screen
                    && input_ev.as_ref().is_some_and(is_plain_enter_input)
                    && self.should_capture_non_osc133_prompt_history(session_id)
                {
                    let input_started_with_space = self
                        .sessions
                        .command_line_tracker
                        .raw_current_line(session_id)
                        .is_some_and(|raw| raw.starts_with(' '));
                    pane.read(cx)
                        .arm_prompt_command_capture(input_started_with_space)
                } else {
                    false
                };

                let handled = pane.update(cx, |pane, cx| pane.send_key_down(event, cx));
                if handled {
                    cx.stop_propagation();
                    let pane_still_in_mode = {
                        let p = pane.read(cx);
                        p.has_pending_paste() || p.is_hints_mode() || p.is_vi_mode()
                    };
                    if armed_prompt_capture && (pane_in_mode || pane_still_in_mode) {
                        pane.read(cx).cancel_prompt_command_capture();
                    }
                    if !pane_in_mode
                        && !pane_still_in_mode
                        && let Some(ref ev) = input_ev
                    {
                        if is_line_cancel_control_key(ev) {
                            pane.read(cx).cancel_prompt_command_capture();
                        }
                        if !in_alt_screen && is_plain_enter_input(ev) {
                            let raw_submitted = pane
                                .read(cx)
                                .active_prompt_snapshot()
                                .map(|snap| {
                                    if snap.line_after_cursor.is_empty() {
                                        snap.input.to_string()
                                    } else {
                                        format!("{}{}", snap.input, snap.line_after_cursor)
                                    }
                                })
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| {
                                    self.sessions
                                        .command_line_tracker
                                        .raw_current_line(session_id)
                                        .map(ToString::to_string)
                                });
                            if let Some(raw_cmd) = raw_submitted {
                                let trimmed_cmd = raw_cmd.trim().to_string();
                                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                    meta.last_submitted_raw_command = Some(raw_cmd);
                                    if meta.target.is_local()
                                        && !meta.has_osc133
                                        && pawsh_core::parse_interactive_remote_command(
                                            &trimmed_cmd,
                                        )
                                        .is_some_and(
                                            |ctx| {
                                                !ctx.target_candidates.is_empty()
                                                    || !ctx.secondary_candidates.is_empty()
                                            },
                                        )
                                    {
                                        meta.last_submitted_remote_command = Some(trimmed_cmd);
                                        self.services.fg_cmd_poll_notify.notify_one();
                                    }
                                }
                            }
                        }
                        // Keep lightweight fallback command-line tracker synchronized on editing/control keys.
                        sync_command_line_tracker_for_input(
                            &mut self.sessions.command_line_tracker,
                            session_id,
                            ev,
                        );
                        self.notify_intellisense_input(
                            session_id,
                            pane_id,
                            classify_terminal_input(ev),
                            window,
                            cx,
                        );
                    }
                } else if armed_prompt_capture {
                    pane.read(cx).cancel_prompt_command_capture();
                }
            }
        }
    }

    /// Routes root-level [`KeyUpEvent`]s to the active terminal or graphical desktop pane so
    /// Kitty keyboard protocol `REPORT_EVENT_TYPES` and VNC/RDP sessions receive key releases cleanly.
    pub fn on_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
            || self.overlays.history_overlay.is_some()
            || self.overlays.clear_history_confirm_open
            || self.overlays.settings_bundle_ui.has_blocking_modal()
            || self.overlays.close_confirm_open
            || self.overlays.profile_editor.is_some()
            || self.state.settings_open
            || self.state.active_overlay.is_some()
            || self.state.active_popover.is_some()
        {
            return;
        }
        if let Some((pane_id, _)) = self.state.active_pane_and_session() {
            if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                if desktop.update(cx, |p, cx| p.send_key_up(event, cx)) {
                    cx.stop_propagation();
                }
            } else if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned()
                && pane.update(cx, |p, cx| p.send_key_up(event, cx))
            {
                cx.stop_propagation();
            }
        }
    }

    pub(super) fn notify_intellisense_input(
        &mut self,
        session_id: SessionId,
        pane_id: pawsh_core::PaneId,
        kind: TerminalInputKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                    kind,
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

    /// Routes committed text from keyboard typing or IME composition through the same 4 layers
    /// as [`Self::on_key_down`]: Core font input -> active plugins -> modal guard -> focused pane.
    pub fn handle_committed_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty()
            || self.overlays.close_confirm_open
            || self.overlays.clear_history_confirm_open
            || self.overlays.settings_bundle_ui.has_blocking_modal()
            || self.overlays.workspace_trust_modal.is_some()
            || self.overlays.manage_launch_configs_open
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.state.plugins_ui.browser.pending_approval.is_some()
        {
            return;
        }

        // -1.7 Save Launch Config modal text / IME input
        if self.overlays.save_launch_config_modal.is_some() {
            self.handle_save_launch_config_committed_text(text, cx);
            return;
        }

        // -1.5 Ctrl+R fuzzy history search query input
        if self.overlays.history_overlay.is_some() {
            self.handle_history_overlay_committed_text(text, cx);
            return;
        }

        // -1. Dangerous-command confirmation typed input
        if let Some(pending) = self.overlays.command_guard_pending.as_mut() {
            let mut changed = false;
            if !pending.blocked
                && pending
                    .require_typed_confirmation
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                && pending.typed_input.insert_single_line(text)
            {
                changed = true;
            }
            if changed {
                self.sync_command_guard_a11y_scope_entries();
                cx.notify();
            }
            return;
        }

        // -0.5. Local Terminal Profile Appearance editor modal text / IME input
        if let Some(editor) = self.overlays.profile_editor.as_mut() {
            if editor.insert_text(text) {
                cx.notify();
            }
            return;
        }

        // 0. Core Preferences global search bar captures committed text / IME first
        if self.state.settings_open && self.state.settings_search_ui.search_focused {
            if self
                .state
                .settings_search_ui
                .search_input
                .insert_single_line(text)
            {
                self.state.settings_search_ui.mark_query_changed();
                cx.notify();
            }
            return;
        }

        // 1. Core Preferences -> Terminal inputs & Keybindings search input
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_input_focused
        {
            if self.state.terminal_ui.font_input.insert_single_line(text) {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.font_features_focused
        {
            if self
                .state
                .terminal_ui
                .font_features_input
                .insert_single_line(text)
            {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.audio_bell_path_focused
        {
            if self
                .state
                .terminal_ui
                .audio_bell_path_input
                .insert_single_line(text)
            {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.term_focused
        {
            if self.state.terminal_ui.term_input.insert_single_line(text) {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.word_separators_focused
        {
            if self
                .state
                .terminal_ui
                .word_separators_input
                .insert_single_line(text)
            {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.log_dir_focused
        {
            if self
                .state
                .terminal_ui
                .log_dir_input
                .insert_single_line(text)
            {
                self.state.terminal_ui.log_dir_dirty = true;
                self.state.terminal_ui.log_dir_error = None;
                self.state.terminal_ui.log_dir_status = None;
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.working_dir_focused
        {
            if self
                .state
                .terminal_ui
                .working_dir_input
                .insert_single_line(text)
            {
                self.state.terminal_ui.working_dir_dirty = true;
                self.state.terminal_ui.working_dir_error = None;
                self.state.terminal_ui.working_dir_status = None;
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_TERMINAL
            && self.state.terminal_ui.history_exclude_focused
        {
            if self
                .state
                .terminal_ui
                .history_exclude_input
                .insert_single_line(text)
            {
                self.state.terminal_ui.history_exclude_error = None;
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_KEYBINDINGS
            && self.state.keybindings_ui.search_focused
        {
            if self
                .state
                .keybindings_ui
                .search_input
                .insert_single_line(text)
            {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.state.plugins_ui.search_focused
        {
            if self.state.plugins_ui.search_input.insert_single_line(text) {
                cx.notify();
            }
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_PLUGINS
            && self.handle_plugin_browser_committed_text(text, cx)
        {
            return;
        }
        if !self.state.settings_open && self.handle_external_drawer_committed_text(text, cx) {
            return;
        }
        if self.state.settings_open
            && self.state.active_settings_tab == TAB_WORKSPACE
            && (self.state.workspace_ui.width_focused || self.state.workspace_ui.height_focused)
        {
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                let input = if self.state.workspace_ui.width_focused {
                    &mut self.state.workspace_ui.width_input
                } else {
                    &mut self.state.workspace_ui.height_input
                };
                let selected_len = input.selection_range().map_or(0, |r| r.len());
                let remaining = 4usize.saturating_sub(input.len().saturating_sub(selected_len));
                if remaining > 0 {
                    let capped: String = digits.chars().take(remaining).collect();
                    if input.insert_str(&capped) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // 2. Active plugin UI text input handlers
        let plugin_handled =
            self.with_input_view(false, window, cx, |ui_ext, view, _window, _cx| {
                ui_ext.handle_text_input(text, view)
            });
        if let Some(actions) = plugin_handled {
            self.dispatch_host_actions(actions, window, cx);
            return;
        }

        // 3. Do not leak committed text into the terminal while a modal, popover, or Preferences is open.
        if self.state.active_overlay.is_some()
            || self.state.active_popover.is_some()
            || self.state.settings_open
        {
            if self.state.settings_open
                && self.state.active_overlay.is_none()
                && self.state.active_popover.is_none()
                && text == "/"
            {
                self.handle_core_settings_search_action(
                    CoreSettingsSearchAction::FocusSearch { select_all: true },
                    window,
                    cx,
                );
            }
            return;
        }

        // 4. Direct passthrough to the focused graphical desktop pane OR terminal pane.
        if let Some((pane_id, session_id)) = self.state.active_pane_and_session() {
            if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                desktop.read(cx).send_committed_text(text);
                window.invalidate_character_coordinates();
                return;
            }
            if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                let (pane_in_mode, in_alt_screen) = {
                    let p = pane.read(cx);
                    (
                        p.has_pending_paste() || p.is_hints_mode() || p.is_vi_mode(),
                        p.in_alt_screen(),
                    )
                };
                if !pane_in_mode && !in_alt_screen {
                    self.sessions
                        .command_line_tracker
                        .push_text(session_id, text);
                }
                pane.update(cx, |pane, cx| {
                    pane.send_committed_text(text, cx);
                });

                if !pane_in_mode
                    && !in_alt_screen
                    && self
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
                            kind: TerminalInputKind::Text,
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

    fn ensure_settings_search_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.state.settings_search_ui.query_trimmed();
        let scope = self.state.settings_search_ui.scope;
        if query.is_empty() {
            return;
        }
        let cache_ok = self
            .state
            .settings_search_ui
            .cached_results()
            .is_some_and(|r| r.query == query && r.scope == scope);
        if cache_ok {
            return;
        }
        let search_ui = &self.state.settings_search_ui;
        let kb_cfg = &self.state.config.keybindings;
        let kb_conflicts = &self.services.cached_keybinding_conflicts;
        let ws_cfg = &self.state.config.workspace;
        let win_cfg = &self.state.config.window;
        let ui_cfg = &self.state.config.ui;
        let log_cfg = &self.state.config.logging;
        let log_dir = self.services.log_runtime.log_dir();
        let profiles = &self.state.local_profiles;
        let upd_snap = self.services.updater.snapshot();
        let upd_cfg = &self.state.config.update;

        let active_settings_tab = resolve_active_settings_tab(
            &self.state.active_settings_tab,
            &self.services.ui_extensions,
        )
        .to_string();
        let active_settings_sub_section = self
            .state
            .settings_search_ui
            .active_sub_section_for_tab(&active_settings_tab)
            .map(|sub| sub.slug().to_string());
        let settings_highlight_anchor = self
            .state
            .settings_search_ui
            .highlighted_target
            .as_ref()
            .filter(|h| h.tab_id == active_settings_tab)
            .map(|h| h.anchor_id.clone());
        let view = pawsh_ui::WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.chrome.theme,
            motion: &self.chrome.motion,
            i18n: &self.chrome.cached_i18n,
            system_tone: self.chrome.system_tone,
            system_accent: self.chrome.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs: &self.chrome.cached_tab_summaries,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(p, _)| p),
            active_session: self.chrome.cached_active_session.as_ref(),
            active_cursor: None,
            active_env_style: None,
            all_sessions: &self.chrome.cached_all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: Some(active_settings_tab.as_str()),
            active_settings_sub_section: active_settings_sub_section.as_deref(),
            settings_highlight_anchor: settings_highlight_anchor.as_deref(),
            mcp_server_enabled: self.state.workspace_ui.mcp_server_enabled,
            reduce_motion: cx.reduce_motion(),
            commands: self.services.plugin_host.commands(),
            quick_connect: self.services.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.chrome.cached_plugin_descriptors,
            services: self.services.plugin_host.services(),
        };
        let ctx = crate::core_settings::search::make_search_context(
            &view,
            &self.services.ui_extensions,
            kb_cfg,
            kb_conflicts,
            ws_cfg,
            win_cfg,
            ui_cfg,
            log_cfg,
            &log_dir,
            profiles,
            &upd_snap,
            upd_cfg,
        );
        let _ = search_ui.evaluate(&ctx);
    }

    fn handle_core_settings_search_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .settings_search_ui
            .search_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged => {
                self.state.settings_search_ui.mark_query_changed();
                cx.notify();
                return true;
            }
            TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }

        let no_mods = !ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt;
        let is_ctrl_n =
            ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform && ks.key == "n";
        let is_ctrl_p =
            ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform && ks.key == "p";

        if self.state.settings_search_ui.showing_results
            && self.state.settings_search_ui.has_active_query()
        {
            if (no_mods && ks.key == "down") || is_ctrl_n {
                self.ensure_settings_search_results(window, cx);
                self.state.settings_search_ui.step_selection(1);
                cx.notify();
                return true;
            }
            if (no_mods && ks.key == "up") || is_ctrl_p {
                self.ensure_settings_search_results(window, cx);
                self.state.settings_search_ui.step_selection(-1);
                cx.notify();
                return true;
            }
        }

        if no_mods && ks.key == "enter" && self.state.settings_search_ui.has_active_query() {
            if self.state.settings_search_ui.showing_results {
                self.ensure_settings_search_results(window, cx);
                if let Some(target) = self.state.settings_search_ui.selected_jump_target() {
                    self.handle_core_settings_search_action(
                        CoreSettingsSearchAction::ActivateResult(target),
                        window,
                        cx,
                    );
                }
            } else {
                self.state.settings_search_ui.showing_results = true;
                self.state.settings_search_ui.results_scroll_dirty.set(true);
                cx.notify();
            }
            return true;
        }

        if no_mods && ks.key == "escape" {
            if self.state.settings_search_ui.has_active_query() {
                self.handle_core_settings_search_action(
                    CoreSettingsSearchAction::ClearSearch,
                    window,
                    cx,
                );
            } else {
                self.state.settings_search_ui.clear_input_focus();
                cx.notify();
            }
            return true;
        }

        false
    }

    fn handle_core_font_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .font_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }

        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.font_input_focused = false;
                self.state.terminal_ui.font_input.collapse_selection();
                cx.notify();
                true
            }
            "enter" => {
                let pending = self.state.terminal_ui.font_input.text().trim().to_string();
                if pending.is_empty() {
                    self.state.terminal_ui.font_input_focused = false;
                    self.state.terminal_ui.font_input.collapse_selection();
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
            _ => false,
        }
    }

    fn handle_core_font_features_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .font_features_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.font_features_focused = false;
                self.state
                    .terminal_ui
                    .font_features_input
                    .collapse_selection();
                cx.notify();
                true
            }
            "enter" => {
                let parsed =
                    parse_font_features_list(self.state.terminal_ui.font_features_input.text());
                self.state.terminal_ui.font_features_focused = false;
                self.state
                    .terminal_ui
                    .font_features_input
                    .collapse_selection();
                self.handle_terminal_advanced_action(
                    &TerminalAdvancedAction::SetFontFeatures(parsed),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_audio_bell_path_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .audio_bell_path_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.audio_bell_path_focused = false;
                self.state
                    .terminal_ui
                    .audio_bell_path_input
                    .collapse_selection();
                cx.notify();
                true
            }
            "enter" => {
                let raw = self
                    .state
                    .terminal_ui
                    .audio_bell_path_input
                    .text()
                    .trim()
                    .to_string();
                self.state.terminal_ui.audio_bell_path_focused = false;
                self.state
                    .terminal_ui
                    .audio_bell_path_input
                    .collapse_selection();
                let mode = if raw.is_empty() {
                    AudioBellMode::System
                } else {
                    AudioBellMode::Custom(std::path::PathBuf::from(raw))
                };
                self.handle_terminal_advanced_action(
                    &TerminalAdvancedAction::SetAudioBellMode(mode),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_term_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .term_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.term_focused = false;
                self.state.terminal_ui.term_input = pawsh_components::TextEditState::new(
                    self.state.config.terminal.effective_term(),
                );
                cx.notify();
                true
            }
            "enter" => {
                let raw = self.state.terminal_ui.term_input.text().to_string();
                self.state.terminal_ui.term_focused = false;
                self.state.terminal_ui.term_input.collapse_selection();
                self.handle_terminal_advanced_action(
                    &TerminalAdvancedAction::SetTerm(raw),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_word_separators_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .word_separators_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.word_separators_focused = false;
                self.state.terminal_ui.word_separators_input = pawsh_components::TextEditState::new(
                    self.state.config.terminal.word_separators.clone(),
                );
                cx.notify();
                true
            }
            "enter" => {
                let raw = self
                    .state
                    .terminal_ui
                    .word_separators_input
                    .text()
                    .to_string();
                self.state.terminal_ui.word_separators_focused = false;
                self.state
                    .terminal_ui
                    .word_separators_input
                    .collapse_selection();
                self.handle_terminal_advanced_action(
                    &TerminalAdvancedAction::SetWordSeparators(raw),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_log_dir_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .log_dir_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged => {
                self.state.terminal_ui.log_dir_dirty = true;
                self.state.terminal_ui.log_dir_error = None;
                self.state.terminal_ui.log_dir_status = None;
                cx.notify();
                return true;
            }
            TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.log_dir_focused = false;
                self.state.terminal_ui.log_dir_input.collapse_selection();
                self.state
                    .terminal_ui
                    .sync_inputs_from_logging(&self.state.config.logging);
                self.state.terminal_ui.log_dir_error = self.format_log_dir_fallback_warning();
                cx.notify();
                true
            }
            "enter" => {
                let normalized = pawsh_config::LogConfig::normalize_log_dir(
                    self.state.terminal_ui.log_dir_input.text(),
                );
                self.state.terminal_ui.log_dir_focused = false;
                self.state.terminal_ui.log_dir_input.collapse_selection();
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetLogDir(normalized),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_history_exclude_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .history_exclude_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged => {
                self.state.terminal_ui.history_exclude_error = None;
                cx.notify();
                return true;
            }
            TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.history_exclude_focused = false;
                self.state
                    .terminal_ui
                    .history_exclude_input
                    .collapse_selection();
                cx.notify();
                true
            }
            "enter" => {
                let raw = self
                    .state
                    .terminal_ui
                    .history_exclude_input
                    .text()
                    .trim()
                    .to_string();
                if !raw.is_empty() {
                    self.handle_terminal_advanced_action(
                        &TerminalAdvancedAction::AddHistoryExcludePattern(raw),
                        window,
                        cx,
                    );
                }
                true
            }
            _ => false,
        }
    }

    fn handle_core_working_dir_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .terminal_ui
            .working_dir_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged => {
                self.state.terminal_ui.working_dir_dirty = true;
                self.state.terminal_ui.working_dir_error = None;
                self.state.terminal_ui.working_dir_status = None;
                cx.notify();
                return true;
            }
            TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.terminal_ui.working_dir_focused = false;
                self.state
                    .terminal_ui
                    .working_dir_input
                    .collapse_selection();
                self.state.terminal_ui.working_dir_error = None;
                self.state
                    .terminal_ui
                    .sync_inputs_from_terminal(&self.state.config.terminal);
                cx.notify();
                true
            }
            "enter" => {
                let normalized = pawsh_config::TerminalSettings::normalize_working_dir(
                    self.state.terminal_ui.working_dir_input.text(),
                );
                self.state.terminal_ui.working_dir_focused = false;
                self.state
                    .terminal_ui
                    .working_dir_input
                    .collapse_selection();
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetDefaultWorkingDir(normalized),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    fn handle_core_keybindings_search_key(
        &mut self,
        ks: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        match self
            .state
            .keybindings_ui
            .search_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        if ks.key == "escape" {
            if self.state.keybindings_ui.search_input.text().is_empty() {
                self.state.keybindings_ui.search_focused = false;
                self.state.keybindings_ui.search_input.collapse_selection();
            } else {
                self.state.keybindings_ui.search_input.clear();
            }
            cx.notify();
            return true;
        }
        false
    }

    fn handle_core_plugins_search_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        match self
            .state
            .plugins_ui
            .search_input
            .handle_keystroke(ks, cx, false)
        {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        if ks.key == "escape" {
            if self.state.plugins_ui.search_input.text().is_empty() {
                self.state.plugins_ui.clear_input_focus();
            } else {
                self.state.plugins_ui.search_input.clear();
            }
            cx.notify();
            return true;
        }
        false
    }

    fn handle_core_workspace_size_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let editing_width = self.state.workspace_ui.width_focused;
        let input = if editing_width {
            &mut self.state.workspace_ui.width_input
        } else {
            &mut self.state.workspace_ui.height_input
        };
        match input.handle_keystroke_with_filter(ks, cx, false, |ch| ch.is_ascii_digit()) {
            TextEditOutcome::TextChanged => {
                if input.len() > 4 {
                    let truncated: String = input.text().chars().take(4).collect();
                    input.set_text(truncated);
                }
                cx.notify();
                return true;
            }
            TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.workspace_ui.clear_input_focus();
                self.state
                    .workspace_ui
                    .sync_inputs_from_window(&self.state.config.window);
                cx.notify();
                true
            }
            "tab" => {
                if editing_width {
                    self.state.workspace_ui.width_focused = false;
                    self.state.workspace_ui.width_input.collapse_selection();
                    self.state.workspace_ui.height_focused = true;
                    self.state.workspace_ui.height_input.select_all();
                } else {
                    self.state.workspace_ui.height_focused = false;
                    self.state.workspace_ui.height_input.collapse_selection();
                    self.state.workspace_ui.width_focused = true;
                    self.state.workspace_ui.width_input.select_all();
                }
                cx.notify();
                true
            }
            "enter" => {
                let (width, height) = self
                    .state
                    .workspace_ui
                    .parse_dimensions(&self.state.config.window);
                self.handle_core_workspace_action(
                    CoreWorkspaceAction::SetStartupSize { width, height },
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }
    /// Returns `true` when the active terminal pane itself owns keyboard/IME input focus
    /// (i.e. no core modal, settings dialog, overlay, popover, or external plugin form input
    /// is blocking or intercepting input).
    pub(crate) fn terminal_owns_ime_focus(&self) -> bool {
        !self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.active_popover.is_none()
            && self.overlays.profile_editor.is_none()
            && self.overlays.history_overlay.is_none()
            && !self.overlays.clear_history_confirm_open
            && !self.overlays.settings_bundle_ui.has_blocking_modal()
            && !self.overlays.close_confirm_open
            && self.overlays.command_guard_pending.is_none()
            && self.overlays.mcp_approval_pending.is_none()
            && self.sessions.active_transfer.is_none()
            && !self.has_blocking_launch_modal()
            && self.state.plugins_ui.browser.pending_approval.is_none()
            && self
                .overlays
                .external_drawer
                .as_ref()
                .is_none_or(|drawer| drawer.focused_field.is_none())
            && !self.layout.plugin_blocks_terminal_ime
    }

    /// Resolves the window-space IME caret/composition anchor rectangle for the currently focused
    /// input surface:
    /// 1. Any focused text input painted on the active top-most layer (`TextInput`, `SearchInput`,
    ///    `SecretInput`, or multiline custom editor) across settings, modals, overlays, popovers,
    ///    sidebars, drawers, search bars, and plugin views.
    /// 2. The active focused terminal pane's cursor rectangle — ONLY when no textbox, modal,
    ///    settings drawer, overlay, popover, or in-pane non-typing mode owns focus.
    /// 3. `None` when neither a textbox nor an active terminal cursor owns IME focus.
    pub(crate) fn resolve_ime_anchor_bounds(
        &self,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> Option<Bounds<Pixels>> {
        if let Some(rect) = pawsh_components::focused_text_input_ime_rect(window, cx)
            && rect.size.height > px(0.0)
            && rect.size.width > px(0.0)
        {
            return Some(rect);
        }
        if self.terminal_owns_ime_focus()
            && let Some((pane_id, _)) = self.state.active_pane_and_session()
            && !self.sessions.desktop_pane_views.contains_key(&pane_id)
            && let Some(pane) = self.sessions.pane_views.get(&pane_id)
        {
            let pane_ref = pane.read(cx);
            if pane_ref.is_focused()
                && pane_ref.is_visible()
                && !pane_ref.has_pending_paste()
                && !pane_ref.is_hints_mode()
                && !pane_ref.is_vi_mode()
            {
                let rect = pane_ref.cursor_rect();
                if rect.size.height > px(0.0) && rect.size.width > px(0.0) {
                    return Some(rect);
                }
            }
        }
        None
    }

    /// Returns the active terminal [`PaneId`] currently owning keyboard/IME focus inside an active
    /// workbench window, or `None` when the window is inactive, a modal/settings/overlay/popover/
    /// textbox/plugin input owns focus, or the active view is a non-terminal plugin/desktop pane.
    pub(crate) fn focused_terminal_pane_for_ime(
        &self,
        window: &Window,
        cx: &gpui_kit::App,
    ) -> Option<pawsh_core::PaneId> {
        if !self.chrome.window_active
            || !self.layout.focus_handle.is_focused(window)
            || !self.terminal_owns_ime_focus()
            || pawsh_components::focused_text_input_ime_rect(window, cx).is_some()
        {
            return None;
        }
        let (pane_id, _) = self.state.active_pane_and_session()?;
        if self.sessions.desktop_pane_views.contains_key(&pane_id) {
            return None;
        }
        let pane = self.sessions.pane_views.get(&pane_id)?;
        let pane_ref = pane.read(cx);
        (pane_ref.is_focused() && pane_ref.is_visible() && !pane_ref.has_pending_paste())
            .then_some(pane_id)
    }

    /// Synchronizes edge-triggered terminal focus tracking and switches the OS IME to English /
    /// ASCII mode whenever focus enters a terminal pane (or moves to a different terminal pane)
    /// while `terminal.auto_switch_ime_to_english` is enabled.
    ///
    /// Staying within the same focused terminal pane never re-triggers the switch, so users who
    /// intentionally switch to a CJK IME inside a pane are never overridden while typing there.
    pub(crate) fn sync_terminal_auto_ime(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.state.config.terminal.auto_switch_ime_to_english {
            self.layout.last_terminal_ime_focus = None;
            return false;
        }
        let current = self.focused_terminal_pane_for_ime(window, cx);
        let prev = self.layout.last_terminal_ime_focus;
        self.layout.last_terminal_ime_focus = current;
        if current.is_some() && current != prev {
            #[cfg(test)]
            {
                self.layout.test_ime_switch_count += 1;
            }
            super::ime_switch::request_switch_ime_to_english(window, &self.chrome.window_alive, cx);
            return true;
        }
        false
    }
}

impl EntityInputHandler for PawshWorkbench {
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        true
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (clamped, sliced) = slice_utf16_range(&self.layout.ime_marked_text, range_utf16);
        *adjusted_range = Some(clamped);
        Some(sliced)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = if self.layout.ime_marked_text.is_empty() {
            0..0
        } else {
            self.layout.ime_marked_selected_utf16.clone()
        };
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.layout.ime_marked_text.is_empty())
            .then(|| 0..self.layout.ime_marked_text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.layout.ime_marked_text.is_empty() {
            self.layout.ime_marked_text.clear();
            self.layout.ime_marked_selected_utf16 = 0..0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_marked = !self.layout.ime_marked_text.is_empty();
        self.layout.ime_marked_text.clear();
        self.layout.ime_marked_selected_utf16 = 0..0;
        if text.is_empty() {
            if had_marked {
                cx.notify();
            }
            return;
        }
        self.handle_committed_text(text, window, cx);
        if had_marked {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.layout.ime_marked_text.clear();
        self.layout.ime_marked_text.push_str(new_text);
        let len_u16 = self.layout.ime_marked_text.encode_utf16().count();
        self.layout.ime_marked_selected_utf16 =
            new_selected_range_utf16.map_or(len_u16..len_u16, |r| {
                let start = r.start.min(len_u16);
                let end = r.end.min(len_u16).max(start);
                start..end
            });
        window.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(rect) = self.resolve_ime_anchor_bounds(window, cx) {
            return Some(rect);
        }
        Some(fallback_ime_bounds(element_bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.layout.ime_marked_text.encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    fn key_down(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        platform: bool,
        prefer_character_input: bool,
    ) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control: ctrl,
                    alt,
                    shift: false,
                    platform,
                    function: false,
                },
                key: key.to_string(),
                key_char: key_char.map(str::to_string),
            },
            is_held: false,
            prefer_character_input,
        }
    }

    #[test]
    fn should_delegate_key_down_distinguishes_text_from_controls_and_shortcuts() {
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "a",
            Some("a"),
            false,
            false,
            false,
            false
        )));
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "space",
            Some(" "),
            false,
            false,
            false,
            false
        )));
        assert!(should_delegate_key_down_to_input_handler(&key_down(
            "a",
            Some("á"),
            true,
            true,
            false,
            true // AltGr on Windows
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "enter", None, false, false, false, false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "escape", None, false, false, false, false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "c",
            Some("c"),
            true,
            false,
            false,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "b",
            Some("b"),
            false,
            true,
            false,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "k",
            Some("k"),
            false,
            false,
            true,
            false
        )));
        assert!(!should_delegate_key_down_to_input_handler(&key_down(
            "enter",
            Some("\r"),
            false,
            false,
            false,
            false
        )));
        // macOS Option-composed printable characters delegate when allow_alt_compose = true
        // (e.g. German Option+L -> `@`, Option+E -> `€`), but never for Ctrl+Option or arrows.
        assert!(
            should_delegate_key_down_to_input_handler_with_option_compose(
                &key_down("l", Some("@"), false, true, false, false),
                true,
            )
        );
        assert!(
            !should_delegate_key_down_to_input_handler_with_option_compose(
                &key_down("l", Some("@"), false, true, false, false),
                false,
            )
        );
        assert!(
            !should_delegate_key_down_to_input_handler_with_option_compose(
                &key_down("left", None, false, true, false, false),
                true,
            )
        );
        assert!(
            !should_delegate_key_down_to_input_handler_with_option_compose(
                &key_down("l", Some("@"), true, true, false, false),
                true,
            )
        );
    }

    #[test]
    fn slice_utf16_range_handles_ascii_cjk_and_emoji_surrogate_pairs() {
        let s = "a中😀b";
        // UTF-16 layout: 'a'(0..1), '中'(1..2), '😀'(2..4), 'b'(4..5)
        assert_eq!(slice_utf16_range(s, 0..5), (0..5, "a中😀b".to_string()));
        assert_eq!(slice_utf16_range(s, 1..2), (1..2, "中".to_string()));
        assert_eq!(slice_utf16_range(s, 2..4), (2..4, "😀".to_string()));
        // Mid-surrogate range snaps cleanly without panicking.
        assert_eq!(slice_utf16_range(s, 2..3), (2..4, "😀".to_string()));
        assert_eq!(slice_utf16_range(s, 3..5), (2..5, "😀b".to_string()));
        assert_eq!(slice_utf16_range(s, 10..20), (5..5, String::new()));
    }

    #[test]
    fn classify_terminal_input_distinguishes_typing_delete_submit_nav_and_control() {
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Text("a".into())),
            TerminalInputKind::Text
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Paste("git status".into())),
            TerminalInputKind::ControlOrPaste
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Char('g'),
                modifiers: TermModifiers::empty(),
            }),
            TerminalInputKind::Text
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Backspace,
                modifiers: TermModifiers::empty(),
            }),
            TerminalInputKind::Delete
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Delete,
                modifiers: TermModifiers::empty(),
            }),
            TerminalInputKind::Delete
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Enter,
                modifiers: TermModifiers::empty(),
            }),
            TerminalInputKind::Submit
        );
        for nav in [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Home,
            KeyCode::End,
            KeyCode::PageUp,
            KeyCode::PageDown,
        ] {
            assert_eq!(
                classify_terminal_input(&TerminalInputEvent::Key {
                    code: nav,
                    modifiers: TermModifiers::empty(),
                }),
                TerminalInputKind::Navigation
            );
        }
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Char('c'),
                modifiers: TermModifiers::CTRL,
            }),
            TerminalInputKind::ControlOrPaste
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Left,
                modifiers: TermModifiers::ALT,
            }),
            TerminalInputKind::ControlOrPaste
        );
        assert_eq!(
            classify_terminal_input(&TerminalInputEvent::Key {
                code: KeyCode::Tab,
                modifiers: TermModifiers::empty(),
            }),
            TerminalInputKind::ControlOrPaste
        );
    }

    #[test]
    fn key_event_classification_plain_enter_and_command_line_tracker_sync() {
        use pawsh_core::TerminalKeyEvent;

        let press = |code: KeyCode, mods: TermModifiers| {
            TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(code, mods))
        };
        let release = |code: KeyCode, mods: TermModifiers| {
            TerminalInputEvent::KeyEvent(
                TerminalKeyEvent::press(code, mods).with_kind(KeyEventKind::Release),
            )
        };

        // Classification across KeyEvent Press vs Release
        assert_eq!(
            classify_terminal_input(&press(KeyCode::Char('a'), TermModifiers::empty())),
            TerminalInputKind::Text
        );
        assert_eq!(
            classify_terminal_input(&press(KeyCode::Backspace, TermModifiers::empty())),
            TerminalInputKind::Delete
        );
        assert_eq!(
            classify_terminal_input(&press(KeyCode::Enter, TermModifiers::empty())),
            TerminalInputKind::Submit
        );
        assert_eq!(
            classify_terminal_input(&press(KeyCode::Up, TermModifiers::empty())),
            TerminalInputKind::Navigation
        );
        assert_eq!(
            classify_terminal_input(&press(KeyCode::Char('c'), TermModifiers::CTRL)),
            TerminalInputKind::ControlOrPaste
        );
        assert_eq!(
            classify_terminal_input(&release(KeyCode::Enter, TermModifiers::empty())),
            TerminalInputKind::ControlOrPaste
        );

        // Plain Enter detection across Key + KeyEvent + Shift+Enter + Release
        assert!(is_plain_enter_input(&press(
            KeyCode::Enter,
            TermModifiers::empty()
        )));
        assert!(!is_plain_enter_input(&press(
            KeyCode::Enter,
            TermModifiers::SHIFT
        )));
        assert!(!is_plain_enter_input(&release(
            KeyCode::Enter,
            TermModifiers::empty()
        )));

        // Command-line tracker sync for KeyEvent Backspace, Enter, Ctrl+{c,u,d,l}, and ignored Release
        let sid = SessionId::new();
        let mut tracker = SessionCommandLineTracker::new();
        tracker.push_text(sid, "rm -rf /tmp/x");
        sync_command_line_tracker_for_input(
            &mut tracker,
            sid,
            &release(KeyCode::Backspace, TermModifiers::empty()),
        );
        assert_eq!(tracker.current_line(sid), Some("rm -rf /tmp/x"));

        sync_command_line_tracker_for_input(
            &mut tracker,
            sid,
            &press(KeyCode::Backspace, TermModifiers::empty()),
        );
        assert_eq!(tracker.current_line(sid), Some("rm -rf /tmp/"));

        for ctrl_key in ['c', 'u', 'd', 'l'] {
            tracker.push_text(sid, "terraform destroy");
            // Key-up must NOT clear line prematurely
            sync_command_line_tracker_for_input(
                &mut tracker,
                sid,
                &release(KeyCode::Char(ctrl_key), TermModifiers::CTRL),
            );
            assert!(tracker.current_line(sid).is_some());

            // Key-down Ctrl+{c,u,d,l} MUST clear line
            sync_command_line_tracker_for_input(
                &mut tracker,
                sid,
                &press(KeyCode::Char(ctrl_key), TermModifiers::CTRL),
            );
            assert_eq!(tracker.current_line(sid), None);
        }

        // Shift+Enter / plain Enter KeyEvent clears tracker after execution
        tracker.push_text(sid, "echo hi");
        sync_command_line_tracker_for_input(
            &mut tracker,
            sid,
            &press(KeyCode::Enter, TermModifiers::SHIFT),
        );
        assert_eq!(tracker.current_line(sid), None);
    }

    #[gpui_kit::test]
    fn workbench_entity_input_handler_tracks_preedit_bounds_and_commits_text(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::core_settings::TAB_TERMINAL;
        use gpui_kit::AppContext as _;

        #[cfg(feature = "plugin-themes")]
        let themes_tmp_dir = {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            std::env::temp_dir().join(format!("pawsh-ime-test-{}-{unique}", std::process::id()))
        };
        #[cfg(feature = "plugin-themes")]
        let themes_tmp_dir_for_win = themes_tmp_dir.clone();

        let window = cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            #[cfg_attr(
                not(feature = "plugin-themes"),
                allow(
                    unused_mut,
                    reason = "wb is mutated only when plugin-themes is enabled to register the theme plugin"
                )
            )]
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);

            #[cfg(feature = "plugin-themes")]
            {
                let themes_dir = pawsh_plugin_themes::default_themes_dir(&themes_tmp_dir_for_win);
                let (domain, ui) = pawsh_plugin_themes::create_plugin(themes_dir);
                let plugin_id = ui.id();
                wb.services.plugin_host.register(domain).unwrap();
                wb.services.ui_extensions.register(ui);
                let _ = wb.services.ui_extensions.activate(
                    &plugin_id,
                    None,
                    &themes_tmp_dir_for_win,
                    window,
                    cx,
                );
            }

            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Prepare Core Settings -> Terminal font input to test live GPUI dispatch & zero double-typing.
        window
            .update(cx, |wb, _, _| {
                wb.state.settings_open = true;
                wb.state.active_settings_tab = TAB_TERMINAL.to_string();
                wb.state.terminal_ui.font_input_focused = true;
                wb.state.terminal_ui.font_input.clear();
            })
            .unwrap();

        // Plain printable keys route through the window's registered ElementInputHandler without double-typing.
        let handled_a = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("a").unwrap(), cx)
            })
            .unwrap();
        let handled_b = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("b").unwrap(), cx)
            })
            .unwrap();
        assert!(handled_a);
        assert!(handled_b);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input.text(), "ab");
            })
            .unwrap();

        // Non-text keys still route via on_key_down with stop_propagation().
        let handled_bs = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("backspace").unwrap(), cx)
            })
            .unwrap();
        assert!(handled_bs);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input.text(), "a");
            })
            .unwrap();

        // Preedit marking, UTF-16 selection query, bounds query, unmark cancellation, and CJK commit.
        window
            .update(cx, |wb, window, cx| {
                assert!(wb.accepts_text_input(window, cx));
                wb.replace_and_mark_text_in_range(None, "nihao你好", Some(2..5), window, cx);
                assert_eq!(wb.layout.ime_marked_text, "nihao你好");
                assert_eq!(wb.marked_text_range(window, cx), Some(0..7));
                let sel = wb.selected_text_range(false, window, cx).unwrap();
                assert_eq!(sel.range, 2..5);
                let bounds = wb.bounds_for_range(
                    0..0,
                    Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(700.0))),
                    window,
                    cx,
                );
                assert!(bounds.is_some());
                wb.unmark_text(window, cx);
                assert_eq!(wb.layout.ime_marked_text, "");
                assert_eq!(wb.marked_text_range(window, cx), None);

                wb.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
                wb.replace_text_in_range(None, "中文字体", window, cx);
                assert_eq!(wb.layout.ime_marked_text, "");
                assert_eq!(wb.state.terminal_ui.font_input.text(), "a中文字体");
            })
            .unwrap();

        // Themes tab must NOT treat IME text commits as theme import payloads.
        #[cfg(feature = "plugin-themes")]
        {
            window
                .update(cx, |wb, window, cx| {
                    wb.state.active_settings_tab = "themes".to_string();
                    wb.state.terminal_ui.font_input_focused = false;
                    let before_len = wb.state.terminal_ui.font_input.len();
                    let handled = wb.with_render_view(window, cx, |ui_ext, view, _, _| {
                        ui_ext.handle_text_input("{\"name\":\"not-a-theme\"}", view)
                    });
                    assert!(handled.is_none());
                    assert_eq!(wb.state.terminal_ui.font_input.len(), before_len);
                })
                .unwrap();
            let _ = std::fs::remove_dir_all(&themes_tmp_dir);
        }
    }

    #[gpui_kit::test]
    fn core_font_input_supports_selection_clipboard_and_isolates_ctrl_c(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::core_settings::TAB_TERMINAL;
        use crate::workbench::actions::{CopySelection, PasteClipboard};
        use gpui_kit::{AppContext as _, ClipboardItem};

        let window = cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            let (wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let (copy_key, cut_key, paste_key, select_all_key) = if cfg!(target_os = "macos") {
            ("cmd-c", "cmd-x", "cmd-v", "cmd-a")
        } else {
            ("ctrl-c", "ctrl-x", "ctrl-v", "ctrl-a")
        };

        // Focus Core Settings -> Terminal custom font input and seed text.
        window
            .update(cx, |wb, _, _| {
                wb.state.settings_open = true;
                wb.state.active_settings_tab = TAB_TERMINAL.to_string();
                wb.state.terminal_ui.font_input_focused = true;
                wb.state.terminal_ui.font_input.set_text("JetBrains Mono");
            })
            .unwrap();

        // Select last 4 chars ("Mono") via Shift+Left and copy via Ctrl+C (or Cmd+C on macOS).
        for _ in 0..4 {
            let handled = cx
                .update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("shift-left").unwrap(), cx)
                })
                .unwrap();
            assert!(handled);
        }
        let copied = cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(copy_key).unwrap(), cx)
            })
            .unwrap();
        assert!(copied, "primary-c must be consumed by focused text input");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("Mono")
        );

        // Select all via Ctrl/Cmd+A and cut via Ctrl/Cmd+X.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(select_all_key).unwrap(), cx)
            })
            .unwrap()
        );
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(cut_key).unwrap(), cx)
            })
            .unwrap()
        );
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("JetBrains Mono")
        );
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input.text(), "");
            })
            .unwrap();

        // Paste multi-line clipboard via Ctrl/Cmd+V (single-line sanitized).
        cx.write_to_clipboard(ClipboardItem::new_string("Fira\r\nCode".to_string()));
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(paste_key).unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.state.terminal_ui.font_input.text(), "FiraCode");
            })
            .unwrap();

        // Caret navigation (Home + Right*4) + act_paste / act_copy action routing.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("home").unwrap(), cx)
            })
            .unwrap()
        );
        for _ in 0..4 {
            assert!(
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("right").unwrap(), cx)
                })
                .unwrap()
            );
        }
        cx.write_to_clipboard(ClipboardItem::new_string(" ".to_string()));
        window
            .update(cx, |wb, window, cx| {
                wb.act_paste(&PasteClipboard, window, cx);
                assert_eq!(wb.state.terminal_ui.font_input.text(), "Fira Code");

                wb.state.terminal_ui.font_input.set_selection(Some(0), 4);
                wb.act_copy(&CopySelection, window, cx);
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("Fira")
        );

        // Escape blurs and collapses selection cleanly without closing Settings on the first Esc.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(!wb.state.terminal_ui.font_input_focused);
                assert!(!wb.state.terminal_ui.font_input.has_selection());
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn core_plugins_search_supports_typing_ime_clipboard_and_two_stage_escape(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::core_settings::TAB_PLUGINS;
        use crate::workbench::actions::{CopySelection, PasteClipboard};
        use gpui_kit::{AppContext as _, ClipboardItem};

        let window = cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            let (wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        window
            .update(cx, |wb, _, _| {
                wb.state.settings_open = true;
                wb.state.active_settings_tab = TAB_PLUGINS.to_string();
                wb.state.plugins_ui.search_focused = true;
                wb.state.plugins_ui.search_input.clear();
            })
            .unwrap();

        // Typing ASCII routes cleanly through the input handler.
        for key in ["s", "s", "h"] {
            assert!(
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx)
                })
                .unwrap()
            );
        }
        window
            .update(cx, |wb, window, cx| {
                assert_eq!(wb.state.plugins_ui.search_input.text(), "ssh");
                // CJK IME commit appends directly into the focused plugins search input.
                wb.replace_text_in_range(None, " 隧道", window, cx);
                assert_eq!(wb.state.plugins_ui.search_input.text(), "ssh 隧道");

                // Copy/Paste route cleanly while focused.
                wb.state.plugins_ui.search_input.set_selection(Some(0), 3);
                wb.act_copy(&CopySelection, window, cx);
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("ssh")
        );

        cx.write_to_clipboard(ClipboardItem::new_string("mux".to_string()));
        window
            .update(cx, |wb, window, cx| {
                wb.act_paste(&PasteClipboard, window, cx);
                assert_eq!(wb.state.plugins_ui.search_input.text(), "mux 隧道");
            })
            .unwrap();

        // First Escape clears search text while staying focused inside Settings.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(wb.state.plugins_ui.search_focused);
                assert_eq!(wb.state.plugins_ui.search_input.text(), "");
            })
            .unwrap();

        // Second Escape blurs search input without closing Settings.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(!wb.state.plugins_ui.search_focused);
                assert!(!wb.state.plugins_ui.search_input.has_selection());
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn global_settings_search_shortcut_ime_navigation_jump_clipboard_and_escape(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::workbench::actions::{CopySelection, PasteClipboard};
        use gpui_kit::{AppContext as _, ClipboardItem};

        let window = cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            let (wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            wb
        });

        window
            .update(cx, |wb, _, cx| {
                wb.set_settings_open(true, cx);
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // `/` focuses global settings search when no input is focused
        window
            .update(cx, |wb, window, cx| {
                wb.handle_committed_text("/", window, cx);
                assert!(wb.state.settings_search_ui.search_focused);
                assert_eq!(wb.state.settings_search_ui.search_input.text(), "");
            })
            .unwrap();

        // ASCII + CJK IME commits populate query and enter results view
        window
            .update(cx, |wb, window, cx| {
                wb.handle_committed_text("scrollback", window, cx);
                assert_eq!(
                    wb.state.settings_search_ui.search_input.text(),
                    "scrollback"
                );
                assert!(wb.state.settings_search_ui.showing_results);
            })
            .unwrap();

        // Copy & Paste stay isolated to global search input
        window
            .update(cx, |wb, window, cx| {
                wb.state.settings_search_ui.search_input.select_all();
                wb.act_copy(&CopySelection, window, cx);
                let clip = cx.read_from_clipboard().and_then(|c| c.text());
                assert_eq!(clip.as_deref(), Some("scrollback"));

                wb.handle_committed_text("回滚", window, cx);
                assert_eq!(wb.state.settings_search_ui.search_input.text(), "回滚");

                wb.state.settings_search_ui.search_input.select_all();
                cx.write_to_clipboard(ClipboardItem::new_string("scrollback".to_string()));
                wb.act_paste(&PasteClipboard, window, cx);
                assert_eq!(
                    wb.state.settings_search_ui.search_input.text(),
                    "scrollback"
                );
            })
            .unwrap();

        // Down/Up/Enter navigate and activate the selected result
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("down").unwrap(), cx)
            })
            .unwrap()
        );
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("up").unwrap(), cx)
            })
            .unwrap()
        );
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(!wb.state.settings_search_ui.showing_results);
                assert_eq!(wb.state.active_settings_tab, TAB_TERMINAL);
                assert_eq!(
                    wb.state
                        .settings_search_ui
                        .highlighted_target
                        .as_ref()
                        .map(|h| h.anchor_id.as_str()),
                    Some("scrollback")
                );
            })
            .unwrap();

        // Primary find shortcut re-focuses global search with select_all
        let find_chord = if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        };
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse(find_chord).unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_search_ui.search_focused);
                assert!(wb.state.settings_search_ui.search_input.has_selection());
            })
            .unwrap();

        // Escape sequence: clear query -> blur -> close Preferences modal
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(wb.state.settings_search_ui.search_focused);
                assert_eq!(wb.state.settings_search_ui.search_input.text(), "");
            })
            .unwrap();
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(wb.state.settings_open);
                assert!(!wb.state.settings_search_ui.search_focused);
            })
            .unwrap();
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        window
            .update(cx, |wb, _, _| {
                assert!(!wb.state.settings_open);
            })
            .unwrap();
    }

    #[test]
    fn on_intellisense_hook_bit_matches_pawsh_term_worker_constant() {
        assert_eq!(HookFlags::ON_INTELLISENSE.bits(), 1 << 17);
    }

    #[gpui_kit::test]
    fn root_keybindings_route_tab_and_ctrl_c_to_workbench_while_preserving_dialog_bindings(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::WindowExt as _;
        use gpui_kit::{AppContext as _, FocusHandle, InteractiveElement as _, Render};
        use pawsh_config::KeybindingsConfig;
        use pawsh_plugin_api::CommandRegistry;
        use std::cell::RefCell;
        use std::rc::Rc;

        struct RootKeyHost {
            focus_handle: FocusHandle,
            sibling_a: FocusHandle,
            sibling_b: FocusHandle,
            seen_keys: Rc<RefCell<Vec<String>>>,
        }

        impl Render for RootKeyHost {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let seen = Rc::clone(&self.seen_keys);
                div()
                    .id("test-pawsh-root")
                    .key_context("PawshWorkbench")
                    .track_focus(&self.focus_handle)
                    .size_full()
                    .on_key_down(move |ev: &KeyDownEvent, _window, cx| {
                        seen.borrow_mut().push(ev.keystroke.key.clone());
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .id("sibling-a")
                            .track_focus(&self.sibling_a)
                            .tab_index(0),
                    )
                    .child(
                        div()
                            .id("sibling-b")
                            .track_focus(&self.sibling_b)
                            .tab_index(0),
                    )
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::workbench::actions::capture_kit_baseline_keybindings(cx);
            crate::workbench::actions::sync_keybindings(
                &CommandRegistry::new(),
                &KeybindingsConfig::default(),
                None,
                cx,
            );
        });

        let seen_keys = Rc::new(RefCell::new(Vec::new()));
        let (window, cx) = cx.add_window_view({
            let seen_keys = Rc::clone(&seen_keys);
            move |window, cx| {
                let focus_handle = cx.focus_handle();
                let sibling_a = cx.focus_handle().tab_stop(true);
                let sibling_b = cx.focus_handle().tab_stop(true);
                let host = cx.new(|_| RootKeyHost {
                    focus_handle: focus_handle.clone(),
                    sibling_a,
                    sibling_b,
                    seen_keys,
                });
                focus_handle.focus(window, cx);
                gpui_kit::base::Root::new(host, window, cx)
            }
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();

        let host_focus = window.read_with(cx, |root, cx| {
            root.view()
                .clone()
                .downcast::<RootKeyHost>()
                .unwrap()
                .read(cx)
                .focus_handle
                .clone()
        });

        // 1. Tab, Shift+Tab, and (non-macOS) Ctrl+C must reach PawshWorkbench instead of Root.
        #[cfg(not(target_os = "macos"))]
        let (expected, strokes) = (
            vec!["tab".to_string(), "tab".to_string(), "c".to_string()],
            vec!["tab", "shift-tab", "ctrl-c"],
        );
        #[cfg(target_os = "macos")]
        let (expected, strokes) = (
            vec!["tab".to_string(), "tab".to_string()],
            vec!["tab", "shift-tab"],
        );
        for stroke in strokes {
            cx.update(|window, cx| {
                window.dispatch_keystroke(Keystroke::parse(stroke).unwrap(), cx);
            });
            cx.executor().run_until_parked();
        }
        assert_eq!(*seen_keys.borrow(), expected);
        cx.update(|window, _| {
            assert!(
                host_focus.is_focused(window),
                "Root must not steal focus away from PawshWorkbench on Tab/Shift+Tab"
            );
        });

        // 2. gpui-component dialog keybindings (Escape to close) must remain intact after sync_keybindings.
        cx.update(|window, cx| {
            window.open_dialog(cx, |dialog, _, _| dialog.title("Test").child("Body"));
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            assert!(window.has_active_dialog(cx));
            window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx);
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            assert!(
                !window.has_active_dialog(cx),
                "Escape should close gpui-component dialog after sync_keybindings"
            );
        });
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn hot_enabled_ai_plugin_settings_and_drawer_accept_typing_immediately_without_restart(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        use pawsh_core::PluginId;
        use pawsh_plugin_ai::{AiInputFocus, AiMessage, AiOverlayMode, PLUGIN_ID, TAB_AI};
        use pawsh_plugin_api::HostAction;

        let window = cx.open_window(size(px(1080.0), px(720.0)), move |window, cx| {
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            let (domain, ui) = pawsh_plugin_ai::create_plugin();
            wb.services
                .plugin_host
                .register(domain)
                .expect("register ai");
            wb.services.ui_extensions.register(ui);
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Simulate Issue #6 exact flow: open Preferences -> Plugins, focus stolen by a child control
        // handle (like Switch), then hot-enable `pawsh.ai` live and switch to `ai` settings tab.
        window
            .update(cx, |wb, window, cx| {
                wb.dispatch_host_action(
                    HostAction::OpenSettingsTab(TAB_PLUGINS.to_string()),
                    window,
                    cx,
                );
                let stolen_focus = cx.focus_handle();
                stolen_focus.focus(window, cx);
                assert!(!wb.layout.focus_handle.is_focused(window));

                wb.dispatch_host_action(
                    HostAction::SetPluginEnabled {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        enabled: true,
                    },
                    window,
                    cx,
                );
                wb.dispatch_host_action(HostAction::OpenSettingsTab(TAB_AI.to_string()), window, cx);
                assert!(
                    wb.layout.focus_handle.is_focused(window),
                    "workbench focus must be restored after hot-enabling plugin and opening settings tab"
                );
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Focus API Key input in hot-enabled AI settings tab and type without restarting!
        window
            .update(cx, |wb, window, cx| {
                wb.dispatch_host_action(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::FocusInput(Some(AiInputFocus::SettingsApiKey)),
                    ),
                    window,
                    cx,
                );
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        for ch in ["s", "k", "-", "1", "2"] {
            let handled = cx
                .update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(ch).unwrap(), cx)
                })
                .unwrap();
            assert!(
                handled,
                "printable key '{ch}' must be accepted in hot-enabled AI API key input"
            );
        }
        // Verify SaveApiKeyToKeychain succeeds using the freshly typed key (proves characters reached buffer).
        window
            .update(cx, |wb, window, cx| {
                // Focus Model input, type extra chars, verify model config updates cleanly.
                wb.dispatch_host_action(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::FocusInput(Some(AiInputFocus::SettingsModel)),
                    ),
                    window,
                    cx,
                );
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        for ch in ["-", "v", "2"] {
            assert!(
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(ch).unwrap(), cx)
                })
                .unwrap()
            );
        }
        window
            .update(cx, |wb, _, _| {
                let raw = wb
                    .state
                    .config
                    .plugins
                    .raw_settings(PLUGIN_ID)
                    .expect("ai config saved after typing into model field");
                let cfg = pawsh_plugin_ai::AiConfig::from_toml(Some(raw));
                assert!(
                    cfg.active_profile().model.ends_with("-v2"),
                    "expected updated model ending with -v2, got {}",
                    cfg.active_profile().model
                );
            })
            .unwrap();

        // Issue #9 flow: clicking "Open AI Assistant" from Settings closes Preferences & opens docked drawer!
        window
            .update(cx, |wb, window, cx| {
                wb.dispatch_host_action(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand),
                    ),
                    window,
                    cx,
                );
                assert!(
                    !wb.state.settings_open,
                    "opening AI Assistant from Preferences must close Preferences modal first"
                );
                assert!(wb.state.active_overlay.is_none());
                assert!(wb.layout.focus_handle.is_focused(window));
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // Typing directly into the docked AI drawer prompt works immediately!
        for ch in ["l", "s"] {
            assert!(
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(ch).unwrap(), cx)
                })
                .unwrap()
            );
        }
    }

    #[cfg(feature = "plugin-ai")]
    #[gpui_kit::test]
    fn live_disabling_ai_plugin_hides_right_drawer_and_titlebar_toggle(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        use pawsh_core::PluginId;
        use pawsh_plugin_ai::{AiMessage, AiOverlayMode, PLUGIN_ID};
        use pawsh_plugin_api::{HostAction, TitlebarSlot};

        let window = cx.open_window(size(px(1080.0), px(720.0)), move |window, cx| {
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            let (domain, ui) = pawsh_plugin_ai::create_plugin();
            wb.services
                .plugin_host
                .register(domain)
                .expect("register ai");
            wb.services.ui_extensions.register(ui);
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 1. Enable pawsh.ai live and open its right-docked drawer.
        window
            .update(cx, |wb, window, cx| {
                let sink = PawshWorkbench::make_action_sink(cx);
                wb.dispatch_host_action(
                    HostAction::SetPluginEnabled {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        enabled: true,
                    },
                    window,
                    cx,
                );
                wb.dispatch_host_action(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand),
                    ),
                    window,
                    cx,
                );

                let (is_active, titlebar_count, drawer_count) =
                    wb.with_render_view(window, cx, |ui_ext, view, window, _| {
                        (
                            view.is_plugin_active(PLUGIN_ID),
                            ui_ext
                                .render_titlebar_slot(TitlebarSlot::Right, view, &sink)
                                .len(),
                            ui_ext.render_right_drawers(view, window, &sink).len(),
                        )
                    });
                assert!(is_active, "pawsh.ai should be reported active in view");
                assert_eq!(
                    titlebar_count, 1,
                    "AI titlebar Sparkles button should render when enabled"
                );
                assert_eq!(
                    drawer_count, 1,
                    "AI right-docked drawer should render when opened"
                );
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 2. Disable pawsh.ai live -> right drawer, titlebar toggle, and active flag all clear immediately.
        window
            .update(cx, |wb, window, cx| {
                let sink = PawshWorkbench::make_action_sink(cx);
                wb.dispatch_host_action(
                    HostAction::SetPluginEnabled {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        enabled: false,
                    },
                    window,
                    cx,
                );
                assert!(
                    wb.layout.focus_handle.is_focused(window),
                    "workbench focus must remain intact after disabling pawsh.ai live"
                );

                let (is_active, titlebar_count, drawer_count) =
                    wb.with_render_view(window, cx, |ui_ext, view, window, _| {
                        (
                            view.is_plugin_active(PLUGIN_ID),
                            ui_ext
                                .render_titlebar_slot(TitlebarSlot::Right, view, &sink)
                                .len(),
                            ui_ext.render_right_drawers(view, window, &sink).len(),
                        )
                    });
                assert!(!is_active, "pawsh.ai must be inactive immediately");
                assert_eq!(
                    titlebar_count, 0,
                    "AI titlebar Sparkles button must disappear immediately when disabled"
                );
                assert_eq!(
                    drawer_count, 0,
                    "AI right-docked drawer must close immediately when disabled"
                );
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 3. Re-enabling restores titlebar toggle cleanly while keeping the drawer closed until opened.
        window
            .update(cx, |wb, window, cx| {
                let sink = PawshWorkbench::make_action_sink(cx);
                wb.dispatch_host_action(
                    HostAction::SetPluginEnabled {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        enabled: true,
                    },
                    window,
                    cx,
                );

                let (is_active, titlebar_count, drawer_count) =
                    wb.with_render_view(window, cx, |ui_ext, view, window, _| {
                        (
                            view.is_plugin_active(PLUGIN_ID),
                            ui_ext
                                .render_titlebar_slot(TitlebarSlot::Right, view, &sink)
                                .len(),
                            ui_ext.render_right_drawers(view, window, &sink).len(),
                        )
                    });
                assert!(is_active);
                assert_eq!(titlebar_count, 1);
                assert_eq!(
                    drawer_count, 0,
                    "re-enabling pawsh.ai should keep the right drawer closed until requested"
                );
            })
            .unwrap();
    }

    #[cfg(feature = "plugin-sftp")]
    #[gpui_kit::test]
    fn bound_sftp_tab_local_path_input_accepts_typing_backspace_and_enter_for_other_drives(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        use pawsh_core::PluginId;
        use pawsh_plugin_api::HostAction;
        use pawsh_plugin_sftp::{
            PLUGIN_ID, SftpActiveInput, SftpInstanceKey, SftpPlugin, SftpSharedState, SftpUiMsg,
            SftpUiPlugin, VIEW_ID_SFTP,
        };
        use std::path::PathBuf;
        use std::sync::Arc;

        let shared = Arc::new(SftpSharedState::new());
        let shared_for_win = Arc::clone(&shared);
        let bound_sid = SessionId::new();

        let window = cx.open_window(size(px(1100.0), px(720.0)), move |window, cx| {
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            let domain = SftpPlugin::with_shared(Arc::clone(&shared_for_win));
            let ui = SftpUiPlugin::with_shared(Arc::clone(&shared_for_win));
            wb.services
                .plugin_host
                .register(Box::new(domain))
                .expect("register sftp");
            wb.services.ui_extensions.register(Box::new(ui));
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let key = SftpInstanceKey::BoundTab(bound_sid);

        // Enable pawsh.sftp, open a bound SFTP workspace tab, and focus the LocalPath bar.
        window
            .update(cx, |wb, window, cx| {
                wb.dispatch_host_action(
                    HostAction::SetPluginEnabled {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        enabled: true,
                    },
                    window,
                    cx,
                );
                wb.open_plugin_tab(
                    PluginId::from(PLUGIN_ID),
                    VIEW_ID_SFTP.to_string(),
                    "SFTP · prod".to_string(),
                    None,
                    Some(bound_sid),
                    window,
                    cx,
                );
                wb.dispatch_host_action(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SftpUiMsg::FocusInput {
                            key,
                            input: SftpActiveInput::LocalPath,
                            initial: r"C:\Users\orangel".to_string(),
                        },
                    ),
                    window,
                    cx,
                );

                // `with_input_view` MUST expose active plugin tab summaries so BoundTab wants input.
                let tabs_present = wb.with_input_view(false, window, cx, |_, view, _, _| {
                    view.tabs
                        .iter()
                        .any(|t| t.is_active && t.transport_id == PLUGIN_ID)
                });
                assert!(
                    tabs_present,
                    "with_input_view must populate view.tabs when a plugin workspace tab is active"
                );
            })
            .unwrap();

        // Backspace, Ctrl+U clear, IME/text typing, and Enter MUST all route into the BoundTab input.
        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("backspace").unwrap(), cx)
            })
            .unwrap()
        );
        assert_eq!(shared.ensure_instance(key).input_buffer, r"C:\Users\orange");

        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("ctrl-u").unwrap(), cx)
            })
            .unwrap()
        );
        assert_eq!(shared.ensure_instance(key).input_buffer, "");

        let target_input = if cfg!(windows) { "d:/projects" } else { "/tmp" };
        let expected_dir = if cfg!(windows) {
            PathBuf::from(r"D:\projects")
        } else {
            PathBuf::from("/tmp")
        };

        window
            .update(cx, |wb, window, cx| {
                wb.replace_text_in_range(None, target_input, window, cx);
            })
            .unwrap();
        assert_eq!(shared.ensure_instance(key).input_buffer, target_input);

        assert!(
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx)
            })
            .unwrap()
        );
        let snap = shared.ensure_instance(key);
        assert_eq!(snap.active_input, SftpActiveInput::None);
        assert_eq!(snap.local_dir, expected_dir);
        assert!(!snap.local_showing_drives);

        shared.deactivate();
    }

    #[gpui_kit::test]
    fn ime_bounds_anchors_to_focused_textbox_and_never_leaks_to_terminal(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::workbench::external_ui::{
            ActiveExternalDrawerState, ExternalFormFieldKindUi, ExternalFormFieldUi,
            ExternalPanelNodeUi, ExternalPanelUi,
        };
        use gpui_kit::AppContext as _;

        let window = cx.open_window(size(px(1100.0), px(720.0)), |window, cx| {
            let (mut wb, ..) = PawshWorkbench::new_split_for_test(window, cx);
            wb.chrome.motion = pawsh_motion::MotionPolicy::instant();
            wb.layout.focus_handle.focus(window, cx);
            wb
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let elem_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1100.0), px(720.0)));
        let fallback = fallback_ime_bounds(elem_bounds);

        // 1. With terminal pane focused and no textbox/modal open, bounds_for_range anchors to
        //    the active terminal pane's cursor rect.
        let term_rect = window
            .update(cx, |wb, window, cx| {
                let (pane_id, _) = wb.state.active_pane_and_session().expect("active pane");
                let expected = wb
                    .sessions
                    .pane_views
                    .get(&pane_id)
                    .expect("pane view")
                    .read(cx)
                    .cursor_rect();
                assert!(f32::from(expected.size.height) > 0.0);
                let actual = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("terminal IME bounds");
                assert_eq!(actual, expected);
                expected
            })
            .unwrap();

        // 2. Opening Settings -> Terminal and focusing custom font TextInput anchors IME to the
        //    rendered Settings textbox caret (distinct from both fallback and terminal cursor),
        //    and committing CJK text advances caret X to the right.
        window
            .update(cx, |wb, _, cx| {
                wb.set_settings_open(true, cx);
                wb.state.active_settings_tab = TAB_TERMINAL.to_string();
                wb.state.terminal_ui.font_input_focused = true;
                wb.state.terminal_ui.font_input.clear();
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let settings_empty_rect = window
            .update(cx, |wb, window, cx| {
                let rect = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("settings input IME bounds");
                assert_ne!(
                    rect, fallback,
                    "Settings textbox must report real caret bounds instead of top-center fallback"
                );
                assert_ne!(
                    rect, term_rect,
                    "Settings textbox must never leak to session terminal cursor rect"
                );
                wb.replace_text_in_range(None, "中文字体", window, cx);
                rect
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        window
            .update(cx, |wb, window, cx| {
                let after = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("settings input IME bounds after typing");
                assert!(
                    after.origin.x > settings_empty_rect.origin.x,
                    "IME caret X must advance after CJK commit: before={:?} after={:?}",
                    settings_empty_rect.origin.x,
                    after.origin.x
                );
                assert_ne!(after, term_rect);
                // Closing Settings clears focus and returns IME to terminal on next draw.
                wb.set_settings_open(false, cx);
                wb.state.terminal_ui.clear_input_focus();
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 3. Focused right-docked drawer textbox alongside a live terminal pane (`!settings_open`
        //    and `active_overlay.is_none()`) MUST anchor IME to the right drawer textbox — NEVER
        //    to the session terminal section!
        window
            .update(cx, |wb, _, cx| {
                let mut drawer = ActiveExternalDrawerState::open(ExternalPanelUi {
                    plugin_id: "test.ime.drawer".to_string(),
                    id: "panel".to_string(),
                    title: "IME Panel".to_string(),
                    subtitle: None,
                    children: vec![ExternalPanelNodeUi::Form {
                        id: "f".to_string(),
                        submit_label: "Go".to_string(),
                        command: "cmd".to_string(),
                        fields: vec![ExternalFormFieldUi {
                            name: "query".to_string(),
                            label: "Query".to_string(),
                            placeholder: Some("Type...".to_string()),
                            value: String::new(),
                            kind: ExternalFormFieldKindUi::Text,
                            options: Vec::new(),
                        }],
                    }],
                });
                drawer.focused_field = drawer.text_fields.keys().next().cloned();
                assert!(drawer.focused_field.is_some());
                wb.overlays.external_drawer = Some(drawer);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let drawer_rect = window
            .update(cx, |wb, window, cx| {
                let rect = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("drawer textbox IME bounds");
                assert_ne!(
                    rect, term_rect,
                    "docked right drawer textbox must NEVER anchor IME in the session terminal section"
                );
                assert_ne!(rect, fallback);
                assert!(
                    f32::from(rect.origin.x) > 650.0,
                    "right-docked drawer textbox caret should be in right drawer (x > 650), got {:?}",
                    rect.origin.x
                );
                rect
            })
            .unwrap();

        // 4. Opening a blocking modal (Close Confirm) over the focused right drawer MUST NOT leak
        //    either to the occluded drawer textbox OR to the session terminal cursor!
        window
            .update(cx, |wb, _, cx| {
                wb.overlays.close_confirm_open = true;
                let now = cx.background_executor().now();
                wb.overlays.close_confirm_motion.set_open_at(true, now);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        window
            .update(cx, |wb, window, cx| {
                let modal_rect = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("modal fallback bounds");
                assert_ne!(
                    modal_rect, drawer_rect,
                    "blocking modal must suppress occluded background drawer textbox IME anchor"
                );
                assert_ne!(
                    modal_rect, term_rect,
                    "blocking modal must never fall through to session terminal cursor"
                );
                assert_eq!(modal_rect, fallback);
                wb.cancel_close_confirm(cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 5. Ctrl+R History Search modal (which sets `overlays.history_overlay` while
        //    `!settings_open && active_overlay.is_none()`) anchors IME to its SearchInput, NEVER
        //    to the session terminal cursor!
        window
            .update(cx, |wb, window, cx| {
                wb.open_history_search_overlay(window, cx);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        window
            .update(cx, |wb, window, cx| {
                let hist_rect = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("history search IME bounds");
                assert_ne!(
                    hist_rect, term_rect,
                    "history overlay search input must never anchor IME in session terminal"
                );
                assert_ne!(
                    hist_rect, drawer_rect,
                    "history overlay must supersede occluded right drawer input"
                );
                assert_ne!(hist_rect, fallback);
                wb.close_history_search_overlay(cx);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        // 6. Clicking back into the terminal pane blurs the STILL-OPEN external_drawer input
        //    without closing the drawer, and restores IME anchoring to the terminal cursor.
        window
            .update(cx, |wb, window, cx| {
                let (pane_id, _) = wb.state.active_pane_and_session().expect("active pane");
                assert!(
                    wb.overlays
                        .external_drawer
                        .as_ref()
                        .is_some_and(|d| d.focused_field.is_some()),
                    "external drawer should still be open and focused before clicking terminal"
                );
                wb.focus_pane_by_id(pane_id, window, cx);
                assert!(
                    wb.overlays
                        .external_drawer
                        .as_ref()
                        .is_some_and(|d| d.focused_field.is_none()),
                    "focus_pane_by_id must blur open external_drawer without closing it"
                );
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        window
            .update(cx, |wb, window, cx| {
                let restored = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("restored terminal IME bounds");
                assert_eq!(restored, term_rect);
                wb.overlays.external_drawer = None;

                // 7. When an active plugin owns non-textbox modal/input focus (e.g. SFTP Delete
                //    Confirm / Conflict while `!settings_open && active_overlay.is_none()`),
                //    `terminal_owns_ime_focus` returns false and IME never leaks to the terminal.
                wb.layout.plugin_blocks_terminal_ime = true;
                assert!(!wb.terminal_owns_ime_focus());
                let plugin_modal_rect = wb
                    .bounds_for_range(0..0, elem_bounds, window, cx)
                    .expect("plugin modal fallback bounds");
                assert_ne!(plugin_modal_rect, term_rect);
                assert_eq!(plugin_modal_rect, fallback);
                wb.layout.plugin_blocks_terminal_ime = false;

                // 8. Blocking popover / MCP approval / transfer modal must NOT leak committed IME
                //    text into the active terminal session's command_line_tracker / PTY.
                let (_, session_id) = wb.state.active_pane_and_session().expect("active session");
                wb.set_active_popover(
                    Some(pawsh_plugin_api::OverlayId::from("pawsh.test.popover")),
                    cx,
                );
                assert!(!wb.terminal_owns_ime_focus());
                wb.handle_committed_text("popover-should-not-leak", window, cx);
                assert_eq!(
                    wb.sessions.command_line_tracker.current_line(session_id),
                    None,
                    "committed IME text must not leak to terminal behind an open popover"
                );
                wb.set_active_popover(None, cx);
            })
            .unwrap();
    }

    #[gpui_kit::test]
    fn auto_switch_ime_to_english_tracks_terminal_focus_transitions(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::core_settings::TerminalAdvancedAction;
        use crate::workbench::external_ui::{
            ActiveExternalDrawerState, ExternalFormFieldKindUi, ExternalFormFieldUi,
            ExternalPanelNodeUi, ExternalPanelUi,
        };
        use gpui_kit::AppContext as _;

        let mut pane1_out = None;
        let mut pane2_out = None;
        let window = cx.open_window(size(px(1100.0), px(720.0)), |window, cx| {
            let (mut wb, pane1, _sess1, pane2, _sess2) =
                PawshWorkbench::new_split_for_test(window, cx);
            wb.chrome.motion = pawsh_motion::MotionPolicy::instant();
            wb.layout.focus_handle.focus(window, cx);
            pane1_out = Some(pane1);
            pane2_out = Some(pane2);
            wb
        });
        let pane1 = pane1_out.expect("pane1");
        let pane2 = pane2_out.expect("pane2");

        let draw_and_flush = |cx: &mut gpui_kit::TestAppContext| {
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            cx.run_until_parked();
        };

        // 1. Feature defaults to `false`: drawing and focus changes never trigger an OS IME switch.
        draw_and_flush(cx);
        window
            .update(cx, |wb, window, cx| {
                assert!(!wb.state.config.terminal.auto_switch_ime_to_english);
                assert_eq!(wb.layout.test_ime_switch_count, 0);
                wb.focus_pane_by_id(pane2, window, cx);
                wb.focus_pane_by_id(pane1, window, cx);
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.test_ime_switch_count, 0);
            })
            .unwrap();

        // 2. Enabling the option while terminal `pane1` is focused immediately switches once.
        window
            .update(cx, |wb, window, cx| {
                wb.handle_terminal_advanced_action(
                    &TerminalAdvancedAction::SetAutoSwitchImeToEnglish(true),
                    window,
                    cx,
                );
                assert!(wb.state.config.terminal.auto_switch_ime_to_english);
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane1));
                assert_eq!(wb.layout.test_ime_switch_count, 1);
            })
            .unwrap();

        // 3. Repeated frames within the same focused terminal pane must NOT re-trigger
        //    (so manual CJK switching inside a pane is never overridden).
        draw_and_flush(cx);
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane1));
                assert_eq!(wb.layout.test_ime_switch_count, 1);
            })
            .unwrap();

        // 4. Opening Settings leaves terminal focus (`None`) without switching; closing Settings
        //    returns focus to `pane1` and triggers a switch.
        window
            .update(cx, |wb, _, cx| {
                wb.state.settings_open = true;
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, cx| {
                assert_eq!(wb.layout.last_terminal_ime_focus, None);
                assert_eq!(wb.layout.test_ime_switch_count, 1);
                wb.state.settings_open = false;
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane1));
                assert_eq!(wb.layout.test_ime_switch_count, 2);
            })
            .unwrap();

        // 5. Focusing a docked drawer text input clears terminal focus; clicking back into the
        //    terminal pane blurs the drawer and triggers a switch.
        window
            .update(cx, |wb, _, cx| {
                let mut drawer = ActiveExternalDrawerState::open(ExternalPanelUi {
                    plugin_id: "test.ime.auto".to_string(),
                    id: "main".to_string(),
                    title: "Drawer".to_string(),
                    subtitle: None,
                    children: vec![ExternalPanelNodeUi::Form {
                        id: "f".to_string(),
                        submit_label: "Go".to_string(),
                        command: "cmd".to_string(),
                        fields: vec![ExternalFormFieldUi {
                            name: "query".to_string(),
                            label: "Query".to_string(),
                            placeholder: Some("Type...".to_string()),
                            value: String::new(),
                            kind: ExternalFormFieldKindUi::Text,
                            options: Vec::new(),
                        }],
                    }],
                });
                drawer.focused_field = drawer.text_fields.keys().next().cloned();
                assert!(drawer.focused_field.is_some());
                wb.overlays.external_drawer = Some(drawer);
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, window, cx| {
                assert_eq!(wb.layout.last_terminal_ime_focus, None);
                assert_eq!(wb.layout.test_ime_switch_count, 2);
                wb.focus_pane_by_id(pane1, window, cx);
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane1));
                assert_eq!(wb.layout.test_ime_switch_count, 3);
                wb.overlays.external_drawer = None;
            })
            .unwrap();

        // 6. Moving focus to a different split pane (`pane2`) triggers an English switch.
        window
            .update(cx, |wb, window, cx| {
                wb.focus_pane_by_id(pane2, window, cx);
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane2));
                assert_eq!(wb.layout.test_ime_switch_count, 4);
            })
            .unwrap();

        // 7. Window deactivation clears tracked terminal focus; window reactivation triggers once.
        window
            .update(cx, |wb, window, cx| {
                wb.chrome.window_active = false;
                wb.layout.last_terminal_ime_focus = None;
                assert!(!wb.sync_terminal_auto_ime(window, cx));
                assert_eq!(wb.layout.test_ime_switch_count, 4);

                wb.chrome.window_active = true;
                assert!(wb.sync_terminal_auto_ime(window, cx));
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane2));
                assert_eq!(wb.layout.test_ime_switch_count, 5);
            })
            .unwrap();

        // 8. Opening a blocking popover suspends terminal focus; closing it triggers again.
        window
            .update(cx, |wb, _, cx| {
                wb.set_active_popover(
                    Some(pawsh_plugin_api::OverlayId::from("pawsh.test.popover")),
                    cx,
                );
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, cx| {
                assert_eq!(wb.layout.last_terminal_ime_focus, None);
                assert_eq!(wb.layout.test_ime_switch_count, 5);
                wb.set_active_popover(None, cx);
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.last_terminal_ime_focus, Some(pane2));
                assert_eq!(wb.layout.test_ime_switch_count, 6);
            })
            .unwrap();

        // 9. Toggling off via core command disables further switches cleanly.
        window
            .update(cx, |wb, window, cx| {
                wb.dispatch_host_actions(
                    vec![pawsh_plugin_api::HostAction::invoke_command(
                        "core.toggle_auto_switch_ime_to_english",
                    )],
                    window,
                    cx,
                );
                assert!(!wb.state.config.terminal.auto_switch_ime_to_english);
                assert_eq!(wb.layout.last_terminal_ime_focus, None);
                wb.focus_pane_by_id(pane1, window, cx);
                cx.notify();
            })
            .unwrap();
        draw_and_flush(cx);
        window
            .update(cx, |wb, _, _| {
                assert_eq!(wb.layout.test_ime_switch_count, 6);
            })
            .unwrap();
    }
}
