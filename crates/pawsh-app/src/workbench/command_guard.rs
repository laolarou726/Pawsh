//! Production dangerous-command interception modal (Z5) and lightweight per-session
//! command-line tracker (`P0.5`).
//!
//! When an active plugin (e.g. `pawsh.env_isolation`) subscribes to
//! [`pawsh_plugin_api::HookFlags::ON_COMMAND_INTERCEPT`] and flags an Enter submission in a
//! protected environment (`PROD` / `STAGING`), the workbench holds the Enter keystroke and
//! presents a high-visibility bilingual confirmation modal showing the environment badge,
//! severity, matched rule, and exact command before forwarding Enter to the PTY/SSH stream.

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_COMMAND_GUARD_CANCEL, A11Y_NODE_COMMAND_GUARD_CLEAR, A11Y_NODE_COMMAND_GUARD_EXECUTE,
    A11Y_NODE_COMMAND_GUARD_INPUT,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Modal, TextEditState, TextInput, Tone,
};
use pawsh_core::{I18nSnapshot, PaneId, RgbColor, SessionId, TerminalInputEvent};
use pawsh_motion::{MotionPolicy, PresencePhase, SmoothScrollExt};
use pawsh_plugin_api::GuardSeverity;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::{I18nUiExt, ResolvedTheme, rgb_to_hsla};
use std::collections::HashMap;
use std::rc::Rc;

const MAX_TRACKED_LINE_BYTES: usize = 4096;

/// Pending intercepted command awaiting explicit operator confirmation (or blocked outright).
#[derive(Clone, Debug)]
pub struct PendingCommandGuard {
    pub session_id: SessionId,
    pub pane_id: PaneId,
    pub command: String,
    pub env_label: String,
    pub env_color: Option<RgbColor>,
    pub rule_id: String,
    pub matched_pattern: Option<String>,
    pub reason: String,
    pub severity: GuardSeverity,
    pub blocked: bool,
    pub require_typed_confirmation: Option<String>,
    pub typed_input: TextEditState,
    pub pending_enter_event: TerminalInputEvent,
    /// `true` when the dangerous command was already typed onto the shell prompt and only Enter
    /// was held back; `false` for programmatic reruns (e.g. `core.rerun_last_command`, command
    /// block Rerun, or Ctrl+R `Alt+Enter`) where zero bytes have been sent to the session yet.
    pub command_already_on_prompt: bool,
}

/// Bundled request parameters for opening the dangerous-command confirmation modal.
pub(crate) struct CommandGuardModalRequest<'a> {
    pub(crate) session_id: SessionId,
    pub(crate) pane_id: PaneId,
    pub(crate) command: String,
    pub(crate) env_style: Option<&'a pawsh_core::EnvironmentVisualStyle>,
    pub(crate) fallback_env_tag: Option<String>,
    pub(crate) decision: pawsh_plugin_api::CommandInterceptDecision,
    pub(crate) pending_enter_event: TerminalInputEvent,
    pub(crate) command_already_on_prompt: bool,
}

impl PendingCommandGuard {
    /// Returns `true` when the operator is permitted to click "Execute Anyway".
    pub fn can_execute(&self) -> bool {
        if self.blocked {
            return false;
        }
        match self.require_typed_confirmation.as_deref() {
            Some(required) if !required.trim().is_empty() => {
                self.typed_input.text().trim() == required.trim()
            }
            _ => true,
        }
    }
}

/// User action emitted by the Z5 dangerous-command confirmation modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandGuardAction {
    /// Dismiss modal without sending Enter (command stays unexecuted on shell prompt).
    Cancel,
    /// Dismiss modal and send `Ctrl+U` (`\x15`) to clear the dangerous command line safely.
    CancelAndClearLine,
    /// Proceed and forward the held Enter keystroke to the PTY/SSH transport.
    Execute,
    /// Update selection inside the optional typed-confirmation text box.
    SetTypedSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
}

pub type CommandGuardCallback = Rc<dyn Fn(CommandGuardAction, &mut Window, &mut gpui_kit::App)>;

/// Lightweight per-session fallback command-line buffer for shells/SSH sessions that do not emit
/// OSC 133 semantic prompt markers.
#[derive(Clone, Debug, Default)]
pub struct SessionCommandLineTracker {
    buffers: HashMap<SessionId, String>,
}

