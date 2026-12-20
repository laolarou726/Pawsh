//! GPUI 0.3 views for `pawsh.sftp`:
//! - Full dual-pane file manager (`render_workspace_view`) for Workspace Tabs & Standalone OS Windows
//! - Streamlined right-docked browser (`render_right_drawer`) bound to the active SSH window/session

use crate::PLUGIN_ID;
use crate::state::{
    LocalEntry, SftpActiveInput, SftpConnectionState, SftpInstanceSnapshot, SftpUiMsg, SortColumn,
};
use crate::transfers::{
    TransferDirection, TransferItem, TransferStatus, format_bytes, format_mtime,
    format_permissions_octal, format_permissions_rwx, format_rate, remote_breadcrumbs,
};
use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, relative,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{SftpDirEntry, SftpFileKind, SshProfile};
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView, icon_action_button,
    quiet_chip, quiet_icon_button, render_icon, rgb_to_hsla,
};
use std::rc::Rc;

const COL_SIZE_WIDTH: f32 = 64.0;
const COL_PERMS_WIDTH: f32 = 74.0;
const COL_MODIFIED_WIDTH: f32 = 108.0;
const COL_ACTION_WIDTH: f32 = 20.0;

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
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

/// Compact inline row action button that explicitly stops mouse/click propagation so clicking
/// a directory chevron or upload/download button never bubbles to the parent row's `on_click`.
fn row_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let hover_bg = theme.control_hover_bg;
    div()
        .id(id.into())
        .w(px(20.0))
        .h(px(20.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .flex_shrink_0()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(render_icon(icon, 12.0, theme.text_muted))
        .into_any_element()
}

/// Renders the right-docked SFTP browser drawer bound to the active/locked SSH session.
#[allow(clippy::too_many_arguments)]
pub fn render_drawer(
    snap: &SftpInstanceSnapshot,
    transfers: &[TransferItem],
    queue_expanded: bool,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    drawer_width_px: u32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Folder, 15.0, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.t("sftp.drawer.title").into_owned()),
                )
                .child(mode_pill(snap, view, theme)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-follow"),
                    if snap.follow_active_ssh {
                        IconName::Wifi
                    } else {
                        IconName::Lock
                    },
                    ICON_SM,
                    24.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::ToggleFollowActiveSsh(key)),
                ))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-to-tab"),
                    IconName::Layers,
                    ICON_SM,
                    24.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::OpenBoundTab(snap.bound_session_id)),
                ))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-popout"),
                    IconName::Maximize,
                    ICON_SM,
                    24.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::OpenStandaloneWindow),
                ))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-close"),
                    IconName::Close,
                    ICON_SM,
                    24.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::SetDrawerOpen(false)),
                )),
        );

    let viewport_w = f32::from(view.viewport_size.width);
    let effective_drawer_w = if viewport_w.is_finite() && viewport_w > 480.0 {
        (drawer_width_px as f32).min((viewport_w * 0.45).max(260.0))
    } else {
        drawer_width_px as f32
    };

    let mut body = div()
        .w(px(effective_drawer_w))
        .h_full()
        .flex_shrink_0()
        .bg(theme.sidebar_bg)
        .border_l_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(render_connection_strip(snap, true, view, sink));

    if let Some(banner) = render_status_banner(snap, theme, sink) {
        body = body.child(banner);
    }
    if let Some(prompt) = render_active_input_bar(snap, view, sink) {
        body = body.child(prompt);
    }
    if let Some(confirm) = render_delete_confirm_bar(snap, view, sink) {
        body = body.child(confirm);
    }

    if snap.connection.is_connected() {
        body = body
            .child(render_remote_nav_bar(snap, true, view, sink))
            .child(render_drawer_actions_bar(snap, view, sink))
            .child(render_remote_file_list(snap, true, view, sink));
    } else {
        body = body.child(render_disconnected_panel(
            snap,
            true,
            live_sessions,
            saved_profiles,
            view,
            sink,
        ));
    }

    body = body.child(render_transfer_queue(
        transfers,
        queue_expanded,
        true,
        view,
        sink,
    ));

    body.into_any_element()
}

