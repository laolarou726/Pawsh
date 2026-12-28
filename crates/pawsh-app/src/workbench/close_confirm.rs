//! Z5 confirmation modal shown before closing a window (or quitting Pawsh) when one or more
//! live terminal sessions are active.

use crate::i18n::WorkbenchKey;
use crate::workbench::a11y::{
    A11Y_NODE_CLOSE_CONFIRM_CANCEL, A11Y_NODE_CLOSE_CONFIRM_CONFIRM,
    A11Y_NODE_CLOSE_CONFIRM_REMEMBER,
};
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, ParentElement, Styled, Window, div};
use pawsh_components::{Badge, Button, ButtonVariant, Checkbox, ControlSize, Modal, Tone};
use pawsh_core::{I18nSnapshot, PaneId, SessionId, TabId};
use pawsh_motion::{MotionPolicy, PresencePhase};
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::A11yNodeId;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::rc::Rc;

/// Maximum number of active session rows rendered inline inside the confirmation modal
/// before collapsing the remainder into a `+N more` overflow line.
pub const MAX_VISIBLE_SESSIONS: usize = 5;

/// Whether the user attempted to close a single window or quit the entire application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseConfirmIntent {
    CloseWindow,
    QuitApp,
}

/// Lightweight summary of one active session displayed in the close-confirmation list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseConfirmSessionItem {
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub title: String,
    pub is_remote: bool,
    pub running_command: Option<String>,
}

/// Interactive actions emitted by the close-window confirmation modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseConfirmAction {
    Cancel,
    ToggleRemember,
    Confirm,
}

pub type CloseConfirmCallback = Rc<dyn Fn(CloseConfirmAction, &mut Window, &mut App)>;

/// Splits `sessions` into the visible inline rows (capped at [`MAX_VISIBLE_SESSIONS`]) and
/// the overflow count of additional hidden sessions.
pub fn partition_visible_sessions(
    sessions: &[CloseConfirmSessionItem],
) -> (&[CloseConfirmSessionItem], usize) {
    let visible = sessions.len().min(MAX_VISIBLE_SESSIONS);
    (&sessions[..visible], sessions.len().saturating_sub(visible))
}

