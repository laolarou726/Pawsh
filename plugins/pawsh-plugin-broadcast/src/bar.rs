//! Titlebar trigger, bottom multi-window Broadcast Bar, and per-pane `"BROADCAST"` overlay pill.

use crate::{CMD_TOGGLE_BROADCAST, PLUGIN_ID};
use crate::state::{BroadcastMessage, BroadcastState, collect_targets, is_prod_env_tag};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_core::{SessionId, WindowId};
use pawsh_plugin_api::{BroadcastTargetInfo, CommandId, HostAction};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, PaneOverlayContext,
    ResolvedTheme, WorkspaceRenderView, icon_action_button, quiet_chip, render_icon, rgb_to_hsla,
};
use std::collections::HashSet;
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: BroadcastMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(HostAction::plugin_message(PLUGIN_ID, msg.clone()), window, cx);
    }
}

/// Renders the compact titlebar quick-toggle button for Broadcast Mode (`28×26px` icon button,
/// expanding only with a compact numeric count badge when broadcast mode is active with targets).
pub fn render_titlebar_toggle(
    state: &BroadcastState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let active = state.broadcast_open;
    let selected_count = state.selected_sessions.len();
    let show_count = active && selected_count > 0;

    let fg = if active {
        theme.accent
    } else {
        glass.tab_inactive_text
    };
    let bg = if active {
        theme.accent_subtle_bg
    } else {
        rgba(0x00000000).into()
    };
    let hover_bg = if active {
        rgb_to_hsla(
            theme.palette.colors.accent,
            if theme.palette.is_light { 0.20 } else { 0.24 },
        )
    } else {
        glass.control_hover_bg
    };

    let toggle_sink = Rc::clone(sink);
    let mut btn = div()
        .id("titlebar-broadcast-toggle")
        .h(px(26.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            toggle_sink(
                HostAction::InvokeCommand(CommandId::new(CMD_TOGGLE_BROADCAST)),
                window,
                cx,
            );
        })
        .child(render_icon(IconName::Zap, ICON_TOOLBAR, fg).flex_shrink_0());

    if show_count {
        btn = btn.px(px(6.0)).child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(4.0))
                .py(px(1.0))
                .rounded_full()
                .bg(rgb_to_hsla(
                    theme.palette.colors.accent,
                    if theme.palette.is_light { 0.18 } else { 0.24 },
                ))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .child(selected_count.to_string()),
        );
    } else {
        btn = btn.w(px(28.0));
    }

    btn.into_any_element()
}

