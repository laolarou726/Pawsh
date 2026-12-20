//! Performance-optimized translucent SSH & Sessions sidebar (`264px` default).
//!
//! Performance invariants:
//! - Profiles are stored as `Arc<SshProfile>` (zero `SshProfile` clones per row).
//! - Filtered & sorted indices + row hover group names are cached in [`SidebarFilterCache`]
//!   and recomputed ONLY when filter text or profile list version changes (never per frame).
//! - Interactive controls use zero-allocation tuple `ElementId`s (`(&'static str, usize)`).

use crate::PLUGIN_ID;
use crate::quick_connect::parse_quick_connect_target;
use crate::state::{SidebarFilterCache, SshInputFocus, SshUiMessage, SshUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{EnvironmentPreset, SSH_TRANSPORT_ID, SshEnvironmentTag, SshProfile};
use pawsh_ui::{
    ActiveSessionSummary, GlassTokens, HostActionSink, ICON_EMPTY, ICON_INLINE, ICON_SM,
    ICON_TOOLBAR, IconName, ResolvedTheme, WorkspaceRenderView, render_icon, resolve_color_tag,
    rgb_to_hsla, status_dot_color,
};
use std::rc::Rc;
use std::sync::Arc;

/// Renders the collapsible translucent SSH & Sessions sidebar using pre-computed
/// [`SidebarFilterCache`] indices and `Arc<SshProfile>` handles.
#[allow(clippy::too_many_arguments)]
pub fn render_ssh_sidebar(
    width: f32,
    saved_profiles: &[Arc<SshProfile>],
    imported_profiles: &[Arc<SshProfile>],
    cache: &SidebarFilterCache,
    ui_state: &SshUiState,
    sync_enabled: bool,
    sync_error: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui::Stateful<gpui::Div> {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let vw = f32::from(view.viewport_size.width);
    let max_sidebar_w = if vw.is_finite() && vw > 420.0 {
        (vw * 0.42).clamp(210.0, 380.0)
    } else {
        380.0
    };
    let width = width.clamp(210.0, max_sidebar_w);
    let query = ui_state.sidebar_filter.trim();
    let query_lower = if query.is_empty() {
        String::new()
    } else {
        query.to_ascii_lowercase()
    };
    let search_focused = ui_state.focused_input == Some(SshInputFocus::SidebarFilter);

    // Filter active sessions (lightweight slice of open panes, typically 1-16 items)
    let filtered_sessions: Vec<&ActiveSessionSummary> = view
        .all_sessions
        .iter()
        .filter(|s| {
            query_lower.is_empty()
                || s.title.to_ascii_lowercase().contains(&query_lower)
                || s.subtitle.to_ascii_lowercase().contains(&query_lower)
        })
        .collect();

    let saved_indices = cache.saved_indices();
    let imported_indices = cache.imported_indices();

    // Top bar: quiet recessed filter input + `+` add-host icon button
    let focus_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let add_sink = Rc::clone(sink);

    let mut search_box = div()
        .id("ssh-sidebar-search-input")
        .flex_1()
        .min_w(px(0.0))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(7.0))
        .bg(glass.control_bg)
        .border_1()
        .border_color(if search_focused {
            theme.accent
        } else {
            glass.subtle_border
        })
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .cursor_text()
        .on_click(move |_ev, window, cx| {
            focus_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::FocusInput(Some(SshInputFocus::SidebarFilter)),
                ),
                window,
                cx,
            );
        })
        .child(
            render_icon(
                IconName::Search,
                ICON_INLINE,
                if search_focused {
                    theme.accent
                } else {
                    theme.text_muted
                },
            )
            .flex_shrink_0(),
        );

    let search_content = if ui_state.sidebar_filter.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .child(if search_focused {
                div()
                    .w(px(1.5))
                    .h(px(13.0))
                    .mr(px(2.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(view.t("ssh.sidebar.filter_placeholder").into_owned()),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .text_color(theme.text)
                    .truncate()
                    .child(ui_state.sidebar_filter.clone()),
            )
            .child(if search_focused {
                div()
                    .w(px(1.5))
                    .h(px(13.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    };

    search_box = search_box.child(search_content);

    if !ui_state.sidebar_filter.is_empty() {
        let clear_hover_bg = glass.control_hover_bg;
        search_box = search_box.child(
            div()
                .id("ssh-sidebar-search-clear")
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(clear_hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    clear_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::UpdateSidebarFilter(String::new()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
        );
    }

    let add_hover_bg = glass.control_hover_bg;
    let top_bar = div()
        .h(px(42.0))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .border_b_1()
        .border_color(glass.divider)
        .child(search_box)
        .child(
            div()
                .id("ssh-sidebar-add-host")
                .w(px(28.0))
                .h(px(28.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .cursor_pointer()
                .bg(glass.control_bg)
                .border_1()
                .border_color(glass.subtle_border)
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(add_hover_bg))
                .on_click(move |_ev, window, cx| {
                    add_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenNewHostModal),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Plus, ICON_TOOLBAR, theme.text)),
        );

    // Scrollable body
    let mut scroll = div()
        .id("ssh-sidebar-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(12.0));

    // Optional dismissible SSH config sync error banner
    if let Some(err) = sync_error {
        let dismiss_sink = Rc::clone(sink);
        let dismiss_hover = glass.control_hover_bg;
        let msg = view.t_args("ssh.sidebar.sync_error_prefix", &[("error", err)]);
        scroll = scroll.child(
            div()
                .mx(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(glass.danger_tint)
                .border_1()
                .border_color(glass.danger_border)
                .flex()
                .flex_row()
                .items_start()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(10.5))
                        .text_color(theme.danger)
                        .child(msg),
                )
                .child(
                    div()
                        .id("ssh-sidebar-sync-error-dismiss")
                        .w(px(16.0))
                        .h(px(16.0))
                        .flex_shrink_0()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |s| s.bg(dismiss_hover))
                        .on_click(move |_ev, window, cx| {
                            dismiss_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::DismissSshSyncError,
                                ),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(IconName::Close, ICON_SM, theme.danger)),
                ),
        );
    }

    // 1. Active Sessions section
    if !filtered_sessions.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                &view.t("ssh.sidebar.active_sessions"),
                filtered_sessions.len(),
                theme,
            ));
        for session in &filtered_sessions {
            sec = sec.child(render_active_session_row(session, theme, &glass, sink));
        }
        scroll = scroll.child(sec);
    }

    // 2. Saved Hosts section (O(1) cached indices + Arc<SshProfile>, zero SshProfile clones!)
    if !saved_indices.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                &view.t("ssh.sidebar.saved_hosts"),
                saved_indices.len(),
                theme,
            ));
        for (pos, &idx) in saved_indices.iter().enumerate() {
            if let Some(profile) = saved_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    false,
                    sync_enabled,
                    cache.saved_group(pos),
                    theme,
                    &glass,
                    sink,
                ));
            }
        }
        scroll = scroll.child(sec);
    }

    // 3. Imported (`~/.ssh/config`) section
    if !imported_indices.is_empty() || (query.is_empty() && !imported_profiles.is_empty()) {
        let reload_sink = Rc::clone(sink);
        let hover_bg = glass.control_hover_bg;
        let reload_btn = div()
            .id("ssh-sidebar-reload-config")
            .w(px(22.0))
            .h(px(20.0))
            .flex_shrink_0()
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                let msg = if sync_enabled {
                    SshUiMessage::SyncSshConfigNow
                } else {
                    SshUiMessage::ReloadSshConfig
                };
                reload_sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
            })
            .child(render_icon(IconName::RefreshCw, ICON_SM, theme.text_muted));

        let mut ssh_header_left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .truncate()
                    .child("~/.ssh/config"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.65))
                    .child(format!("{}", imported_indices.len())),
            );
        if sync_enabled {
            ssh_header_left = ssh_header_left.child(
                div()
                    .flex_shrink_0()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .whitespace_nowrap()
                    .bg(glass.control_active_bg)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent)
                    .child(view.t("ssh.sidebar.sync_badge").into_owned()),
            );
        }

        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .px(px(12.0))
                .py(px(3.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(ssh_header_left)
                .child(reload_btn),
        );

        for (pos, &idx) in imported_indices.iter().enumerate() {
            if let Some(profile) = imported_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    true,
                    sync_enabled,
                    cache.imported_group(pos),
                    theme,
                    &glass,
                    sink,
                ));
            }
        }
        scroll = scroll.child(sec);
    }

    // 4. Empty or Zero-Match State
    let no_profiles_at_all = saved_profiles.is_empty() && imported_profiles.is_empty();
    let no_matches = !query.is_empty()
        && filtered_sessions.is_empty()
        && saved_indices.is_empty()
        && imported_indices.is_empty();

    if no_matches {
        scroll = scroll.child(view.motion.wrap_fade_in(
            "ssh-sidebar-zero-match",
            view.motion.fast_duration,
            view.reduce_motion,
            render_zero_match_state(query, view, &glass, sink),
        ));
    } else if no_profiles_at_all && query.is_empty() {
        scroll = scroll.child(view.motion.wrap_fade_in(
            "ssh-sidebar-empty-hosts",
            view.motion.fast_duration,
            view.reduce_motion,
            render_empty_hosts_state(view, &glass, sink),
        ));
    }

    // Compact footer toolbar providing 1-click access to SFTP & SSH Tunnels
    let sftp_footer_sink = Rc::clone(sink);
    let tunnels_footer_sink = Rc::clone(sink);
    let active_ssh_id = view
        .active_session
        .filter(|s| s.target.transport_id == SSH_TRANSPORT_ID)
        .map(|s| s.id);
    let active_ssh_label = view
        .active_session
        .filter(|s| s.target.transport_id == SSH_TRANSPORT_ID).map_or_else(|| "SFTP".to_string(), |s| s.target.display_label());
    let foot_hover = glass.control_hover_bg;

    let footer_bar = div()
        .h(px(34.0))
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .border_t_1()
        .border_color(glass.divider)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id("ssh-sidebar-open-sftp")
                .flex_1()
                .min_w_0()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(glass.control_bg)
                .border_1()
                .border_color(glass.subtle_border)
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .hover(move |s| s.bg(foot_hover))
                .on_click(move |_ev, window, cx| {
                    sftp_footer_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::OpenSftpForSession {
                                session_id: active_ssh_id,
                                title: format!("SFTP · {active_ssh_label}"),
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Folder, ICON_SM, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(view.t("ssh.sidebar.quick_sftp").into_owned()),
                ),
        )
        .child(
            div()
                .id("ssh-sidebar-open-tunnels")
                .flex_1()
                .min_w_0()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(glass.control_bg)
                .border_1()
                .border_color(glass.subtle_border)
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .hover(move |s| s.bg(foot_hover))
                .on_click(move |_ev, window, cx| {
                    tunnels_footer_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::OpenTunnelsView {
                                session_id: active_ssh_id,
                            },
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Wifi, ICON_SM, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(view.t("ssh.sidebar.quick_tunnels").into_owned()),
                ),
        );

    div()
        .id("pawsh-ssh-sidebar")
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .bg(glass.sidebar_bg)
        .border_r_1()
        .border_color(glass.divider)
        .child(top_bar)
        .child(scroll)
        .child(footer_bar)
}

fn render_section_header(label: &str, count: usize, theme: &ResolvedTheme) -> AnyElement {
    div()
        .px(px(12.0))
        .py(px(3.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .min_w_0()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .truncate()
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.65))
                .child(format!("{count}")),
        )
        .into_any_element()
}