/// Renders the full dual-pane SFTP workspace view (used in Workspace Tabs & Standalone OS Windows).
pub fn render_workspace_view(
    snap: &SftpInstanceSnapshot,
    transfers: &[TransferItem],
    queue_expanded: bool,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    // Top bar: title, mode badge, connection controls, window/dock switcher.
    let mut top_right = div()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    if key.is_standalone() {
        top_right = top_right.child(icon_action_button(
            format!("sftp-{slug}-dock-btn"),
            IconName::Sidebar,
            view.t("sftp.action.dock_drawer").into_owned(),
            false,
            theme,
            dispatch(sink, SftpUiMsg::DockBoundSession(None)),
        ));
    } else {
        top_right = top_right.child(icon_action_button(
            format!("sftp-{slug}-dock-btn"),
            IconName::Sidebar,
            view.t("sftp.action.dock_drawer").into_owned(),
            false,
            theme,
            dispatch(sink, SftpUiMsg::DockBoundSession(snap.bound_session_id)),
        ));
    }

    top_right = top_right
        .child(icon_action_button(
            format!("sftp-{slug}-popout-win"),
            IconName::Maximize,
            view.t("sftp.action.popout_window").into_owned(),
            false,
            theme,
            dispatch(sink, SftpUiMsg::OpenStandaloneWindow),
        ))
        .child(quiet_chip(
            format!("sftp-{slug}-hidden"),
            if snap.show_hidden {
                view.t("sftp.action.hidden_show").into_owned()
            } else {
                view.t("sftp.action.hidden_hide").into_owned()
            },
            snap.show_hidden,
            false,
            theme,
            dispatch(sink, SftpUiMsg::ToggleShowHidden(key)),
        ));

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(10.0))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w(px(160.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_icon(IconName::Folder, 17.0, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.t("sftp.title").into_owned()),
                )
                .child(mode_pill(snap, view, theme)),
        )
        .child(top_right);

    let mut root = div()
        .size_full()
        .bg(theme.window_bg)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(render_connection_strip(snap, false, view, sink));

    if let Some(banner) = render_status_banner(snap, theme, sink) {
        root = root.child(banner);
    }
    if let Some(prompt) = render_active_input_bar(snap, view, sink) {
        root = root.child(prompt);
    }
    if let Some(confirm) = render_delete_confirm_bar(snap, view, sink) {
        root = root.child(confirm);
    }

    // Action toolbar across Local <-> Remote panes
    root = root.child(render_dual_pane_toolbar(snap, view, sink));

    // Dual-pane split area (Local Files | Remote SFTP)
    let left_pane = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_r_1()
        .border_color(theme.divider_hairline)
        .child(render_local_nav_bar(snap, view, sink))
        .child(render_local_file_list(snap, view, sink));

    let mut right_pane = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden();

    if snap.connection.is_connected() {
        right_pane = right_pane
            .child(render_remote_nav_bar(snap, false, view, sink))
            .child(render_remote_file_list(snap, false, view, sink));
    } else {
        right_pane = right_pane.child(render_disconnected_panel(
            snap,
            false,
            live_sessions,
            saved_profiles,
            view,
            sink,
        ));
    }

    root = root
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(left_pane)
                .child(right_pane),
        )
        .child(render_transfer_queue(
            transfers,
            queue_expanded,
            false,
            view,
            sink,
        ));

    root.into_any_element()
}

fn mode_pill(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let is_bound = matches!(
        snap.connection,
        SftpConnectionState::Connected {
            binding: pawsh_ssh::SftpBinding::BoundToSession(_),
            ..
        }
    ) || !snap.key.is_standalone();
    let label = if is_bound {
        view.t("sftp.mode.bound").into_owned()
    } else {
        view.t("sftp.mode.standalone").into_owned()
    };
    let bg = if is_bound {
        theme.accent_subtle_bg
    } else {
        theme.pill_bg
    };
    let fg = if is_bound {
        theme.accent
    } else {
        theme.text_muted
    };
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .bg(bg)
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(label)
        .into_any_element()
}

fn render_connection_strip(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let (dot_color, status_text) = match &snap.connection {
        SftpConnectionState::Disconnected => (
            theme.text_muted,
            view.t("sftp.status.disconnected").into_owned(),
        ),
        SftpConnectionState::Connecting { label } => (
            theme.warning,
            view.t_args("sftp.status.connecting", &[("host", label)]),
        ),
        SftpConnectionState::Connected { label, .. } => (
            theme.success,
            view.t_args("sftp.status.connected", &[("host", label)]),
        ),
        SftpConnectionState::Reconnecting { .. } => (
            theme.warning,
            view.t("sftp.status.reconnecting").into_owned(),
        ),
        SftpConnectionState::Error(err) => (
            theme.danger,
            view.t_args("sftp.status.error", &[("error", err)]),
        ),
    };

    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { 10.0 } else { 14.0 }))
        .py(px(6.0))
        .bg(theme.control_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(dot_color)
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .truncate()
                        .child(SharedString::from(status_text)),
                ),
        );

    let right = if snap.connection.is_connected() {
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .child(quiet_icon_button(
                format!("sftp-{slug}-conn-refresh"),
                IconName::RefreshCw,
                ICON_SM,
                22.0,
                false,
                theme,
                dispatch(sink, SftpUiMsg::RefreshRemote(key)),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-disconnect"),
                view.t("sftp.action.disconnect").into_owned(),
                false,
                false,
                theme,
                dispatch(sink, SftpUiMsg::Disconnect(key)),
            ))
    } else {
        let qc_initial = snap.quick_connect_draft.clone();
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0()
            .max_w(px(160.0))
            .overflow_hidden()
            .child(quiet_chip(
                format!("sftp-{slug}-qc-btn"),
                if qc_initial.is_empty() {
                    view.t("sftp.action.connect").into_owned()
                } else {
                    qc_initial.clone()
                },
                true,
                false,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::QuickConnect,
                        initial: qc_initial,
                    },
                ),
            ))
    };

    row = row.child(right);
    row.into_any_element()
}