impl SessionCommandLineTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends committed printable text to `session_id`'s tracked pending line.
    pub fn push_text(&mut self, session_id: SessionId, text: &str) {
        if text.is_empty() {
            return;
        }
        let buf = self.buffers.entry(session_id).or_default();
        for ch in text.chars() {
            if matches!(ch, '\r' | '\n') {
                buf.clear();
            } else if !ch.is_control() && buf.len() + ch.len_utf8() <= MAX_TRACKED_LINE_BYTES {
                buf.push(ch);
            }
        }
    }

    /// Updates tracked line from a pasted text snippet (keeps the last line fragment if multiline).
    pub fn push_paste(&mut self, session_id: SessionId, text: &str) {
        if text.is_empty() {
            return;
        }
        let buf = self.buffers.entry(session_id).or_default();
        if let Some((_, tail)) = text.rsplit_once(['\r', '\n']) {
            buf.clear();
            for ch in tail.chars() {
                if !ch.is_control() && buf.len() + ch.len_utf8() <= MAX_TRACKED_LINE_BYTES {
                    buf.push(ch);
                }
            }
        } else {
            for ch in text.chars() {
                if !ch.is_control() && buf.len() + ch.len_utf8() <= MAX_TRACKED_LINE_BYTES {
                    buf.push(ch);
                }
            }
        }
    }

    /// Removes the last character on Backspace.
    pub fn backspace(&mut self, session_id: SessionId) {
        if let Some(buf) = self.buffers.get_mut(&session_id) {
            buf.pop();
        }
    }

    /// Clears the pending line buffer (e.g. on Enter, Ctrl+C, Ctrl+U, Ctrl+D).
    pub fn clear(&mut self, session_id: SessionId) {
        if let Some(buf) = self.buffers.get_mut(&session_id) {
            buf.clear();
        }
    }

    /// Removes session entry completely on session close.
    pub fn remove_session(&mut self, session_id: SessionId) {
        self.buffers.remove(&session_id);
    }

    /// Returns the tracked pending command text, if non-empty.
    pub fn current_line(&self, session_id: SessionId) -> Option<&str> {
        self.buffers
            .get(&session_id)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    /// Returns the raw untrimmed pending command text (preserving leading ASCII spaces for
    /// history `ignore_space_prefix` privacy filtering).
    pub fn raw_current_line(&self, session_id: SessionId) -> Option<&str> {
        self.buffers
            .get(&session_id)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }
}