/// Renders the dedicated bottom Broadcast Bar (`TerminalBarDock::Bottom`) with multi-window
/// target selector chips, production safety guard, and unified keyboard input box.
pub fn render_broadcast_bar(
    state: &BroadcastState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let targets = collect_targets(view);

    let total_count = targets.len();
    let selected_ids = state.active_selected_ids(&targets);
    let selected_count = selected_ids.len();
    let prod_count = state.selected_prod_count(&targets);
    let prod_blocked = state.is_blocked_by_prod_guard(&targets);

    let distinct_windows: HashSet<WindowId> = targets.iter().map(|t| t.window_id).collect();
    let multi_window = distinct_windows.len() > 1;

    let all_ids: Vec<SessionId> = targets.iter().map(|t| t.session_id).collect();
    let window_ids: Vec<SessionId> = targets
        .iter()
        .filter(|t| t.window_id == view.window_id)
        .map(|t| t.session_id)
        .collect();
    let non_prod_ids: Vec<SessionId> = targets
        .iter()
        .filter(|t| !is_prod_env_tag(t.env_tag.as_deref()))
        .map(|t| t.session_id)
        .collect();

    let selected_str = selected_count.to_string();
    let total_str = total_count.to_string();
    let count_label = view.t_args(
        "broadcast.bar.selected_count",
        &[("selected", &selected_str), ("total", &total_str)],
    );

    // Header row: badge + counts + quick target selection buttons
    let mut header_left = div()
        .flex()
        .items_center()
        .flex_wrap()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.accent_subtle_bg)
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.accent)
                .child(render_icon(IconName::Zap, ICON_SM - 2.0, theme.accent).flex_shrink_0())
                .child(view.t("broadcast.bar.badge").into_owned()),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(count_label),
        );

    if multi_window {
        let win_str = distinct_windows.len().to_string();
        header_left = header_left.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(view.t_args("broadcast.bar.windows_count", &[("windows", &win_str)])),
        );
    }

    if let Some((sent_targets, sent_bytes)) = state.last_broadcast {
        let b_s = sent_bytes.to_string();
        let c_s = sent_targets.to_string();
        header_left = header_left.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .text_color(theme.success)
                .child(view.t_args(
                    "broadcast.bar.sent_summary",
                    &[("bytes", &b_s), ("count", &c_s)],
                )),
        );
    }

    let quick_actions = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(4.0))
        .child(quiet_chip(
            "broadcast-select-all",
            view.t("broadcast.bar.select_all").into_owned(),
            total_count > 0 && selected_count == total_count,
            total_count == 0,
            theme,
            dispatch_msg(sink, BroadcastMessage::SelectAll(all_ids)),
        ))
        .child(quiet_chip(
            "broadcast-select-window",
            view.t("broadcast.bar.select_window").into_owned(),
            false,
            window_ids.is_empty(),
            theme,
            dispatch_msg(sink, BroadcastMessage::SelectCurrentWindow(window_ids)),
        ))
        .child(quiet_chip(
            "broadcast-select-non-prod",
            view.t("broadcast.bar.select_non_prod").into_owned(),
            false,
            non_prod_ids.is_empty(),
            theme,
            dispatch_msg(sink, BroadcastMessage::SelectNonProd(non_prod_ids)),
        ))
        .child(quiet_chip(
            "broadcast-select-none",
            view.t("broadcast.bar.select_none").into_owned(),
            false,
            selected_count == 0,
            theme,
            dispatch_msg(sink, BroadcastMessage::ClearTargets),
        ))
        .child(icon_action_button(
            "broadcast-close-bar",
            IconName::Close,
            view.t("broadcast.bar.close").into_owned(),
            false,
            theme,
            dispatch_msg(sink, BroadcastMessage::CloseMode),
        ));

    // Target selector chip wrap list
    let mut target_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));

    if targets.is_empty() {
        target_row = target_row.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("broadcast.bar.no_targets").into_owned()),
        );
    } else {
        for (idx, target) in targets.iter().enumerate() {
            let selected = state.selected_sessions.contains(&target.session_id);
            target_row = target_row.child(render_target_chip(
                idx,
                target,
                selected,
                multi_window,
                target.window_id == view.window_id,
                theme,
                sink,
            ));
        }
    }

    // Main bar container (bounded scrollable target chips prevent swallowing terminal height)
    let targets_scroll = div()
        .id("broadcast-targets-scroll")
        .w_full()
        .max_h(px(78.0))
        .overflow_y_scroll()
        .child(target_row);

    let mut bar = div()
        .id("pawsh-broadcast-bar")
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(px(12.0))
        .py(px(8.0))
        .bg(glass.status_bar_bg)
        .border_t_1()
        .border_color(if prod_count > 0 {
            glass.danger_border
        } else {
            theme.divider_hairline
        })
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(header_left)
                .child(quick_actions),
        )
        .child(targets_scroll);

    // Production safety guard strip (shown when any prod target is selected)
    if state.config.require_prod_confirm && prod_count > 0 {
        let p_str = prod_count.to_string();
        let warn_msg = view.t_args("broadcast.bar.prod_warning", &[("count", &p_str)]);
        let confirm_label = if state.prod_confirmed {
            view.t("broadcast.bar.prod_armed").into_owned()
        } else {
            view.t("broadcast.bar.prod_confirm").into_owned()
        };
        let banner_bg = if state.prod_confirmed {
            glass.warning_tint
        } else {
            glass.danger_tint
        };
        let banner_border = if state.prod_confirmed {
            glass.warning_border
        } else {
            glass.danger_border
        };
        let banner_fg = if state.prod_confirmed {
            theme.warning
        } else {
            theme.danger
        };

        bar = bar.child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(banner_bg)
                .border_1()
                .border_color(banner_border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(banner_fg)
                        .child(render_icon(IconName::ShieldAlert, ICON_SM, banner_fg).flex_shrink_0())
                        .child(div().flex_1().min_w(px(0.0)).child(warn_msg)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(quiet_chip(
                            "broadcast-prod-confirm-toggle",
                            confirm_label,
                            state.prod_confirmed,
                            false,
                            theme,
                            dispatch_msg(sink, BroadcastMessage::ToggleProdConfirmed),
                        )),
                ),
        );
    }

    // Unified command input box + Send / Ctrl+C / Clear controls
    let (before, after) = state.split_input_at_cursor();
    let placeholder = if selected_count == 0 {
        view.t("broadcast.bar.placeholder_empty").into_owned()
    } else {
        view.t_args("broadcast.bar.placeholder", &[("count", &selected_str)])
    };

    let focus_click = dispatch_msg(sink, BroadcastMessage::FocusInput);
    let mut input_content = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .overflow_hidden()
        .text_size(px(12.0));

    if state.input_buffer.is_empty() {
        if state.input_focused {
            input_content = input_content.child(
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .mr(px(2.0))
                    .flex_shrink_0()
                    .bg(theme.accent),
            );
        }
        input_content = input_content.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(placeholder),
        );
    } else {
        if !before.is_empty() {
            input_content = input_content.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(theme.text)
                    .child(before.to_string()),
            );
        }
        if state.input_focused {
            input_content = input_content.child(
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .bg(theme.accent),
            );
        }
        if !after.is_empty() {
            input_content = input_content.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(theme.text)
                    .child(after.to_string()),
            );
        }
    }

    let input_box = div()
        .id("broadcast-command-input")
        .flex_1()
        .min_w(px(0.0))
        .h(px(28.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .bg(theme.window_bg)
        .border_1()
        .border_color(if state.input_focused {
            theme.accent
        } else {
            theme.subtle_border
        })
        .flex()
        .items_center()
        .gap(px(6.0))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            focus_click(window, cx);
        })
        .child(
            render_icon(
                IconName::Terminal,
                ICON_SM,
                if state.input_focused {
                    theme.accent
                } else {
                    theme.text_muted
                },
            )
            .flex_shrink_0(),
        )
        .child(input_content);

    let send_targets = targets.clone();
    let ctrl_c_targets = targets;
    let can_send = selected_count > 0 && !prod_blocked;

    let send_btn = render_send_button(
        view.t("broadcast.bar.send").into_owned(),
        can_send,
        theme,
        dispatch_msg(
            sink,
            BroadcastMessage::SendCurrentInput {
                targets: send_targets,
                append_cr: true,
            },
        ),
    );

    let input_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(input_box)
        .child(send_btn)
        .child(
            div().flex_shrink_0().child(quiet_chip(
                "broadcast-ctrl-c-btn",
                view.t("broadcast.bar.ctrl_c").into_owned(),
                false,
                !can_send,
                theme,
                dispatch_msg(
                    sink,
                    BroadcastMessage::SendRawBytes {
                        targets: ctrl_c_targets,
                        bytes: vec![0x03],
                    },
                ),
            )),
        )
        .child(
            div().flex_shrink_0().child(quiet_chip(
                "broadcast-clear-input-btn",
                view.t("broadcast.bar.clear").into_owned(),
                false,
                state.input_buffer.is_empty(),
                theme,
                dispatch_msg(sink, BroadcastMessage::ClearInput),
            )),
        );

    bar.child(input_row).into_any_element()
}