fn render_active_session_row(
    item: &ActiveSessionSummary,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let pane_key = item.pane_id.as_u64() as usize;
    let grp = SharedString::from(format!("ssh-sess-g-{pane_key:x}"));
    let is_ssh = item.transport_id == SSH_TRANSPORT_ID;

    let dot = status_dot_color(&item.connection_state, theme);
    let hover_bg = glass.control_hover_bg;
    let close_hover_bg = glass.control_active_bg;

    let tab_id = item.tab_id;
    let pane_id = item.pane_id;
    let session_id = item.session_id;
    let session_title = item.title.clone();
    let focus_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let sftp_sink = Rc::clone(sink);
    let tunnels_sink = Rc::clone(sink);

    let mut row_actions = div()
        .absolute()
        .right(px(6.0))
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(glass.subtle_border)
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .flex()
        .invisible()
        .group_hover(grp.clone(), Styled::visible);

    if is_ssh {
        row_actions = row_actions
            .child(
                div()
                    .id(("ssh-sess-sftp", pane_key))
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        sftp_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::OpenSftpForSession {
                                    session_id: Some(session_id),
                                    title: format!("SFTP · {session_title}"),
                                },
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(IconName::Folder, ICON_SM, theme.accent)),
            )
            .child(
                div()
                    .id(("ssh-sess-tunnels", pane_key))
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        tunnels_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::OpenTunnelsView {
                                    session_id: Some(session_id),
                                },
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(IconName::Wifi, ICON_SM, theme.accent)),
            );
    }

    row_actions = row_actions.child(
        div()
            .id(("ssh-sess-close", pane_key))
            .w(px(20.0))
            .h(px(20.0))
            .flex_shrink_0()
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(close_hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_ev, window, cx| {
                cx.stop_propagation();
                close_sink(HostAction::ClosePane(pane_id), window, cx);
            })
            .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
    );

    div()
        .id(("ssh-sess-row", pane_key))
        .group(grp)
        .relative()
        .overflow_hidden()
        .h(px(36.0))
        .mx(px(6.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .bg(if item.is_active {
            glass.control_active_bg
        } else {
            rgba(0x00000000).into()
        })
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_ev, window, cx| {
            focus_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
        })
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot),
        )
        .child(
            render_icon(
                if is_ssh {
                    IconName::Server
                } else {
                    IconName::Terminal
                },
                ICON_INLINE,
                if is_ssh {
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
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if item.is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(theme.text)
                        .truncate()
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(item.subtitle.clone()),
                ),
        )
        .child(row_actions)
        .into_any_element()
}

