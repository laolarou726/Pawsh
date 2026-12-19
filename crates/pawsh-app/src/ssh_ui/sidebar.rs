//! Collapsible 264px frosted glass SSH & Sessions sidebar (`docs/design-spec.md` §2.3).
//!
//! Includes:
//! - Instant search filter bar + `+ Add Host` button
//! - **Active Sessions** section (click to focus pane, hover `×` to close)
//! - **Saved Profiles** section (favorites star, `user@host:port`, group pill, Connect / Split / Edit / Delete actions)
//! - **Imported (`~/.ssh/config`)** section with `~/.ssh/config` badge, Reload action, and one-click connect

use crate::chrome::{GlassTokens, resolve_color_tag, status_dot_color};
use crate::ssh_ui::{
    SshInputFocus, SshUiAction, SshUiActionHandler, SshUiState, parse_quick_connect_target,
    profile_matches_query,
};
use crate::state::PawshState;
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};
use pawsh_core::{ConnectionState, ConnectionTarget, PaneId, SessionId, SshProfile, TabId};

/// Default width of the SSH & Sessions sidebar in logical pixels.
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 264.0;

/// View-model item representing an open pane/session in the Active Sessions list.
#[derive(Clone, Debug)]
pub struct ActiveSessionItem {
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub title: String,
    pub subtitle: String,
    pub is_ssh: bool,
    pub connection_state: ConnectionState,
    pub is_active: bool,
}

/// Complete props for [`render_ssh_sidebar`].
pub struct SidebarProps<'a> {
    pub width: f32,
    pub active_sessions: Vec<ActiveSessionItem>,
    pub saved_profiles: &'a [SshProfile],
    pub imported_profiles: &'a [SshProfile],
    pub ui_state: &'a SshUiState,
}

impl<'a> SidebarProps<'a> {
    /// Collects all currently open workspace panes across tabs into [`ActiveSessionItem`]s.
    pub fn active_sessions_from_state(state: &PawshState) -> Vec<ActiveSessionItem> {
        let mut items = Vec::new();
        for tab in &state.tabs {
            for pane_id in tab.layout.pane_ids() {
                if let Some(session_id) = tab.layout.session_for_pane(pane_id)
                    && let Some(sess) = state.sessions.get(&session_id)
                {
                    let (title, subtitle) = match &sess.target {
                        ConnectionTarget::Ssh(p) => (
                            if !p.name.is_empty() {
                                p.name.clone()
                            } else {
                                p.display_address()
                            },
                            p.display_address(),
                        ),
                        ConnectionTarget::LocalShell(_) => (
                            if !sess.title.is_empty() {
                                sess.title.clone()
                            } else {
                                sess.target.display_label()
                            },
                            "Local PTY".to_string(),
                        ),
                    };
                    items.push(ActiveSessionItem {
                        tab_id: tab.id,
                        pane_id,
                        session_id,
                        title,
                        subtitle,
                        is_ssh: sess.target.is_ssh(),
                        connection_state: sess.connection_state.clone(),
                        is_active: tab.id == state.active_tab && pane_id == tab.focused_pane,
                    });
                }
            }
        }
        items
    }
}