fn render_send_button(
    label: String,
    enabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let (bg, hover_bg, fg) = if enabled {
        (
            theme.accent_subtle_bg,
            rgb_to_hsla(
                theme.palette.colors.accent,
                if theme.palette.is_light { 0.20 } else { 0.24 },
            ),
            theme.accent,
        )
    } else {
        (
            theme.control_bg,
            theme.control_bg,
            rgb_to_hsla(theme.palette.colors.text_muted, 0.45),
        )
    };

    let mut btn = div()
        .id("broadcast-send-btn")
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(render_icon(IconName::ArrowUp, ICON_SM, fg).flex_shrink_0())
        .child(label);

    if enabled {
        btn = btn
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }

    btn.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_target_chip(
    idx: usize,
    target: &BroadcastTargetInfo,
    selected: bool,
    multi_window: bool,
    is_current_window: bool,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let is_prod = is_prod_env_tag(target.env_tag.as_deref());
    let bg = if selected {
        if is_prod {
            rgb_to_hsla(theme.palette.colors.danger, 0.16)
        } else {
            theme.accent_subtle_bg
        }
    } else {
        theme.control_bg
    };
    let border = if selected {
        if is_prod {
            theme.danger
        } else {
            theme.accent
        }
    } else {
        theme.subtle_border
    };
    let dot_color = if target.connected {
        theme.success
    } else {
        theme.text_muted
    };
    let label_fg = if selected {
        theme.text
    } else {
        theme.text_muted
    };
    let hover_bg = theme.control_hover_bg;

    let display_label = if multi_window && !is_current_window {
        format!("{} · {}", target.window_title, target.label)
    } else {
        target.label.clone()
    };

    let on_toggle = dispatch_msg(sink, BroadcastMessage::ToggleTarget(target.session_id));
    let mut chip = div()
        .id(SharedString::from(format!("broadcast-target-{idx}")))
        .h(px(22.0))
        .max_w(px(220.0))
        .flex_shrink_0()
        .overflow_hidden()
        .px(px(7.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.0))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(label_fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            on_toggle(window, cx);
        })
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(
            div()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .child(display_label),
        );

    if let Some(tag) = target.env_tag.as_deref()
        && !tag.trim().is_empty()
    {
        let tag_rgb = if is_prod {
            theme.palette.colors.danger
        } else {
            theme.palette.colors.warning
        };
        let tag_fg = if theme.palette.is_light {
            rgb_to_hsla(tag_rgb.lerp(theme.palette.colors.text, 0.30), 1.0)
        } else {
            rgb_to_hsla(tag_rgb, 1.0)
        };
        chip = chip.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(
                    tag_rgb,
                    if theme.palette.is_light { 0.16 } else { 0.20 },
                ))
                .text_size(px(9.5))
                .font_weight(FontWeight::BOLD)
                .text_color(tag_fg)
                .child(tag.to_ascii_uppercase()),
        );
    }

    chip.into_any_element()
}