/// Renders the high-visibility bilingual Z5 dangerous-command confirmation modal.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI modal renderer threads pending guard state, focus, motion, theme, and callback"
)]
pub fn render_command_guard_modal(
    pending: &PendingCommandGuard,
    focused_a11y_node: Option<A11yNodeId>,
    presence: (PresencePhase, f32),
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CommandGuardCallback,
) -> AnyElement {
    let (phase, progress) = presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let ct = &theme.components;
    let exiting = phase.is_exiting();
    let can_execute = pending.can_execute() && !exiting;

    let (sev_key, sev_tone) = match pending.severity {
        GuardSeverity::Critical => (WorkbenchKey::CmdGuardSeverityCritical, Tone::Danger),
        GuardSeverity::High => (WorkbenchKey::CmdGuardSeverityHigh, Tone::Warning),
        GuardSeverity::Warning => (WorkbenchKey::CmdGuardSeverityWarning, Tone::Neutral),
    };

    let env_rgb = pending.env_color.unwrap_or(theme.palette.ansi.red);
    let env_bg = rgb_to_hsla(env_rgb, 0.22);
    let env_border = rgb_to_hsla(env_rgb, 0.65);
    let env_fg = rgb_to_hsla(env_rgb, 1.0);

    let title_key = if pending.blocked {
        WorkbenchKey::CmdGuardTitleBlocked
    } else {
        WorkbenchKey::CmdGuardTitle
    };

    let badges_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            div()
                .px(ui_rem(8.0))
                .py(ui_rem(2.0))
                .rounded(ui_rem(ct.radius_xs))
                .bg(env_bg)
                .border_1()
                .border_color(env_border)
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(env_fg)
                .child(pending.env_label.clone()),
        )
        .child(
            Badge::new(i18n.msg_shared(sev_key), ct)
                .tone(sev_tone)
                .icon(IconName::ShieldAlert)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                pending
                    .matched_pattern
                    .clone()
                    .unwrap_or_else(|| pending.rule_id.clone()),
                ct,
            )
            .tone(Tone::Neutral)
            .monospace(true)
            .max_width(240.0)
            .size(ControlSize::Xs),
        );

    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };

    let command_preview = Card::new(ct).padding(10.0).motion(motion).child(
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.text_muted)
                    .child(i18n.msg_shared(WorkbenchKey::CmdGuardCommandLabel)),
            )
            .child(
                div()
                    .id("cmd-guard-command-scroll")
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .max_h(ui_rem(160.0))
                    .overflow_y_scroll()
                    .overflow_x_scroll()
                    .px(ui_rem(10.0))
                    .py(ui_rem(8.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(theme.term_bg)
                    .border_1()
                    .border_color(ct.danger.alpha(0.55))
                    .font_family(mono_family)
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.term_fg)
                    .child(pending.command.clone())
                    .smooth_scroll(),
            ),
    );

    let mut body = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(badges_row)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(pending.reason.clone()),
        )
        .child(command_preview);

    if let Some(required) = pending.require_typed_confirmation.as_deref()
        && !required.trim().is_empty()
        && !pending.blocked
    {
        let sel_cb = Rc::clone(on_action);
        let confirm_prompt =
            i18n.fmt_shared(WorkbenchKey::cmd_guard_type_to_confirm(required.trim()));
        body = body.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .child(confirm_prompt.clone()),
                )
                .child(
                    TextInput::from_state("cmd-guard-confirm-input", &pending.typed_input, ct)
                        .placeholder(required.trim().to_string())
                        .a11y_label(confirm_prompt)
                        .focused(
                            focused_a11y_node.is_none()
                                || focused_a11y_node == Some(A11Y_NODE_COMMAND_GUARD_INPUT),
                        )
                        .focus_ring(focused_a11y_node == Some(A11Y_NODE_COMMAND_GUARD_INPUT))
                        .monospace(true)
                        .motion(motion)
                        .on_selection_change(move |anchor, cursor, window, cx| {
                            sel_cb(
                                CommandGuardAction::SetTypedSelection { anchor, cursor },
                                window,
                                cx,
                            );
                        }),
                ),
        );
    }

    let cancel_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    let exec_cb = Rc::clone(on_action);
    let dismiss_cb = Rc::clone(on_action);

    let clear_label = i18n.msg_shared(WorkbenchKey::CmdGuardClearAndCancel);
    let cancel_label = i18n.msg_shared(WorkbenchKey::CmdGuardCancel);
    let mut footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("cmd-guard-clear-line", clear_label.clone(), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .a11y_label(clear_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_COMMAND_GUARD_CLEAR))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        clear_cb(CommandGuardAction::CancelAndClearLine, window, cx);
                    }),
            ),
        );

    let mut right_actions = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(8.0))
        .child(
            div().flex_shrink_0().child(
                Button::new("cmd-guard-cancel", cancel_label.clone(), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .a11y_label(cancel_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_COMMAND_GUARD_CANCEL))
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_cb(CommandGuardAction::Cancel, window, cx);
                    }),
            ),
        );

    if !pending.blocked {
        let execute_label = i18n.msg_shared(WorkbenchKey::CmdGuardExecute);
        right_actions = right_actions.child(
            div().flex_shrink_0().child(
                Button::new("cmd-guard-execute", execute_label.clone(), ct)
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Sm)
                    .icon(IconName::ShieldAlert)
                    .a11y_label(execute_label)
                    .focus_ring(focused_a11y_node == Some(A11Y_NODE_COMMAND_GUARD_EXECUTE))
                    .disabled(!can_execute)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        exec_cb(CommandGuardAction::Execute, window, cx);
                    }),
            ),
        );
    }

    footer = footer.child(right_actions);

    let modal_title = i18n.msg_shared(title_key);
    let modal = Modal::new("pawsh-command-guard-modal", ct)
        .width(500.0)
        .max_height(440.0)
        .scrollable(true)
        .title(modal_title.clone())
        .a11y_label(modal_title)
        .icon(IconName::ShieldAlert)
        .close_icon(IconName::Close)
        .presence(phase, progress)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_cb(CommandGuardAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body);

    let mut layer = div()
        .id("pawsh-command-guard-layer")
        .absolute()
        .inset_0()
        .child(modal);
    if !exiting {
        layer = layer.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    }
    layer.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_tracker_tracks_typing_backspace_paste_and_clear() {
        let mut tracker = SessionCommandLineTracker::new();
        let sid = SessionId::new();

        tracker.push_text(sid, "sudo rm -rfx");
        tracker.backspace(sid);
        tracker.push_text(sid, " /var/data");
        assert_eq!(tracker.current_line(sid), Some("sudo rm -rf /var/data"));

        tracker.clear(sid);
        assert_eq!(tracker.current_line(sid), None);

        tracker.push_paste(sid, "echo ok\nkubectl delete pod api");
        assert_eq!(tracker.current_line(sid), Some("kubectl delete pod api"));

        tracker.remove_session(sid);
        assert_eq!(tracker.current_line(sid), None);
    }
}