/// Renders the collapsible frosted glass SSH & Sessions sidebar.
pub fn render_ssh_sidebar(
    props: &SidebarProps<'_>,
    theme: &ResolvedTheme,
    on_action: &SshUiActionHandler,
) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    let width = props.width.clamp(210.0, 380.0);
    let query = props.ui_state.sidebar_filter.trim();
    let query_lower = query.to_ascii_lowercase();
    let search_focused = props.ui_state.focused_input == Some(SshInputFocus::SidebarFilter);

    // Filter active sessions
    let filtered_sessions: Vec<&ActiveSessionItem> = props
        .active_sessions
        .iter()
        .filter(|s| {
            query_lower.is_empty()
                || s.title.to_ascii_lowercase().contains(&query_lower)
                || s.subtitle.to_ascii_lowercase().contains(&query_lower)
        })
        .collect();

    // Filter & sort saved profiles (favorites first, then alphabetical)
    let mut filtered_saved: Vec<&SshProfile> = props
        .saved_profiles
        .iter()
        .filter(|p| profile_matches_query(p, query))
        .collect();
    filtered_saved.sort_by_key(|p| (!p.favorite, p.name.to_ascii_lowercase()));

    // Filter imported `~/.ssh/config` profiles
    let mut filtered_imported: Vec<&SshProfile> = props
        .imported_profiles
        .iter()
        .filter(|p| profile_matches_query(p, query))
        .collect();
    filtered_imported.sort_by_key(|p| p.name.to_ascii_lowercase());

    // Top bar: instant filter input + `+ Add Host` button
    let focus_search = on_action.clone();
    let clear_search = on_action.clone();
    let add_host = on_action.clone();

    let mut search_box = div()
        .id("sidebar-search-input")
        .flex_1()
        .min_w(px(0.0))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(glass.z3_elevated)
        .border_1()
        .border_color(if search_focused {
            theme.accent
        } else {
            glass.elevated_border
        })
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .cursor_text()
        .on_click(move |_ev, window, cx| {
            focus_search(
                SshUiAction::FocusInput(Some(SshInputFocus::SidebarFilter)),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(if search_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child("⌕"),
        );

    let search_content = if props.ui_state.sidebar_filter.is_empty() {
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
                    .child("Filter hosts, groups…"),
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
                    .child(props.ui_state.sidebar_filter.clone()),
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

    if !props.ui_state.sidebar_filter.is_empty() {
        let clear_hover_bg = glass.z3_hover;
        let clear_hover_fg = theme.text;
        search_box = search_box.child(
            div()
                .id("sidebar-search-clear")
                .w(px(16.0))
                .h(px(16.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(clear_hover_bg).text_color(clear_hover_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    clear_search(SshUiAction::UpdateSidebarFilter(String::new()), window, cx);
                })
                .child("×"),
        );
    }

    let add_hover_border = theme.accent;
    let top_bar = div()
        .h(px(40.0))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .border_b_1()
        .border_color(glass.hairline)
        .child(search_box)
        .child(
            div()
                .id("sidebar-add-host")
                .w(px(28.0))
                .h(px(28.0))
                .flex_shrink_0()
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(glass.accent_tint)
                .border_1()
                .border_color(glass.accent_border)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .hover(move |s| s.border_color(add_hover_border))
                .on_click(move |_ev, window, cx| {
                    add_host(SshUiAction::OpenNewHostModal, window, cx);
                })
                .child("+"),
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
        .gap(px(10.0));

    // 1. ACTIVE SESSIONS section
    if !filtered_sessions.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                "ACTIVE SESSIONS",
                filtered_sessions.len(),
                None,
                theme,
                &glass,
            ));
        for session in &filtered_sessions {
            sec = sec.child(render_active_session_row(session, theme, &glass, on_action));
        }
        scroll = scroll.child(sec);
    }

    // 2. SAVED PROFILES section
    if !filtered_saved.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                "SAVED PROFILES",
                filtered_saved.len(),
                None,
                theme,
                &glass,
            ));
        for profile in &filtered_saved {
            sec = sec.child(render_profile_row(profile, false, theme, &glass, on_action));
        }
        scroll = scroll.child(sec);
    }

    // 3. IMPORTED (~/.ssh/config) section
    if !filtered_imported.is_empty() || (query.is_empty() && !props.imported_profiles.is_empty()) {
        let reload_action = on_action.clone();
        let hover_bg = glass.z3_hover;
        let hover_fg = theme.text;
        let reload_btn = div()
            .id("sidebar-reload-ssh-config")
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(px(10.0))
            .text_color(theme.text_muted)
            .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
            .on_click(move |_ev, window, cx| {
                reload_action(SshUiAction::ReloadSshConfig, window, cx);
            })
            .child("↻");

        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .px(px(10.0))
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
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("IMPORTED"),
                        )
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(glass.z3_elevated)
                                .border_1()
                                .border_color(glass.hairline)
                                .text_size(px(9.0))
                                .text_color(theme.text_muted)
                                .child("~/.ssh/config"),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(format!("{}", filtered_imported.len())),
                        ),
                )
                .child(reload_btn),
        );

        for profile in &filtered_imported {
            sec = sec.child(render_profile_row(profile, true, theme, &glass, on_action));
        }
        scroll = scroll.child(sec);
    }

    // 4. Empty or Zero-Match State
    let no_profiles_at_all =
        props.saved_profiles.is_empty() && props.imported_profiles.is_empty();
    let no_matches = !query.is_empty()
        && filtered_sessions.is_empty()
        && filtered_saved.is_empty()
        && filtered_imported.is_empty();

    if no_matches {
        scroll = scroll.child(render_zero_match_state(query, theme, &glass, on_action));
    } else if no_profiles_at_all && query.is_empty() {
        scroll = scroll.child(render_empty_hosts_state(theme, &glass, on_action));
    }

    div()
        .id("pawsh-ssh-sidebar")
        .w(px(width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .bg(glass.z2_chrome)
        .border_r_1()
        .border_color(glass.hairline)
        .child(top_bar)
        .child(scroll)
}

fn render_section_header(
    label: &'static str,
    count: usize,
    badge: Option<&'static str>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
) -> AnyElement {
    let mut row = div()
        .px(px(10.0))
        .py(px(3.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.z3_elevated)
                .text_size(px(9.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(format!("{count}")),
        );

    if let Some(b) = badge {
        row = row.child(
            div()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.z3_elevated)
                .border_1()
                .border_color(glass.hairline)
                .text_size(px(9.0))
                .text_color(theme.text_muted)
                .child(b),
        );
    }

    row.into_any_element()
}

fn render_active_session_row(
    item: &ActiveSessionItem,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let row_id = SharedString::from(format!("sidebar-sess-{}", item.pane_id));
    let grp = SharedString::from(format!("sidebar-sess-grp-{}", item.pane_id));
    let close_id = SharedString::from(format!("sidebar-sess-close-{}", item.pane_id));

    let dot = status_dot_color(&item.connection_state, theme);
    let hover_bg = glass.z3_hover;
    let danger_bg = glass.danger_tint;
    let danger_fg = theme.danger;

    let tab_id = item.tab_id;
    let pane_id = item.pane_id;
    let focus_action = on_action.clone();
    let close_action = on_action.clone();

    div()
        .id(row_id)
        .group(grp.clone())
        .h(px(36.0))
        .mx(px(6.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .bg(if item.is_active {
            glass.z3_elevated
        } else {
            rgba(0x00000000).into()
        })
        .border_1()
        .border_color(if item.is_active {
            glass.accent_border
        } else {
            rgba(0x00000000).into()
        })
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .on_click(move |_ev, window, cx| {
            focus_action(SshUiAction::FocusSession { tab_id, pane_id }, window, cx);
        })
        .child(div().w(px(6.0)).h(px(6.0)).flex_shrink_0().rounded_full().bg(dot))
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if item.is_ssh {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(if item.is_ssh { "◈" } else { ">_" }),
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
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(theme.text)
                        .truncate()
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(item.subtitle.clone()),
                ),
        )
        .child(
            div()
                .id(close_id)
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .opacity(0.0)
                .group_hover(grp, |s| s.opacity(1.0))
                .hover(move |s| s.bg(danger_bg).text_color(danger_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    close_action(SshUiAction::CloseSession { pane_id }, window, cx);
                })
                .child("×"),
        )
        .into_any_element()
}

fn render_profile_row(
    profile: &SshProfile,
    is_imported: bool,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let prefix = if is_imported { "imp" } else { "sav" };
    let row_id = SharedString::from(format!("sidebar-prof-{prefix}-{}", profile.id.0));
    let grp = SharedString::from(format!("sidebar-prof-grp-{prefix}-{}", profile.id.0));
    let conn_id = SharedString::from(format!("sidebar-prof-conn-{prefix}-{}", profile.id.0));
    let split_id = SharedString::from(format!("sidebar-prof-split-{prefix}-{}", profile.id.0));
    let edit_id = SharedString::from(format!("sidebar-prof-edit-{prefix}-{}", profile.id.0));
    let del_id = SharedString::from(format!("sidebar-prof-del-{prefix}-{}", profile.id.0));
    let fav_id = SharedString::from(format!("sidebar-prof-fav-{prefix}-{}", profile.id.0));

    let dot_color = resolve_color_tag(profile.color_tag.as_deref(), theme)
        .unwrap_or_else(|| {
            if is_imported {
                rgb_to_hsla(theme.theme.colors.text_muted, 0.55)
            } else {
                theme.accent
            }
        });

    let hover_bg = glass.z3_hover;
    let action_hover_bg = glass.z3_elevated;
    let accent_fg = theme.accent;
    let text_fg = theme.text;
    let danger_bg = glass.danger_tint;
    let danger_fg = theme.danger;

    let p_click = profile.clone();
    let p_conn = profile.clone();
    let p_split = profile.clone();
    let p_edit = profile.clone();
    let p_del_id = profile.id.0.clone();
    let p_fav_id = profile.id.0.clone();

    let click_act = on_action.clone();
    let conn_act = on_action.clone();
    let split_act = on_action.clone();
    let edit_act = on_action.clone();
    let del_act = on_action.clone();
    let fav_act = on_action.clone();

    let display_name = if profile.name.is_empty() {
        profile.display_address()
    } else {
        profile.name.clone()
    };

    let mut line1 = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .min_w(px(0.0));

    if !is_imported && profile.favorite {
        line1 = line1.child(
            div()
                .id(fav_id.clone())
                .flex_shrink_0()
                .text_size(px(11.0))
                .text_color(theme.warning)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    fav_act(SshUiAction::ToggleProfileFavorite(p_fav_id.clone()), window, cx);
                })
                .child("★"),
        );
    }

    line1 = line1.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .truncate()
            .child(display_name),
    );

    if let Some(group) = &profile.group {
        if !group.trim().is_empty() {
            line1 = line1.child(
                div()
                    .flex_shrink_0()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(glass.z3_elevated)
                    .border_1()
                    .border_color(glass.hairline)
                    .text_size(px(9.0))
                    .text_color(theme.text_muted)
                    .child(group.clone()),
            );
        }
    } else if is_imported {
        line1 = line1.child(
            div()
                .flex_shrink_0()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.z3_elevated)
                .border_1()
                .border_color(glass.hairline)
                .text_size(px(9.0))
                .text_color(theme.text_muted)
                .child("ssh_config"),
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
                .id(conn_id)
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(theme.accent)
                .hover(move |s| s.bg(action_hover_bg).text_color(accent_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    conn_act(SshUiAction::ConnectProfile(p_conn.clone()), window, cx);
                })
                .child("▶"),
        )
        .child(
            div()
                .id(split_id)
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(action_hover_bg).text_color(text_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    split_act(
                        SshUiAction::ConnectProfileInSplit(p_split.clone()),
                        window,
                        cx,
                    );
                })
                .child("◫"),
        )
        .child(
            div()
                .id(edit_id)
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(action_hover_bg).text_color(text_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    edit_act(SshUiAction::OpenEditHostModal(p_edit.clone()), window, cx);
                })
                .child("✎"),
        );

    if !is_imported {
        actions = actions.child(
            div()
                .id(del_id)
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(danger_bg).text_color(danger_fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    del_act(SshUiAction::DeleteProfile(p_del_id.clone()), window, cx);
                })
                .child("×"),
        );
    }

    div()
        .id(row_id)
        .group(grp)
        .h(px(44.0))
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
            click_act(SshUiAction::ConnectProfile(p_click.clone()), window, cx);
        })
        .child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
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
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let add_action = on_action.clone();
    let hover_border = theme.accent;
    div()
        .mx(px(10.0))
        .mt(px(12.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(glass.z3_elevated)
        .border_1()
        .border_color(glass.hairline)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(18.0))
                .text_color(theme.text_muted)
                .child("◈"),
        )
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child("No SSH hosts configured"),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child("Hosts in ~/.ssh/config load automatically."),
        )
        .child(
            div()
                .id("sidebar-empty-add-host")
                .mt(px(4.0))
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(glass.accent_tint)
                .border_1()
                .border_color(glass.accent_border)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.border_color(hover_border))
                .on_click(move |_ev, window, cx| {
                    add_action(SshUiAction::OpenNewHostModal, window, cx);
                })
                .child("+ Add SSH Host"),
        )
        .into_any_element()
}

fn render_zero_match_state(
    query: &str,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let mut box_el = div()
        .mx(px(10.0))
        .mt(px(8.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(glass.z3_elevated)
        .border_1()
        .border_color(glass.hairline)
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
        let qc_action = on_action.clone();
        let target_click = target.clone();
        let hover_border = theme.accent;
        box_el = box_el.child(
            div()
                .id("sidebar-quick-connect-match")
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(glass.accent_tint)
                .border_1()
                .border_color(glass.accent_border)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .hover(move |s| s.border_color(hover_border))
                .on_click(move |_ev, window, cx| {
                    qc_action(
                        SshUiAction::ConnectQuickTarget(target_click.clone()),
                        window,
                        cx,
                    );
                })
                .child(format!("⚡ Quick connect to {target} →")),
        );
    }

    box_el.into_any_element()
}
