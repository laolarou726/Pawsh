//! Preferences tab for `pawsh.scp`: enable drag-and-drop SCP, fallback remote directory,
//! SFTP fallback toggle, status-bar progress toggle, and recent transfer log.

use crate::PLUGIN_ID;
use crate::state::{ScpConfig, ScpTransferRecord, ScpTransferStatus, ScpUiMsg, format_bytes};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, IconName, WorkspaceRenderView, icon_action_button, quiet_chip, rgb_to_hsla,
    section_divider, section_header, toggle_row,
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

/// Renders the `SCP Transfer` Preferences tab.
pub fn render_settings_tab(
    cfg: &ScpConfig,
    editing_dir: bool,
    dir_draft: &str,
    history: &[ScpTransferRecord],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();

    let fallback_row = if editing_dir {
        div()
            .w_full()
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.focus_ring)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(theme.window_bg)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(theme.text)
                    .child(SharedString::from(format!("{dir_draft}▏"))),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(quiet_chip(
                        "scp-fallback-save",
                        view.t("scp.settings.fallback_dir.apply").into_owned(),
                        true,
                        false,
                        theme,
                        dispatch(sink, ScpUiMsg::CommitFallbackDir),
                    ))
                    .child(quiet_chip(
                        "scp-fallback-cancel",
                        view.t("scp.settings.fallback_dir.cancel").into_owned(),
                        false,
                        false,
                        theme,
                        dispatch(sink, ScpUiMsg::CancelEditFallbackDir),
                    )),
            )
    } else {
        div()
            .w_full()
            .py(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(view.t("scp.settings.fallback_dir.title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(view.t("scp.settings.fallback_dir.subtitle").into_owned()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .max_w(px(140.0))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(theme.control_bg)
                            .text_size(px(11.5))
                            .text_color(theme.text)
                            .truncate()
                            .child(SharedString::from(cfg.fallback_remote_dir.clone())),
                    )
                    .child(div().flex_shrink_0().child(icon_action_button(
                        "scp-fallback-edit",
                        IconName::Edit,
                        view.t("scp.settings.fallback_dir.edit").into_owned(),
                        false,
                        theme,
                        dispatch(sink, ScpUiMsg::BeginEditFallbackDir),
                    ))),
            )
    };

    let mut history_box = div()
        .w_full()
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    if history.is_empty() {
        history_box = history_box.child(
            div()
                .w_full()
                .p(px(12.0))
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("scp.settings.history.empty").into_owned()),
        );
    } else {
        for (idx, rec) in history.iter().take(15).enumerate() {
            let (badge_label, badge_color) = match &rec.status {
                ScpTransferStatus::Running => (
                    view.t("scp.settings.badge.running").into_owned(),
                    theme.accent,
                ),
                ScpTransferStatus::Completed {
                    used_sftp_fallback: false,
                } => (view.t("scp.settings.badge.scp").into_owned(), theme.success),
                ScpTransferStatus::Completed {
                    used_sftp_fallback: true,
                } => (
                    view.t("scp.settings.badge.sftp").into_owned(),
                    theme.success,
                ),
                ScpTransferStatus::Cancelled => (
                    view.t("scp.settings.badge.cancelled").into_owned(),
                    theme.warning,
                ),
                ScpTransferStatus::Failed(_) => (
                    view.t("scp.settings.badge.failed").into_owned(),
                    theme.danger,
                ),
            };

            let mut row = div()
                .w_full()
                .px(px(10.0))
                .py(px(7.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(SharedString::from(format!(
                                    "{} → {}:{}",
                                    rec.current_item, rec.host_label, rec.target_dir
                                ))),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(10.5))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(SharedString::from(format!(
                                    "{}/{} · {}",
                                    rec.items_completed,
                                    rec.items_total,
                                    format_bytes(rec.bytes_transferred)
                                ))),
                        ),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(rgb_to_hsla(
                            match &rec.status {
                                ScpTransferStatus::Running => theme.palette.colors.accent,
                                ScpTransferStatus::Completed { .. } => theme.palette.colors.success,
                                ScpTransferStatus::Cancelled => theme.palette.colors.warning,
                                ScpTransferStatus::Failed(_) => theme.palette.colors.danger,
                            },
                            0.14,
                        ))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(badge_color)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(SharedString::from(badge_label)),
                );

            if idx > 0 {
                row = row.border_t_1().border_color(theme.divider_hairline);
            }
            history_box = history_box.child(row);
        }
    }

    let mut history_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .truncate()
                .child(view.t("scp.settings.section.history").into_owned()),
        );
    if !history.is_empty() {
        history_header = history_header.child(div().flex_shrink_0().child(quiet_chip(
            "scp-clear-history",
            view.t("scp.settings.history.clear").into_owned(),
            false,
            false,
            theme,
            dispatch(sink, ScpUiMsg::ClearHistory),
        )));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(section_header(
            view.t("scp.settings.section.general").into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "scp-enabled",
            view.t("scp.settings.enabled.title").into_owned(),
            view.t("scp.settings.enabled.subtitle").into_owned(),
            cfg.enabled,
            theme,
            dispatch(sink, ScpUiMsg::SetEnabled(!cfg.enabled)),
        ))
        .child(toggle_row(
            "scp-sftp-fallback",
            view.t("scp.settings.sftp_fallback.title").into_owned(),
            view.t("scp.settings.sftp_fallback.subtitle").into_owned(),
            cfg.enable_sftp_fallback,
            theme,
            dispatch(sink, ScpUiMsg::SetSftpFallback(!cfg.enable_sftp_fallback)),
        ))
        .child(toggle_row(
            "scp-status-bar",
            view.t("scp.settings.status_bar.title").into_owned(),
            view.t("scp.settings.status_bar.subtitle").into_owned(),
            cfg.show_status_segment,
            theme,
            dispatch(
                sink,
                ScpUiMsg::SetShowStatusSegment(!cfg.show_status_segment),
            ),
        ))
        .child(fallback_row)
        .child(section_divider(theme))
        .child(history_header)
        .child(history_box)
        .into_any_element()
}