/// Renders a subtle non-interactive `"BROADCAST"` indicator pill on every pane currently selected
/// as a broadcast target (positioned at top-left so it never collides with top-right command block
/// pills or the right scrollbar).
pub fn render_pane_broadcast_overlay(
    state: &BroadcastState,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
) -> Vec<AnyElement> {
    if !state.broadcast_open || !state.selected_sessions.contains(&ctx.session_id) {
        return Vec::new();
    }

    let theme = view.theme.as_ref();
    let is_prod = is_prod_env_tag(ctx.target.env_tag.as_deref());
    let badge_rgb = if is_prod {
        theme.palette.colors.danger
    } else {
        theme.palette.colors.accent
    };
    let badge_fg = if theme.palette.is_light {
        rgb_to_hsla(badge_rgb.lerp(theme.palette.colors.text, 0.28), 1.0)
    } else {
        rgb_to_hsla(badge_rgb, 1.0)
    };
    let badge_bg = rgb_to_hsla(badge_rgb, if theme.palette.is_light { 0.15 } else { 0.20 });
    let badge_border = rgb_to_hsla(badge_rgb, 0.55);

    vec![
        // Subtle top accent hairline marking active broadcast target
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(2.0))
            .bg(rgb_to_hsla(badge_rgb, 0.72))
            .into_any_element(),
        // Compact non-interactive top-left badge pill (clear of right scrollbar & command-block pills)
        div()
            .absolute()
            .top(px(6.0))
            .left(px(10.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .bg(badge_bg)
            .border_1()
            .border_color(badge_border)
            .whitespace_nowrap()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::BOLD)
            .text_color(badge_fg)
            .child(render_icon(IconName::Zap, ICON_SM - 3.0, badge_fg).flex_shrink_0())
            .child(view.t("broadcast.overlay.badge").into_owned())
            .into_any_element(),
    ]
}