fn render_status_banner(
    snap: &SftpInstanceSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (is_err, msg) = snap.status_banner.as_ref()?;
    let slug = snap.key.id_slug();
    let (bg, fg) = if *is_err {
        (rgb_to_hsla(theme.palette.colors.danger, 0.14), theme.danger)
    } else {
        (
            rgb_to_hsla(theme.palette.colors.success, 0.14),
            theme.success,
        )
    };
    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(5.0))
            .bg(bg)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.0))
                    .text_color(fg)
                    .overflow_hidden()
                    .child(SharedString::from(msg.clone())),
            )
            .child(div().flex_shrink_0().child(quiet_icon_button(
                format!("sftp-{slug}-banner-dismiss"),
                IconName::Close,
                12.0,
                18.0,
                false,
                theme,
                dispatch(sink, SftpUiMsg::ClearBanner(snap.key)),
            )))
            .into_any_element(),
    )
}

fn render_active_input_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if !snap.active_input.is_active() {
        return None;
    }
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let placeholder = match &snap.active_input {
        SftpActiveInput::QuickConnect => view.t("sftp.placeholder.quick_connect").into_owned(),
        SftpActiveInput::LocalPath => view.t("sftp.placeholder.local_path").into_owned(),
        SftpActiveInput::RemotePath => view.t("sftp.placeholder.remote_path").into_owned(),
        SftpActiveInput::SearchFilter => view.t("sftp.placeholder.search").into_owned(),
        SftpActiveInput::NewFolder => view.t("sftp.placeholder.new_folder").into_owned(),
        SftpActiveInput::Rename { .. } => view.t("sftp.placeholder.rename").into_owned(),
        SftpActiveInput::Chmod { .. } => view.t("sftp.placeholder.chmod").into_owned(),
        SftpActiveInput::UploadLocalPath => view.t("sftp.placeholder.upload_path").into_owned(),
        SftpActiveInput::None => String::new(),
    };

    let display_text = if snap.input_buffer.is_empty() {
        placeholder
    } else {
        format!("{}▏", snap.input_buffer)
    };

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme.elevated)
            .border_b_1()
            .border_color(theme.accent)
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
                    .border_1()
                    .border_color(theme.focus_ring)
                    .text_size(px(11.5))
                    .text_color(if snap.input_buffer.is_empty() {
                        theme.text_muted
                    } else {
                        theme.text
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(display_text)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(quiet_chip(
                        format!("sftp-{slug}-input-apply"),
                        view.t("sftp.action.apply").into_owned(),
                        true,
                        false,
                        theme,
                        dispatch(sink, SftpUiMsg::SubmitInput(key)),
                    ))
                    .child(quiet_chip(
                        format!("sftp-{slug}-input-cancel"),
                        view.t("sftp.action.cancel").into_owned(),
                        false,
                        false,
                        theme,
                        dispatch(sink, SftpUiMsg::CancelInput(key)),
                    )),
            )
            .into_any_element(),
    )
}

fn render_delete_confirm_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let entry = snap.pending_delete.as_ref()?;
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(6.0))
            .bg(rgb_to_hsla(theme.palette.colors.danger, 0.14))
            .border_b_1()
            .border_color(theme.danger)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.danger)
                    .overflow_hidden()
                    .child(SharedString::from(
                        view.t_args("sftp.delete_prompt", &[("name", &entry.name)]),
                    )),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(quiet_chip(
                        format!("sftp-{slug}-del-confirm"),
                        view.t("sftp.action.confirm_delete").into_owned(),
                        true,
                        false,
                        theme,
                        dispatch(sink, SftpUiMsg::ConfirmDelete(key)),
                    ))
                    .child(quiet_chip(
                        format!("sftp-{slug}-del-cancel"),
                        view.t("sftp.action.cancel").into_owned(),
                        false,
                        false,
                        theme,
                        dispatch(sink, SftpUiMsg::CancelDelete(key)),
                    )),
            )
            .into_any_element(),
    )
}