fn render_profile_row(
    profile: &Arc<SshProfile>,
    is_imported: bool,
    sync_enabled: bool,
    grp: SharedString,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let key = profile.id.as_u64() as usize;
    let row_ns = if is_imported {
        "ssh-imp-row"
    } else {
        "ssh-sav-row"
    };
    let split_ns = if is_imported {
        "ssh-imp-split"
    } else {
        "ssh-sav-split"
    };
    let edit_ns = if is_imported {
        "ssh-imp-edit"
    } else {
        "ssh-sav-edit"
    };

    let icon_color = resolve_color_tag(profile.color_tag.as_deref(), theme).unwrap_or(
        if is_imported {
            theme.text_muted
        } else {
            theme.accent
        },
    );

    let hover_bg = glass.control_hover_bg;
    let action_hover_bg = glass.control_active_bg;
    let danger_bg = glass.danger_tint;

    // Zero SshProfile clones — only cheap atomic Arc::clone handles!
    let p_click = Arc::clone(profile);
    let p_split = Arc::clone(profile);
    let p_edit = Arc::clone(profile);
    let p_del_id = profile.id.clone();
    let p_fav_id = profile.id.clone();

    let click_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);
    let edit_sink = Rc::clone(sink);
    let del_sink = Rc::clone(sink);
    let fav_sink = Rc::clone(sink);

    let display_name = profile.display_name();

    let mut line1 = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .min_w(px(0.0));

    line1 = line1.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .truncate()
            .child(display_name),
    );

    if !is_imported && profile.favorite {
        line1 = line1.child(
            div()
                .id(("ssh-sav-fav", key))
                .flex_shrink_0()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    fav_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleProfileFavorite(p_fav_id.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Star, ICON_SM, theme.warning)),
        );
    }

    if let Some(env) = profile.environment.as_ref().filter(|e| e.enabled) {
        let (env_fg, env_bg) = resolve_env_pill_colors(env, theme, glass);
        line1 = line1.child(
            div()
                .flex_shrink_0()
                .max_w(px(72.0))
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(env_bg)
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(env_fg)
                .whitespace_nowrap()
                .truncate()
                .child(env.effective_label().to_string()),
        );
    }

    if !is_imported && profile.sync_with_ssh_config && profile.ssh_config_alias.is_some() {
        line1 = line1.child(
            div()
                .flex_shrink_0()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .whitespace_nowrap()
                .bg(glass.pill_bg)
                .text_size(px(9.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(".ssh"),
        );
    }

    if let Some(group) = &profile.group
        && !group.trim().is_empty()
    {
        line1 = line1.child(
            div()
                .flex_shrink_0()
                .max_w(px(72.0))
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.pill_bg)
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(group.clone()),
        );
    }

    let mut actions = div()
        .absolute()
        .right(px(6.0))
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(glass.subtle_border)
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .flex()
        .invisible()
        .group_hover(grp.clone(), Styled::visible)
        .child(
            div()
                .id((split_ns, key))
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(action_hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    split_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ConnectProfileInSplit(Arc::clone(&p_split)),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(
                    IconName::SplitHorizontal,
                    ICON_SM,
                    theme.text_muted,
                )),
        )
        .child(
            div()
                .id((edit_ns, key))
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(action_hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    edit_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::OpenEditHostModal(Arc::clone(&p_edit)),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Edit, ICON_SM, theme.text_muted)),
        );

    if !is_imported || sync_enabled {
        let del_ns = if is_imported {
            "ssh-imp-del"
        } else {
            "ssh-sav-del"
        };
        actions = actions.child(
            div()
                .id((del_ns, key))
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(danger_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    del_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::DeleteProfile(p_del_id.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Trash, ICON_SM, theme.danger)),
        );
    }

    div()
        .id((row_ns, key))
        .group(grp)
        .relative()
        .overflow_hidden()
        .h(px(42.0))
        .mx(px(6.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .on_click(move |_ev, window, cx| {
            click_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::ConnectProfile(Arc::clone(&p_click)),
                ),
                window,
                cx,
            );
        })
        .child(render_icon(IconName::Server, ICON_INLINE, icon_color).flex_shrink_0())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(line1)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(profile.display_address()),
                ),
        )
        .child(actions)
        .into_any_element()
}