/// Renders the Z5 blocking close-window confirmation modal using `pawsh-components` primitives.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI modal renderer threads independent close intent, session list, theme, and callback"
)]
pub fn render_close_confirm_modal(
    intent: CloseConfirmIntent,
    sessions: &[CloseConfirmSessionItem],
    remember_exit_immediately: bool,
    focused_a11y_node: Option<A11yNodeId>,
    presence: (PresencePhase, f32),
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CloseConfirmCallback,
) -> AnyElement {
    let comp = &theme.components;
    let exiting = presence.0 == PresencePhase::Exiting;
    let count = sessions.len();

    let title = match intent {
        CloseConfirmIntent::CloseWindow => i18n.msg_shared(WorkbenchKey::CloseConfirmTitleWindow),
        CloseConfirmIntent::QuitApp => i18n.msg_shared(WorkbenchKey::CloseConfirmTitleQuit),
    };
    let subtitle = i18n.fmt_shared(WorkbenchKey::close_confirm_subtitle(count));
    let confirm_label = match intent {
        CloseConfirmIntent::CloseWindow => i18n.msg_shared(WorkbenchKey::CloseConfirmWindow),
        CloseConfirmIntent::QuitApp => i18n.msg_shared(WorkbenchKey::CloseConfirmQuit),
    };

    let (visible, overflow) = partition_visible_sessions(sessions);

    let mut session_list = div()
        .w_full()
        .rounded(ui_rem(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col();

    for (idx, item) in visible.iter().enumerate() {
        let mut row = div()
            .w_full()
            .px(ui_rem(10.0))
            .py(ui_rem(7.0))
            .flex()
            .items_center()
            .gap(ui_rem(8.0));
        if idx > 0 {
            row = row.border_t_1().border_color(theme.subtle_border);
        }

        let (icon_name, icon_color) = if item.is_remote {
            (IconName::Server, theme.accent)
        } else {
            (IconName::Terminal, theme.text_muted)
        };

        row = row
            .child(render_icon(icon_name, ICON_SM, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .whitespace_nowrap()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .truncate()
                    .child(item.title.clone()),
            );

        if item.is_remote {
            row = row.child(
                div().flex_shrink_0().child(
                    Badge::new(i18n.msg_shared(WorkbenchKey::CloseConfirmBadgeSsh), comp)
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs),
                ),
            );
        }

        if let Some(cmd) = item.running_command.as_deref().filter(|c| !c.is_empty()) {
            row = row.child(
                div().flex_shrink_0().child(
                    Badge::new(cmd.to_string(), comp)
                        .tone(Tone::Accent)
                        .monospace(true)
                        .max_width(128.0)
                        .size(ControlSize::Xs),
                ),
            );
        }

        session_list = session_list.child(row);
    }

    if overflow > 0 {
        session_list = session_list.child(
            div()
                .w_full()
                .px(ui_rem(10.0))
                .py(ui_rem(6.0))
                .border_t_1()
                .border_color(theme.subtle_border)
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(i18n.fmt_shared(WorkbenchKey::close_confirm_more_sessions(overflow))),
        );
    }

    let cb_toggle = on_action.clone();
    let remember_label = i18n.msg_shared(WorkbenchKey::CloseConfirmDontAskAgain);
    let remember_checkbox = Checkbox::new(
        "close-confirm-remember",
        remember_exit_immediately,
        IconName::Check,
        comp,
    )
    .label(remember_label.clone())
    .a11y_label(remember_label)
    .focus_ring(focused_a11y_node == Some(A11Y_NODE_CLOSE_CONFIRM_REMEMBER))
    .disabled(exiting)
    .motion(motion)
    .on_toggle(move |window, cx| {
        cb_toggle(CloseConfirmAction::ToggleRemember, window, cx);
    });

    let body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(12.0))
        .child(session_list)
        .child(remember_checkbox);

    let cb_cancel = on_action.clone();
    let cb_confirm = on_action.clone();
    let cb_dismiss = on_action.clone();

    let cancel_label = i18n.msg_shared(WorkbenchKey::CloseConfirmCancel);
    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new("close-confirm-cancel", cancel_label.clone(), comp)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .a11y_label(cancel_label.clone())
                .focus_ring(focused_a11y_node == Some(A11Y_NODE_CLOSE_CONFIRM_CANCEL))
                .disabled(exiting)
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_cancel(CloseConfirmAction::Cancel, window, cx);
                }),
        )
        .child(
            Button::new("close-confirm-confirm", confirm_label.clone(), comp)
                .variant(ButtonVariant::Danger)
                .size(ControlSize::Sm)
                .a11y_label(confirm_label)
                .focus_ring(focused_a11y_node == Some(A11Y_NODE_CLOSE_CONFIRM_CONFIRM))
                .disabled(exiting)
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_confirm(CloseConfirmAction::Confirm, window, cx);
                }),
        );

    Modal::new("close-confirm-modal", comp)
        .title(title.clone())
        .a11y_label(title)
        .subtitle(subtitle)
        .icon(IconName::AlertTriangle)
        .close_icon(IconName::Close)
        .close_tooltip(cancel_label)
        .width(440.0)
        .max_height(420.0)
        .scrollable(true)
        .presence(presence.0, presence.1)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            cb_dismiss(CloseConfirmAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(idx: usize) -> CloseConfirmSessionItem {
        CloseConfirmSessionItem {
            tab_id: TabId::new(),
            pane_id: PaneId::new(),
            session_id: SessionId::new(),
            title: format!("Session {idx}"),
            is_remote: idx % 2 == 1,
            running_command: (idx == 0).then(|| "cargo test".to_string()),
        }
    }

    #[test]
    fn partition_visible_sessions_caps_at_five_and_counts_overflow() {
        let three: Vec<_> = (0..3).map(sample_item).collect();
        let (vis3, ov3) = partition_visible_sessions(&three);
        assert_eq!(vis3.len(), 3);
        assert_eq!(ov3, 0);

        let five: Vec<_> = (0..5).map(sample_item).collect();
        let (vis5, ov5) = partition_visible_sessions(&five);
        assert_eq!(vis5.len(), 5);
        assert_eq!(ov5, 0);

        let eight: Vec<_> = (0..8).map(sample_item).collect();
        let (vis8, ov8) = partition_visible_sessions(&eight);
        assert_eq!(vis8.len(), MAX_VISIBLE_SESSIONS);
        assert_eq!(ov8, 3);
    }
}
