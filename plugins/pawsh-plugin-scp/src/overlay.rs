//! Per-pane GPUI 0.3 overlay for `pawsh.scp`:
//! - Translucent drag-over drop zone highlighting target SSH `user@host` and remote destination dir
//! - Floating bottom-right live transfer progress toast pills with progress bar, speed, and Cancel/Dismiss

use crate::PLUGIN_ID;
use crate::state::{
    DropHoverState, ScpSharedState, ScpTransferRecord, ScpTransferStatus, ScpUiMsg, format_bytes,
    format_rate,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, div, px, relative,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, PaneOverlayContext, ResolvedTheme, WorkspaceRenderView,
    overlay_shadow, quiet_chip, quiet_icon_button, render_icon, rgb_to_hsla,
};
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: ScpUiMsg,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the SCP drop-zone overlay and/or live transfer progress toasts for `ctx.pane_id`.
pub fn render_scp_overlay(
    shared: &ScpSharedState,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !shared.is_active() || !shared.config().enabled {
        return Vec::new();
    }

    let hover = shared.hover_for_pane(ctx.pane_id).or_else(|| {
        if ctx.is_file_drag_over
            && let Some(live) = shared.session_registry().get(ctx.session_id)
            && live.is_connected()
        {
            Some(DropHoverState {
                pane_id: ctx.pane_id,
                session_id: ctx.session_id,
                host_label: live.profile().display_address(),
                target_dir: shared.resolve_display_target_dir(ctx.session_id),
                file_count: 0,
            })
        } else {
            None
        }
    });

    let toasts = shared.visible_toasts_for_pane(ctx.pane_id);
    if hover.is_none() && toasts.is_empty() {
        return Vec::new();
    }

    let theme = view.theme.as_ref();
    let mut elements = Vec::with_capacity(2);

    if let Some(h) = hover {
        elements.push(render_drop_zone(&h, view, theme));
    }

    if !toasts.is_empty() {
        let pane_w = f32::from(ctx.pane_bounds.size.width);
        elements.push(render_toast_stack(
            ctx.pane_id.as_u64(),
            pane_w,
            &toasts,
            view,
            theme,
            sink,
        ));
    }

    elements
}

fn render_drop_zone(
    hover: &DropHoverState,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let headline = if hover.file_count > 0 {
        view.t_args(
            "scp.overlay.drop_title",
            &[("count", &hover.file_count.to_string())],
        )
    } else {
        view.t("scp.overlay.drop_single").into_owned()
    };

    let host_line = view.t_args("scp.overlay.target_host", &[("host", &hover.host_label)]);
    let dir_line = view.t_args("scp.overlay.target_dir", &[("dir", &hover.target_dir)]);

    let scrim_bg = rgb_to_hsla(
        theme.palette.colors.bg,
        if theme.palette.is_light { 0.72 } else { 0.74 },
    );
    let badge_bg = theme.accent_subtle_bg;

    div()
        .absolute()
        .inset(px(8.0))
        .rounded(px(10.0))
        .bg(scrim_bg)
        .border_2()
        .border_color(theme.accent)
        .overflow_hidden()
        .p(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .max_w_full()
                .px(px(20.0))
                .py(px(16.0))
                .rounded(px(10.0))
                .bg(theme.popover_bg)
                .border_1()
                .border_color(theme.overlay_border)
                .shadow(overlay_shadow(theme))
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(38.0))
                        .h(px(38.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(badge_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_icon(IconName::ArrowUp, 18.0, theme.accent)),
                )
                .child(
                    div()
                        .max_w_full()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(SharedString::from(headline)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .max_w_full()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(theme.pill_bg)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(SharedString::from(host_line)),
                        )
                        .child(
                            div()
                                .max_w_full()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(badge_bg)
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.accent)
                                .truncate()
                                .child(SharedString::from(dir_line)),
                        ),
                ),
        )
        .into_any_element()
}

fn render_toast_stack(
    pane_id_u64: u64,
    pane_width_px: f32,
    toasts: &[ScpTransferRecord],
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let stack_width = if pane_width_px.is_finite() && pane_width_px > 40.0 {
        (pane_width_px - 28.0).clamp(200.0, 310.0)
    } else {
        310.0
    };
    let mut stack = div()
        .id(("scp-toast-stack", pane_id_u64))
        .absolute()
        .right(px(18.0))
        .bottom(px(36.0))
        .w(px(stack_width))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap(px(6.0));

    for rec in toasts {
        stack = stack.child(render_single_toast(rec, view, theme, sink));
    }

    stack.into_any_element()
}

fn render_single_toast(
    rec: &ScpTransferRecord,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let frac = rec.fraction();
    let (accent_color, icon, title_line, subtitle_line) = match &rec.status {
        ScpTransferStatus::Running => {
            let title = view.t_args(
                "scp.toast.uploading",
                &[
                    ("done", &rec.items_completed.to_string()),
                    ("total", &rec.items_total.to_string()),
                ],
            );
            let sub = format!(
                "{} · {} / {} · {}",
                rec.current_item,
                format_bytes(rec.bytes_transferred),
                format_bytes(rec.total_bytes),
                format_rate(rec.speed_bytes_per_sec)
            );
            (theme.accent, IconName::ArrowUp, title, sub)
        }
        ScpTransferStatus::Completed { used_sftp_fallback } => {
            let key = if *used_sftp_fallback {
                "scp.toast.completed_sftp"
            } else {
                "scp.toast.completed_scp"
            };
            let title = view.t_args(key, &[("count", &rec.items_completed.to_string())]);
            let sub = format!(
                "{} → {} ({})",
                rec.host_label,
                rec.target_dir,
                format_bytes(rec.bytes_transferred)
            );
            (theme.success, IconName::Check, title, sub)
        }
        ScpTransferStatus::Cancelled => (
            theme.warning,
            IconName::Close,
            view.t("scp.toast.cancelled").into_owned(),
            format!("{} → {}", rec.current_item, rec.target_dir),
        ),
        ScpTransferStatus::Failed(err) => (
            theme.danger,
            IconName::ShieldAlert,
            view.t_args("scp.toast.failed", &[("error", err)]),
            format!("{} → {}", rec.host_label, rec.target_dir),
        ),
    };

    let action_btn: AnyElement = if rec.status.is_running() {
        quiet_chip(
            format!("scp-toast-cancel-{}", rec.id.0),
            view.t("scp.toast.cancel").into_owned(),
            false,
            false,
            theme,
            dispatch(sink, ScpUiMsg::CancelTransfer(rec.id)),
        )
        .into_any_element()
    } else {
        quiet_icon_button(
            format!("scp-toast-dismiss-{}", rec.id.0),
            IconName::Close,
            ICON_SM - 2.0,
            20.0,
            false,
            theme,
            dispatch(sink, ScpUiMsg::DismissToast(rec.id)),
        )
        .into_any_element()
    };

    let mut card = div()
        .w_full()
        .px(px(11.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(overlay_shadow(theme))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .child(render_icon(icon, 14.0, accent_color).flex_shrink_0())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(SharedString::from(title_line)),
                        ),
                )
                .child(div().flex_shrink_0().child(action_btn)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(SharedString::from(subtitle_line)),
        );

    if rec.status.is_running() {
        card = card.child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .overflow_hidden()
                .bg(theme.control_active_bg)
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded_full()
                        .bg(theme.accent),
                ),
        );
    }

    card.into_any_element()
}