fn render_dual_pane_toolbar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let connected = snap.connection.is_connected();
    let has_local_sel = snap.selected_local.is_some();
    let selected_remote = snap.selected_remote_entry().cloned();

    let mut left = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));

    left = left
        .child(quiet_chip(
            format!("sftp-{slug}-act-upload"),
            view.t("sftp.action.upload").into_owned(),
            connected && has_local_sel,
            !(connected && has_local_sel),
            theme,
            dispatch(sink, SftpUiMsg::UploadSelected(key)),
        ))
        .child(quiet_chip(
            format!("sftp-{slug}-act-download"),
            view.t("sftp.action.download").into_owned(),
            connected && selected_remote.is_some(),
            !(connected && selected_remote.is_some()),
            theme,
            dispatch(sink, SftpUiMsg::DownloadSelected(key)),
        ))
        .child(quiet_chip(
            format!("sftp-{slug}-act-mkdir"),
            view.t("sftp.action.new_folder").into_owned(),
            false,
            !connected,
            theme,
            dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::NewFolder,
                    initial: String::new(),
                },
            ),
        ));

    if let Some(entry) = selected_remote {
        let entry_path = entry.path.clone();
        let entry_name = entry.name.clone();
        let mode_str = format_permissions_octal(entry.metadata.permissions);
        left = left
            .child(quiet_chip(
                format!("sftp-{slug}-act-rename"),
                view.t("sftp.action.rename").into_owned(),
                false,
                !connected,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Rename {
                            original_path: entry_path.clone(),
                            original_name: entry_name.clone(),
                        },
                        initial: entry_name.clone(),
                    },
                ),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-act-chmod"),
                view.t("sftp.action.chmod").into_owned(),
                false,
                !connected,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Chmod {
                            target_path: entry_path,
                            target_name: entry_name,
                        },
                        initial: mode_str,
                    },
                ),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-act-delete"),
                view.t("sftp.action.delete").into_owned(),
                false,
                !connected,
                theme,
                dispatch(sink, SftpUiMsg::RequestDelete { key, entry }),
            ));
    }

    let search_label = if snap.search_query.is_empty() {
        view.t("sftp.placeholder.search").into_owned()
    } else {
        snap.search_query.clone()
    };
    let current_search = snap.search_query.clone();

    let search_hover = theme.control_hover_bg;
    let search_active = !current_search.is_empty();
    let search_bg = if search_active {
        theme.accent_subtle_bg
    } else {
        theme.control_bg
    };
    let search_fg = if search_active {
        theme.accent
    } else {
        theme.text_muted
    };
    let on_search_click = dispatch(
        sink,
        SftpUiMsg::FocusInput {
            key,
            input: SftpActiveInput::SearchFilter,
            initial: current_search,
        },
    );

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(6.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(left)
        .child(
            div()
                .id(SharedString::from(format!("sftp-{slug}-search")))
                .flex_shrink_0()
                .max_w(px(180.0))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(search_bg)
                .cursor_pointer()
                .hover(move |s| s.bg(search_hover))
                .on_click(move |_, window, cx| on_search_click(window, cx))
                .flex()
                .items_center()
                .gap(px(5.0))
                .overflow_hidden()
                .child(render_icon(IconName::Search, ICON_SM, search_fg).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(search_fg)
                        .truncate()
                        .child(SharedString::from(search_label)),
                ),
        )
        .into_any_element()
}

fn render_drawer_actions_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let selected = snap.selected_remote_entry().cloned();

    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(4.0))
        .child(quiet_chip(
            format!("sftp-{slug}-drw-upload"),
            view.t("sftp.action.upload_path").into_owned(),
            true,
            false,
            theme,
            dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::UploadLocalPath,
                    initial: snap.local_dir.display().to_string(),
                },
            ),
        ))
        .child(quiet_chip(
            format!("sftp-{slug}-drw-mkdir"),
            view.t("sftp.action.new_folder").into_owned(),
            false,
            false,
            theme,
            dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::NewFolder,
                    initial: String::new(),
                },
            ),
        ));

    if let Some(entry) = selected {
        let entry_path = entry.path.clone();
        let entry_name = entry.name.clone();
        let mode_str = format_permissions_octal(entry.metadata.permissions);
        row = row
            .child(quiet_chip(
                format!("sftp-{slug}-drw-dl"),
                view.t("sftp.action.download").into_owned(),
                false,
                false,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::DownloadEntry {
                        key,
                        entry: entry.clone(),
                    },
                ),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-drw-ren"),
                view.t("sftp.action.rename").into_owned(),
                false,
                false,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Rename {
                            original_path: entry_path.clone(),
                            original_name: entry_name.clone(),
                        },
                        initial: entry_name.clone(),
                    },
                ),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-drw-chmod"),
                view.t("sftp.action.chmod").into_owned(),
                false,
                false,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::Chmod {
                            target_path: entry_path,
                            target_name: entry_name,
                        },
                        initial: mode_str,
                    },
                ),
            ))
            .child(quiet_chip(
                format!("sftp-{slug}-drw-del"),
                view.t("sftp.action.delete").into_owned(),
                false,
                false,
                theme,
                dispatch(sink, SftpUiMsg::RequestDelete { key, entry }),
            ));
    }

    row.into_any_element()
}

fn render_local_nav_bar(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let dir_str = snap.local_dir.display().to_string();
    let hover_bg = theme.control_hover_bg;
    let on_path_click = dispatch(
        sink,
        SftpUiMsg::FocusInput {
            key,
            input: SftpActiveInput::LocalPath,
            initial: dir_str.clone(),
        },
    );

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(6.0))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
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
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(view.t("sftp.pane.local").into_owned()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("sftp-{slug}-local-path")))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(theme.control_bg)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .truncate()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(theme.text))
                        .on_click(move |_, window, cx| on_path_click(window, cx))
                        .child(SharedString::from(dir_str)),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-local-up"),
                    IconName::ArrowUp,
                    ICON_SM,
                    22.0,
                    snap.local_dir.parent().is_none(),
                    theme,
                    dispatch(sink, SftpUiMsg::LocalUp(key)),
                ))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-local-home"),
                    IconName::Folder,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::LocalHome(key)),
                ))
                .child(quiet_icon_button(
                    format!("sftp-{slug}-local-refresh"),
                    IconName::RefreshCw,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    dispatch(sink, SftpUiMsg::RefreshLocal(key)),
                )),
        )
        .into_any_element()
}

