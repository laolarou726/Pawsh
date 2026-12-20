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
use pawsh_ssh::{SSH_TRANSPORT_ID, SshProfile};
use pawsh_ui::{
    ActiveSessionSummary, GlassTokens, HostActionSink, ICON_EMPTY, ICON_INLINE, ICON_SM,
    ICON_TOOLBAR, IconName, ResolvedTheme, WorkspaceRenderView, render_icon, resolve_color_tag,
    rgb_to_hsla, status_dot_color,
};
use std::rc::Rc;
use std::sync::Arc;

/// Renders the collapsible translucent SSH & Sessions sidebar using pre-computed
/// [`SidebarFilterCache`] indices and `Arc<SshProfile>` handles.
pub fn render_ssh_sidebar(
    width: f32,
    saved_profiles: &[Arc<SshProfile>],
    imported_profiles: &[Arc<SshProfile>],
    cache: &SidebarFilterCache,
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui::Stateful<gpui::Div> {
    let theme = view.theme;
    let glass = GlassTokens::from_theme(theme);
    let width = width.clamp(210.0, 380.0);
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
        .child(render_icon(
            IconName::Search,
            ICON_INLINE,
            if search_focused {
                theme.accent
            } else {
                theme.text_muted
            },
        ));

    let search_content = if ui_state.sidebar_filter.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .child(if search_focused {
                div()
                    .w(px(1.5))
                    .h(px(13.0))
                    .mr(px(2.0))
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child("Filter hosts…"),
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

    // 1. Active Sessions section
    if !filtered_sessions.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                "Active Sessions",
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
                "Saved Hosts",
                saved_indices.len(),
                theme,
            ));
        for (pos, &idx) in saved_indices.iter().enumerate() {
            if let Some(profile) = saved_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    false,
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
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                reload_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ReloadSshConfig),
                    window,
                    cx,
                );
            })
            .child(render_icon(IconName::RefreshCw, ICON_SM, theme.text_muted));

        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .px(px(12.0))
                .py(px(3.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_muted)
                                .child("~/.ssh/config"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.65))
                                .child(format!("{}", imported_indices.len())),
                        ),
                )
                .child(reload_btn),
        );

        for (pos, &idx) in imported_indices.iter().enumerate() {
            if let Some(profile) = imported_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    true,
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
            render_zero_match_state(query, theme, &glass, sink),
        ));
    } else if no_profiles_at_all && query.is_empty() {
        scroll = scroll.child(view.motion.wrap_fade_in(
            "ssh-sidebar-empty-hosts",
            view.motion.fast_duration,
            view.reduce_motion,
            render_empty_hosts_state(theme, &glass, sink),
        ));
    }

    div()
        .id("pawsh-ssh-sidebar")
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .bg(glass.sidebar_bg)
        .border_r_1()
        .border_color(glass.divider)
        .child(top_bar)
        .child(scroll)
}

fn render_section_header(label: &'static str, count: usize, theme: &ResolvedTheme) -> AnyElement {
    div()
        .px(px(12.0))
        .py(px(3.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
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
    let focus_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);

    div()
        .id(("ssh-sess-row", pane_key))
        .group(grp.clone())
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
        .child(render_icon(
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
        ))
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
        .child(
            div()
                .id(("ssh-sess-close", pane_key))
                .w(px(20.0))
                .h(px(20.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.0)
                .group_hover(grp, |s| s.opacity(1.0))
                .hover(move |s| s.bg(close_hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    close_sink(HostAction::ClosePane(pane_id), window, cx);
                })
                .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
        )
        .into_any_element()
}

fn render_profile_row(
    profile: &Arc<SshProfile>,
    is_imported: bool,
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

    if let Some(group) = &profile.group
        && !group.trim().is_empty()
    {
        line1 = line1.child(
            div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.pill_bg)
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .child(group.clone()),
        );
    }

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .opacity(0.0)
        .group_hover(grp.clone(), |s| s.opacity(1.0))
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

    if !is_imported {
        actions = actions.child(
            div()
                .id(("ssh-sav-del", key))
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
        .child(render_icon(IconName::Server, ICON_INLINE, icon_color))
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

fn render_empty_hosts_state(
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> gpui::Div {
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
                .child("No SSH hosts yet"),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child("~/.ssh/config hosts appear automatically."),
        )
        .child(
            div()
                .id("ssh-sidebar-empty-add-host")
                .mt(px(4.0))
                .h(px(30.0))
                .px(px(12.0))
                .rounded(px(7.0))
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
                .child(render_icon(IconName::Plus, ICON_SM, theme.accent))
                .child("Add SSH Host"),
        )
}

fn render_zero_match_state(
    query: &str,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> gpui::Div {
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
                .child(format!("No matches for \"{query}\"")),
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
                .child(render_icon(IconName::Zap, ICON_INLINE, theme.accent))
                .child(format!("Connect to {target}")),
        );
    }

    box_el
}
