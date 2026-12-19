//! Native macOS translucent SSH & Sessions sidebar (`256px`–`264px`).
//!
//! Uses quiet borderless list rows (`control_hover_bg` / `control_active_bg`), recessed
//! search input (`control_bg`), understated `11px` section labels, and crisp embedded
//! Lucide SVG icons (`14px`–`22px`) throughout.

use crate::chrome::{GlassTokens, resolve_color_tag, status_dot_color};
use crate::icons::{ICON_EMPTY, ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use crate::motion::{DURATION_FAST, animate_fade_in};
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
                            "Local Shell".to_string(),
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

/// Renders the native translucent SSH & Sessions sidebar.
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

    // Top bar: quiet recessed filter input + `+` add-host icon button
    let focus_search = on_action.clone();
    let clear_search = on_action.clone();
    let add_host = on_action.clone();

    let mut search_box = div()
        .id("sidebar-search-input")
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
            focus_search(
                SshUiAction::FocusInput(Some(SshInputFocus::SidebarFilter)),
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
        let clear_hover_bg = glass.control_hover_bg;
        search_box = search_box.child(
            div()
                .id("sidebar-search-clear")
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
                    clear_search(SshUiAction::UpdateSidebarFilter(String::new()), window, cx);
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
                .id("sidebar-add-host")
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
                    add_host(SshUiAction::OpenNewHostModal, window, cx);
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
            sec = sec.child(render_active_session_row(session, theme, &glass, on_action));
        }
        scroll = scroll.child(sec);
    }

    // 2. Saved Hosts section
    if !filtered_saved.is_empty() {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_section_header(
                "Saved Hosts",
                filtered_saved.len(),
                theme,
            ));
        for profile in &filtered_saved {
            sec = sec.child(render_profile_row(profile, false, theme, &glass, on_action));
        }
        scroll = scroll.child(sec);
    }

    // 3. Imported (`~/.ssh/config`) section
    if !filtered_imported.is_empty() || (query.is_empty() && !props.imported_profiles.is_empty()) {
        let reload_action = on_action.clone();
        let hover_bg = glass.control_hover_bg;
        let reload_btn = div()
            .id("sidebar-reload-ssh-config")
            .w(px(22.0))
            .h(px(20.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                reload_action(SshUiAction::ReloadSshConfig, window, cx);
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
                                .text_color(rgb_to_hsla(theme.theme.colors.text_muted, 0.65))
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
        scroll = scroll.child(animate_fade_in(
            "sidebar-zero-match",
            DURATION_FAST,
            render_zero_match_state(query, theme, &glass, on_action),
        ));
    } else if no_profiles_at_all && query.is_empty() {
        scroll = scroll.child(animate_fade_in(
            "sidebar-empty-hosts",
            DURATION_FAST,
            render_empty_hosts_state(theme, &glass, on_action),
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
                .text_color(rgb_to_hsla(theme.theme.colors.text_muted, 0.65))
                .child(format!("{count}")),
        )
        .into_any_element()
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
    let hover_bg = glass.control_hover_bg;
    let close_hover_bg = glass.control_active_bg;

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
            focus_action(SshUiAction::FocusSession { tab_id, pane_id }, window, cx);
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
            if item.is_ssh {
                IconName::Server
            } else {
                IconName::Terminal
            },
            ICON_INLINE,
            if item.is_ssh {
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
                .id(close_id)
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
                    close_action(SshUiAction::CloseSession { pane_id }, window, cx);
                })
                .child(render_icon(IconName::Close, ICON_SM, theme.text_muted)),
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
    let split_id = SharedString::from(format!("sidebar-prof-split-{prefix}-{}", profile.id.0));
    let edit_id = SharedString::from(format!("sidebar-prof-edit-{prefix}-{}", profile.id.0));
    let del_id = SharedString::from(format!("sidebar-prof-del-{prefix}-{}", profile.id.0));
    let fav_id = SharedString::from(format!("sidebar-prof-fav-{prefix}-{}", profile.id.0));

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

    let p_click = profile.clone();
    let p_split = profile.clone();
    let p_edit = profile.clone();
    let p_del_id = profile.id.0.clone();
    let p_fav_id = profile.id.0.clone();

    let click_act = on_action.clone();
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
                .id(fav_id)
                .flex_shrink_0()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    fav_act(SshUiAction::ToggleProfileFavorite(p_fav_id.clone()), window, cx);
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
                .id(split_id)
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
                    split_act(
                        SshUiAction::ConnectProfileInSplit(p_split.clone()),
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
                .id(edit_id)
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
                    edit_act(SshUiAction::OpenEditHostModal(p_edit.clone()), window, cx);
                })
                .child(render_icon(IconName::Edit, ICON_SM, theme.text_muted)),
        );

    if !is_imported {
        actions = actions.child(
            div()
                .id(del_id)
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
                    del_act(SshUiAction::DeleteProfile(p_del_id.clone()), window, cx);
                })
                .child(render_icon(IconName::Trash, ICON_SM, theme.danger)),
        );
    }

    div()
        .id(row_id)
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
            click_act(SshUiAction::ConnectProfile(p_click.clone()), window, cx);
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
    on_action: &SshUiActionHandler,
) -> gpui::Div {
    let add_action = on_action.clone();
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
                .id("sidebar-empty-add-host")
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
                    add_action(SshUiAction::OpenNewHostModal, window, cx);
                })
                .child(render_icon(IconName::Plus, ICON_SM, theme.accent))
                .child("Add SSH Host"),
        )
}

fn render_zero_match_state(
    query: &str,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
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
        let qc_action = on_action.clone();
        let target_click = target.clone();
        let hover_bg = glass.control_hover_bg;
        box_el = box_el.child(
            div()
                .id("sidebar-quick-connect-match")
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
                    qc_action(
                        SshUiAction::ConnectQuickTarget(target_click.clone()),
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