fn render_remote_nav_bar(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();
    let crumbs = remote_breadcrumbs(&snap.remote_dir);
    let max_visible_crumbs = if compact { 3 } else { 5 };
    let collapsed_middle = crumbs.len() > max_visible_crumbs;
    let display_crumbs: Vec<(usize, String, String)> = if collapsed_middle {
        let tail_start = crumbs.len() - (max_visible_crumbs - 1);
        let mut out = Vec::with_capacity(max_visible_crumbs);
        out.push((0, crumbs[0].0.clone(), crumbs[0].1.clone()));
        for (i, (lbl, path)) in crumbs.iter().enumerate().skip(tail_start) {
            out.push((i, lbl.clone(), path.clone()));
        }
        out
    } else {
        crumbs
            .into_iter()
            .enumerate()
            .map(|(i, (lbl, path))| (i, lbl, path))
            .collect()
    };

    let mut crumb_row = div()
        .id(SharedString::from(format!("sftp-{slug}-crumbs")))
        .flex()
        .items_center()
        .gap(px(2.0))
        .min_w_0()
        .flex_1()
        .overflow_x_scroll();

    if !compact {
        crumb_row = crumb_row.child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .mr(px(4.0))
                .whitespace_nowrap()
                .flex_shrink_0()
                .child(view.t("sftp.pane.remote").into_owned()),
        );
    }

    for (pos, (orig_idx, label, full_path)) in display_crumbs.into_iter().enumerate() {
        if pos > 0 {
            crumb_row = crumb_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .child("/"),
            );
        }
        if collapsed_middle && pos == 1 {
            crumb_row = crumb_row
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(4.0))
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child("…"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child("/"),
                );
        }
        crumb_row = crumb_row.child(div().flex_shrink_0().child(quiet_chip(
            format!("sftp-{slug}-crumb-{orig_idx}"),
            label,
            false,
            false,
            theme,
            dispatch(
                sink,
                SftpUiMsg::NavigateRemote {
                    key,
                    path: full_path,
                },
            ),
        )));
    }

    let current_remote = snap.remote_dir.clone();
    let mut nav_btns = div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .child(quiet_icon_button(
            format!("sftp-{slug}-remote-up"),
            IconName::ArrowUp,
            ICON_SM,
            22.0,
            snap.remote_dir == "/",
            theme,
            dispatch(sink, SftpUiMsg::RemoteUp(key)),
        ))
        .child(quiet_icon_button(
            format!("sftp-{slug}-remote-home"),
            IconName::Folder,
            ICON_SM,
            22.0,
            false,
            theme,
            dispatch(sink, SftpUiMsg::RemoteHome(key)),
        ))
        .child(quiet_icon_button(
            format!("sftp-{slug}-remote-editpath"),
            IconName::Edit,
            ICON_SM,
            22.0,
            false,
            theme,
            dispatch(
                sink,
                SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::RemotePath,
                    initial: current_remote,
                },
            ),
        ))
        .child(quiet_icon_button(
            format!("sftp-{slug}-remote-refresh"),
            IconName::RefreshCw,
            ICON_SM,
            22.0,
            false,
            theme,
            dispatch(sink, SftpUiMsg::RefreshRemote(key)),
        ));

    if compact {
        let cur_search = snap.search_query.clone();
        nav_btns = nav_btns
            .child(quiet_icon_button(
                format!("sftp-{slug}-drw-search"),
                IconName::Search,
                ICON_SM,
                22.0,
                false,
                theme,
                dispatch(
                    sink,
                    SftpUiMsg::FocusInput {
                        key,
                        input: SftpActiveInput::SearchFilter,
                        initial: cur_search,
                    },
                ),
            ))
            .child(quiet_icon_button(
                format!("sftp-{slug}-drw-hidden"),
                if snap.show_hidden {
                    IconName::Eye
                } else {
                    IconName::EyeOff
                },
                ICON_SM,
                22.0,
                false,
                theme,
                dispatch(sink, SftpUiMsg::ToggleShowHidden(key)),
            ));
    }

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { 8.0 } else { 10.0 }))
        .py(px(6.0))
        .bg(theme.pane_header_bg)
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(crumb_row)
        .child(nav_btns)
        .into_any_element()
}

fn render_local_file_list(
    snap: &SftpInstanceSnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sort_header_cell(
            format!("sftp-{slug}-lsort-name"),
            view.t("sftp.col.name").into_owned(),
            SortColumn::Name,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Name)),
            true,
        ))
        .child(sort_header_cell(
            format!("sftp-{slug}-lsort-size"),
            view.t("sftp.col.size").into_owned(),
            SortColumn::Size,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Size)),
            false,
        ))
        .child(sort_header_cell(
            format!("sftp-{slug}-lsort-mod"),
            view.t("sftp.col.modified").into_owned(),
            SortColumn::Modified,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Modified)),
            false,
        ))
        .child(div().w(px(COL_ACTION_WIDTH)).flex_shrink_0());

    let mut list = div()
        .id(SharedString::from(format!("sftp-{slug}-local-scroll")))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    if snap.local_loading && snap.local_entries.is_empty() {
        list = list.child(empty_notice(view.t("sftp.loading").into_owned(), theme));
    } else if let Some(ref err) = snap.local_error {
        list = list.child(empty_notice(err.clone(), theme));
    } else {
        let visible = snap.visible_local_entries();
        if visible.is_empty() {
            let msg = if snap.local_entries.is_empty() {
                view.t("sftp.empty.dir").into_owned()
            } else {
                view.t("sftp.empty.no_matches").into_owned()
            };
            list = list.child(empty_notice(msg, theme));
        } else {
            for (idx, entry) in visible.into_iter().enumerate() {
                list = list.child(render_local_row(snap, entry, idx, theme, sink));
            }
        }
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .child(list)
        .into_any_element()
}