fn resolve_env_pill_colors(
    env: &SshEnvironmentTag,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
) -> (gpui::Hsla, gpui::Hsla) {
    if let Some(hex) = env.effective_top_bar_color()
        && let Ok(rgb) = pawsh_core::parse_hex_color(hex)
    {
        return (rgb_to_hsla(rgb, 1.0), rgb_to_hsla(rgb, 0.16));
    }
    match env.preset {
        EnvironmentPreset::Production => (theme.danger, glass.danger_tint),
        EnvironmentPreset::Staging => (theme.warning, glass.warning_tint),
        EnvironmentPreset::Development => (theme.success, glass.control_active_bg),
        EnvironmentPreset::Testing => (theme.accent, glass.accent_tint),
        EnvironmentPreset::Sandbox | EnvironmentPreset::Custom(_) => (
            rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
            glass.pill_bg,
        ),
    }
}

fn render_empty_hosts_state(
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> gpui::Div {
    let theme = view.theme;
    let add_sink = Rc::clone(sink);
    let hover_bg = glass.control_hover_bg;
    div()
        .mx(px(12.0))
        .mt(px(18.0))
        .py(px(16.0))
        .px(px(12.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .child(render_icon(IconName::Server, ICON_EMPTY, theme.text_muted))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(view.t("ssh.sidebar.empty_title").into_owned()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("ssh.sidebar.empty_subtitle").into_owned()),
        )
        .child(
            div()
                .id("ssh-sidebar-empty-add-host")
                .mt(px(4.0))
                .max_w_full()
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(glass.control_bg)
                .border_1()
                .border_color(glass.subtle_border)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    add_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenNewHostModal),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Plus, ICON_SM, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(view.t("ssh.sidebar.add_host").into_owned()),
                ),
        )
}

fn render_zero_match_state(
    query: &str,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> gpui::Div {
    let theme = view.theme;
    let mut box_el = div()
        .mx(px(10.0))
        .mt(px(8.0))
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text_muted)
                .child(view.t_args("ssh.sidebar.no_matches", &[("query", query)])),
        );

    if let Some(target) = parse_quick_connect_target(query) {
        let qc_sink = Rc::clone(sink);
        let target_click = target.clone();
        let hover_bg = glass.control_hover_bg;
        box_el = box_el.child(
            div()
                .id("ssh-sidebar-quick-connect-match")
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .cursor_pointer()
                .bg(glass.accent_tint)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_ev, window, cx| {
                    qc_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ConnectQuickTarget(target_click.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(render_icon(IconName::Zap, ICON_INLINE, theme.accent).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(view.t_args("ssh.sidebar.connect_to", &[("target", &target)])),
                ),
        );
    }

    box_el
}