fn render_local_row(
    snap: &SftpInstanceSnapshot,
    entry: &LocalEntry,
    idx: usize,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let key = snap.key;
    let selected = snap.selected_local.as_ref() == Some(&entry.path);
    let bg = if selected {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let path_for_click = entry.path.clone();
    let is_dir = entry.is_dir;
    let on_click = dispatch(
        sink,
        if is_dir && selected {
            SftpUiMsg::NavigateLocal {
                key,
                path: path_for_click,
            }
        } else {
            SftpUiMsg::SelectLocal {
                key,
                path: path_for_click,
            }
        },
    );

    let size_text = if entry.is_dir {
        "—".to_string()
    } else {
        format_bytes(entry.size)
    };

    let mut row = div()
        .id(ElementId::NamedInteger(
            SharedString::from(format!("sftp-{}-lrow", key.id_slug())),
            idx as u64,
        ))
        .w_full()
        .px(px(10.0))
        .py(px(4.5))
        .bg(bg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| on_click(window, cx))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    render_icon(
                        if entry.is_dir {
                            IconName::Folder
                        } else {
                            IconName::Type
                        },
                        13.0,
                        if entry.is_dir {
                            theme.accent
                        } else {
                            theme.text_muted
                        },
                    )
                    .flex_shrink_0(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .truncate()
                        .child(SharedString::from(entry.name.clone())),
                ),
        )
        .child(
            div()
                .w(px(COL_SIZE_WIDTH))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(size_text)),
        )
        .child(
            div()
                .w(px(COL_MODIFIED_WIDTH))
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(format_mtime(entry.modified_secs))),
        );

    if entry.is_dir {
        row = row.child(row_action_button(
            format!("sftp-{}-lopen-{idx}", key.id_slug()),
            IconName::ChevronRight,
            theme,
            dispatch(
                sink,
                SftpUiMsg::NavigateLocal {
                    key,
                    path: entry.path.clone(),
                },
            ),
        ));
    } else if snap.connection.is_connected() {
        row = row.child(row_action_button(
            format!("sftp-{}-lup-{idx}", key.id_slug()),
            IconName::ArrowUp,
            theme,
            dispatch(
                sink,
                SftpUiMsg::UploadPath {
                    key,
                    local_path: entry.path.clone(),
                },
            ),
        ));
    } else {
        row = row.child(div().w(px(COL_ACTION_WIDTH)).flex_shrink_0());
    }

    row.into_any_element()
}

fn render_remote_file_list(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let mut header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(if compact { 8.0 } else { 10.0 }))
        .py(px(4.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(sort_header_cell(
            format!("sftp-{slug}-rsort-name"),
            view.t("sftp.col.name").into_owned(),
            SortColumn::Name,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Name)),
            true,
        ))
        .child(sort_header_cell(
            format!("sftp-{slug}-rsort-size"),
            view.t("sftp.col.size").into_owned(),
            SortColumn::Size,
            snap.sort_column,
            snap.sort_ascending,
            theme,
            dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Size)),
            false,
        ));

    if !compact {
        header = header
            .child(sort_header_cell(
                format!("sftp-{slug}-rsort-perms"),
                view.t("sftp.col.perms").into_owned(),
                SortColumn::Permissions,
                snap.sort_column,
                snap.sort_ascending,
                theme,
                dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Permissions)),
                false,
            ))
            .child(sort_header_cell(
                format!("sftp-{slug}-rsort-mod"),
                view.t("sftp.col.modified").into_owned(),
                SortColumn::Modified,
                snap.sort_column,
                snap.sort_ascending,
                theme,
                dispatch(sink, SftpUiMsg::SetSort(key, SortColumn::Modified)),
                false,
            ));
    }
    header = header.child(div().w(px(COL_ACTION_WIDTH)).flex_shrink_0());

    let mut list = div()
        .id(SharedString::from(format!("sftp-{slug}-remote-scroll")))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    if snap.remote_loading && snap.remote_entries.is_empty() {
        list = list.child(empty_notice(view.t("sftp.loading").into_owned(), theme));
    } else if let Some(ref err) = snap.remote_error {
        list = list.child(empty_notice(err.clone(), theme));
    } else {
        let visible = snap.visible_remote_entries();
        if visible.is_empty() {
            let msg = if snap.remote_entries.is_empty() {
                view.t("sftp.empty.dir").into_owned()
            } else {
                view.t("sftp.empty.no_matches").into_owned()
            };
            list = list.child(empty_notice(msg, theme));
        } else {
            for (idx, entry) in visible.into_iter().enumerate() {
                list = list.child(render_remote_row(snap, entry, idx, compact, theme, sink));
            }
        }
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .child(list)
        .into_any_element()
}

fn render_remote_row(
    snap: &SftpInstanceSnapshot,
    entry: &SftpDirEntry,
    idx: usize,
    compact: bool,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let key = snap.key;
    let selected = snap.selected_remote.as_deref() == Some(entry.path.as_str());
    let bg = if selected {
        theme.accent_subtle_bg
    } else {
        gpui::transparent_black()
    };
    let hover_bg = theme.control_hover_bg;
    let is_dir = entry.metadata.kind == SftpFileKind::Directory;
    let on_click = dispatch(
        sink,
        if is_dir && selected {
            SftpUiMsg::NavigateRemote {
                key,
                path: entry.path.clone(),
            }
        } else {
            SftpUiMsg::SelectRemote {
                key,
                path: entry.path.clone(),
            }
        },
    );

    let icon = match entry.metadata.kind {
        SftpFileKind::Directory => IconName::Folder,
        SftpFileKind::Symlink => IconName::ChevronRight,
        SftpFileKind::File | SftpFileKind::Other => IconName::Type,
    };
    let icon_color = if is_dir {
        theme.accent
    } else {
        theme.text_muted
    };
    let size_text = if is_dir {
        "—".to_string()
    } else {
        format_bytes(entry.metadata.size)
    };
    let perms_text = format_permissions_rwx(entry.metadata.permissions);

    let mut row = div()
        .id(ElementId::NamedInteger(
            SharedString::from(format!("sftp-{}-rrow", key.id_slug())),
            idx as u64,
        ))
        .w_full()
        .px(px(if compact { 8.0 } else { 10.0 }))
        .py(px(4.5))
        .bg(bg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| on_click(window, cx))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(icon, 13.0, icon_color).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(theme.text)
                        .truncate()
                        .child(SharedString::from(entry.name.clone())),
                ),
        )
        .child(
            div()
                .w(px(COL_SIZE_WIDTH))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .flex_shrink_0()
                .child(SharedString::from(size_text)),
        );

    if !compact {
        row = row
            .child(
                div()
                    .w(px(COL_PERMS_WIDTH))
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .flex_shrink_0()
                    .child(SharedString::from(perms_text)),
            )
            .child(
                div()
                    .w(px(COL_MODIFIED_WIDTH))
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .flex_shrink_0()
                    .child(SharedString::from(format_mtime(entry.metadata.mtime))),
            );
    }

    if is_dir {
        row = row.child(row_action_button(
            format!("sftp-{}-ropen-{idx}", key.id_slug()),
            IconName::ChevronRight,
            theme,
            dispatch(
                sink,
                SftpUiMsg::NavigateRemote {
                    key,
                    path: entry.path.clone(),
                },
            ),
        ));
    } else {
        row = row.child(row_action_button(
            format!("sftp-{}-rdl-{idx}", key.id_slug()),
            IconName::Download,
            theme,
            dispatch(
                sink,
                SftpUiMsg::DownloadEntry {
                    key,
                    entry: entry.clone(),
                },
            ),
        ));
    }

    row.into_any_element()
}

fn render_disconnected_panel(
    snap: &SftpInstanceSnapshot,
    compact: bool,
    live_sessions: &[(SessionId, String)],
    saved_profiles: &[SshProfile],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let key = snap.key;
    let slug = key.id_slug();

    let empty_hint = if compact {
        view.t("sftp.empty.no_ssh").into_owned()
    } else {
        view.t("sftp.empty.standalone").into_owned()
    };

    let mut panel = div()
        .id(SharedString::from(format!("sftp-{slug}-disc-scroll")))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text_muted)
                .child(empty_hint),
        );

    if !live_sessions.is_empty() {
        let mut chips = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, (sid, addr)) in live_sessions.iter().enumerate() {
            chips = chips.child(
                div()
                    .max_w_full()
                    .overflow_hidden()
                    .child(icon_action_button(
                        format!("sftp-{slug}-live-{idx}"),
                        IconName::Server,
                        addr.clone(),
                        true,
                        theme,
                        dispatch(
                            sink,
                            SftpUiMsg::AttachBoundSession {
                                key,
                                session_id: *sid,
                            },
                        ),
                    )),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(view.t("sftp.live_sessions").into_owned()),
                )
                .child(chips),
        );
    }

    if !saved_profiles.is_empty() {
        let mut hosts = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (idx, profile) in saved_profiles.iter().take(16).enumerate() {
            hosts = hosts.child(
                div()
                    .max_w_full()
                    .overflow_hidden()
                    .child(icon_action_button(
                        format!("sftp-{slug}-saved-{idx}"),
                        IconName::Server,
                        profile.display_name(),
                        false,
                        theme,
                        dispatch(
                            sink,
                            SftpUiMsg::ConnectStandaloneProfile {
                                key,
                                profile: Box::new(profile.clone()),
                            },
                        ),
                    )),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(view.t("sftp.saved_hosts").into_owned()),
                )
                .child(hosts),
        );
    }

    panel.into_any_element()
}

fn render_transfer_queue(
    transfers: &[TransferItem],
    expanded: bool,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let active = transfers.iter().filter(|t| t.status.is_active()).count();
    let has_finished = transfers.iter().any(|t| t.status.is_finished());
    let prefix = if compact { "drw" } else { "full" };

    let active_badge = if active > 0 {
        Some(view.t_args("sftp.queue.active", &[("count", &active.to_string())]))
    } else {
        None
    };

    let mut bar = div()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .bg(theme.pane_header_bg)
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .id(SharedString::from(format!("sftp-{prefix}-queue-toggle")))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .on_click({
                    let f = dispatch(sink, SftpUiMsg::ToggleQueueExpanded);
                    move |_, window, cx| f(window, cx)
                })
                .child(
                    render_icon(
                        if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronUp
                        },
                        13.0,
                        theme.text_muted,
                    )
                    .flex_shrink_0(),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .truncate()
                        .child(view.t("sftp.queue.title").into_owned()),
                )
                .children(active_badge.map(|label| {
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .bg(theme.accent_subtle_bg)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.accent)
                        .whitespace_nowrap()
                        .child(SharedString::from(label))
                })),
        );

    if has_finished {
        bar = bar.child(div().flex_shrink_0().child(quiet_chip(
            format!("sftp-{prefix}-queue-clear"),
            view.t("sftp.action.clear_finished").into_owned(),
            false,
            false,
            theme,
            dispatch(sink, SftpUiMsg::ClearFinishedTransfers),
        )));
    }

    let mut container = div().w_full().flex_shrink_0().flex().flex_col().child(bar);

    if expanded {
        let mut list = div()
            .id(SharedString::from(format!("sftp-{prefix}-queue-scroll")))
            .w_full()
            .max_h(px(160.0))
            .overflow_y_scroll()
            .bg(theme.control_bg)
            .flex()
            .flex_col();

        if transfers.is_empty() {
            list = list.child(empty_notice(view.t("sftp.queue.empty").into_owned(), theme));
        } else {
            for item in transfers.iter().take(24) {
                let frac = item.fraction();
                let dir_icon = match item.direction {
                    TransferDirection::Upload => IconName::ArrowUp,
                    TransferDirection::Download => IconName::ArrowDown,
                };
                let (status_color, detail) = match &item.status {
                    TransferStatus::Queued => {
                        (theme.text_muted, view.t("sftp.queue.queued").into_owned())
                    }
                    TransferStatus::Running => (
                        theme.accent,
                        format!(
                            "{} / {} · {}",
                            format_bytes(item.bytes_transferred),
                            format_bytes(item.total_bytes),
                            format_rate(item.speed_bytes_per_sec)
                        ),
                    ),
                    TransferStatus::Completed => (
                        theme.success,
                        format!(
                            "{} · {}",
                            view.t("sftp.queue.completed"),
                            format_bytes(item.bytes_transferred)
                        ),
                    ),
                    TransferStatus::Cancelled => {
                        (theme.warning, view.t("sftp.queue.cancelled").into_owned())
                    }
                    TransferStatus::Failed(err) => (
                        theme.danger,
                        format!("{}: {err}", view.t("sftp.queue.failed")),
                    ),
                };

                let mut row = div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(5.0))
                    .border_t_1()
                    .border_color(theme.divider_hairline)
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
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
                                    .gap(px(5.0))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        render_icon(dir_icon, 12.0, status_color).flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(11.0))
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(SharedString::from(item.label.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .max_w(px(if compact { 130.0 } else { 220.0 }))
                                            .text_size(px(10.5))
                                            .text_color(status_color)
                                            .truncate()
                                            .child(SharedString::from(detail)),
                                    )
                                    .children(item.status.is_active().then(|| {
                                        quiet_icon_button(
                                            format!("sftp-{prefix}-cancel-{}", item.id.0),
                                            IconName::Close,
                                            11.0,
                                            18.0,
                                            false,
                                            theme,
                                            dispatch(sink, SftpUiMsg::CancelTransfer(item.id)),
                                        )
                                    })),
                            ),
                    );

                if item.status.is_active() {
                    row = row.child(
                        div()
                            .w_full()
                            .h(px(3.0))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme.control_active_bg)
                            .child(div().h_full().w(relative(frac)).bg(theme.accent)),
                    );
                }

                list = list.child(row);
            }
        }
        container = container.child(list);
    }

    container.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn sort_header_cell(
    id: String,
    label: String,
    col: SortColumn,
    active_col: SortColumn,
    ascending: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
    flex_grow: bool,
) -> AnyElement {
    let active = col == active_col;
    let text = if active {
        format!("{label} {}", if ascending { "▲" } else { "▼" })
    } else {
        label
    };
    let mut el = div()
        .id(SharedString::from(id))
        .cursor_pointer()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if active {
            theme.accent
        } else {
            theme.text_muted
        })
        .whitespace_nowrap()
        .overflow_hidden()
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(SharedString::from(text));

    if flex_grow {
        el = el.flex_1().min_w_0().truncate();
    } else {
        let w = match col {
            SortColumn::Size => COL_SIZE_WIDTH,
            SortColumn::Permissions => COL_PERMS_WIDTH,
            SortColumn::Modified => COL_MODIFIED_WIDTH,
            SortColumn::Name => 120.0,
        };
        el = el.w(px(w)).flex_shrink_0();
    }
    el.into_any_element()
}

fn empty_notice(text: String, theme: &ResolvedTheme) -> AnyElement {
    div()
        .w_full()
        .p(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .text_color(theme.text_muted)
        .child(SharedString::from(text))
        .into_any_element()
}
