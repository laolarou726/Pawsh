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
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{EnvironmentPreset, SSH_TRANSPORT_ID, SshEnvironmentTag, SshProfile};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, EmptyState, IconButton, ListRow,
    SearchInput, SectionHeader, Tone,
};
use pawsh_ui::motion::{MotionExt, MotionPolicy, SmoothScrollExt, TransitionPreset};
use pawsh_ui::{
    ActiveSessionSummary, GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName,
    ResolvedTheme, WorkspaceRenderView, render_icon, resolve_color_tag, rgb_to_hsla,
    status_dot_color,
};
use std::rc::Rc;
use std::sync::Arc;

#[inline]
fn effective_motion(view: &WorkspaceRenderView<'_>) -> MotionPolicy {
    if view.reduce_motion {
        MotionPolicy::instant()
    } else {
        *view.motion
    }
}

/// Renders the collapsible translucent SSH & Sessions sidebar body inside `DrawerContainer`
/// using pre-computed [`SidebarFilterCache`] indices and `Arc<SshProfile>` handles.
#[allow(clippy::too_many_arguments)]
pub fn render_ssh_sidebar(
    _width: f32,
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
    let ct = &theme.components;
    let glass = GlassTokens::from_theme(theme);
    let motion = effective_motion(view);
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

    // Top bar: SearchInput + `+` add-host IconButton
    let focus_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let add_sink = Rc::clone(sink);

    let search_input = SearchInput::new(
        "ssh-sidebar-search-input",
        ui_state.sidebar_filter.clone(),
        IconName::Search,
        ct,
    )
    .placeholder(view.t("ssh.sidebar.filter_placeholder").into_owned())
    .clear_icon(IconName::Close)
    .clear_tooltip(view.t("ssh.tooltip.clear").into_owned())
    .focused(search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SshUiMessage::FocusInput(Some(SshInputFocus::SidebarFilter)),
            ),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        cx.stop_propagation();
        clear_sink(
            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::UpdateSidebarFilter(String::new())),
            window,
            cx,
        );
    });

    let add_btn = IconButton::new("ssh-sidebar-add-host", IconName::Plus, ct)
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon_size(ICON_TOOLBAR)
        .tooltip_with_shortcut(
            view.t("ssh.tooltip.add_host").into_owned(),
            if cfg!(target_os = "macos") {
                "⌘⇧H"
            } else {
                "Ctrl+Shift+H"
            },
        )
        .motion(motion)
        .on_click(move |window, cx| {
            add_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenNewHostModal),
                window,
                cx,
            );
        });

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
        .child(div().flex_1().min_w(px(0.0)).child(search_input))
        .child(add_btn);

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
        let msg = view.t_args("ssh.sidebar.sync_error_prefix", &[("error", err)]);
        scroll = scroll.child(
            div().mx(px(8.0)).child(
                Banner::new("ssh-sidebar-sync-error", msg, ct)
                    .tone(Tone::Danger)
                    .motion(motion)
                    .dismiss(IconName::Close, move |window, cx| {
                        dismiss_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::DismissSshSyncError,
                            ),
                            window,
                            cx,
                        );
                    }),
            ),
        );
    }

    // 1. Active Sessions section
    if !filtered_sessions.is_empty() {
        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div().px(px(12.0)).py(px(2.0)).child(
                SectionHeader::new(view.t("ssh.sidebar.active_sessions").into_owned(), ct)
                    .trailing(format!("{}", filtered_sessions.len())),
            ),
        );
        for session in &filtered_sessions {
            sec = sec.child(render_active_session_row(
                session, view, theme, &glass, motion, sink,
            ));
        }
        scroll = scroll.child(sec);
    }

    // 2. Saved Hosts section (O(1) cached indices + Arc<SshProfile>, zero SshProfile clones!)
    if !saved_indices.is_empty() {
        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div().px(px(12.0)).py(px(2.0)).child(
                SectionHeader::new(view.t("ssh.sidebar.saved_hosts").into_owned(), ct)
                    .trailing(format!("{}", saved_indices.len())),
            ),
        );
        for (pos, &idx) in saved_indices.iter().enumerate() {
            if let Some(profile) = saved_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    false,
                    sync_enabled,
                    cache.saved_group(pos),
                    theme,
                    &glass,
                    motion,
                    sink,
                ));
            }
        }
        scroll = scroll.child(sec);
    }

    // 3. Imported (`~/.ssh/config`) section
    if !imported_indices.is_empty() || (query.is_empty() && !imported_profiles.is_empty()) {
        let reload_sink = Rc::clone(sink);
        let reload_tip = if sync_enabled {
            view.t("ssh.tooltip.sync_config").into_owned()
        } else {
            view.t("ssh.tooltip.reload_config").into_owned()
        };
        let reload_btn = IconButton::new("ssh-sidebar-reload-config", IconName::RefreshCw, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .tooltip_with_shortcut(
                reload_tip,
                if cfg!(target_os = "macos") {
                    "⌘⇧R"
                } else {
                    "Ctrl+Shift+R"
                },
            )
            .motion(motion)
            .on_click(move |window, cx| {
                let msg = if sync_enabled {
                    SshUiMessage::SyncSshConfigNow
                } else {
                    SshUiMessage::ReloadSshConfig
                };
                reload_sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
            });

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
                    .font_weight(FontWeight::SEMIBOLD)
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
                Badge::new(view.t("ssh.sidebar.sync_badge").into_owned(), ct).tone(Tone::Accent),
            );
        }

        let mut sec = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .px(px(12.0))
                .py(px(2.0))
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
                    motion,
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
        scroll = scroll.child(
            render_zero_match_state(query, view, motion, sink).motion_enter(
                "ssh-sidebar-zero-match",
                &motion,
                TransitionPreset::Fade,
            ),
        );
    } else if no_profiles_at_all && query.is_empty() {
        scroll = scroll.child(render_empty_hosts_state(view, motion, sink).motion_enter(
            "ssh-sidebar-empty-hosts",
            &motion,
            TransitionPreset::Fade,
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
        .filter(|s| s.target.transport_id == SSH_TRANSPORT_ID)
        .map_or_else(|| "SFTP".to_string(), |s| s.target.display_label());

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
            div().flex_1().min_w_0().child(
                Button::new(
                    "ssh-sidebar-open-sftp",
                    view.t("ssh.sidebar.quick_sftp").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Folder)
                .full_width()
                .motion(motion)
                .on_click(move |window, cx| {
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
                }),
            ),
        )
        .child(
            div().flex_1().min_w_0().child(
                Button::new(
                    "ssh-sidebar-open-tunnels",
                    view.t("ssh.sidebar.quick_tunnels").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::Wifi)
                .full_width()
                .motion(motion)
                .on_click(move |window, cx| {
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
                }),
            ),
        );

    div()
        .id("pawsh-ssh-sidebar")
        .w_full()
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(top_bar)
        .child(scroll.smooth_scroll())
        .child(footer_bar)
}

fn render_active_session_row(
    item: &ActiveSessionSummary,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let pane_key = item.pane_id.as_u64() as usize;
    let grp = SharedString::from(format!("ssh-sess-g-{pane_key:x}"));
    let is_ssh = item.transport_id == SSH_TRANSPORT_ID;
    let dot = status_dot_color(&item.connection_state, theme);

    let tab_id = item.tab_id;
    let pane_id = item.pane_id;
    let session_id = item.session_id;
    let session_title = item.title.clone();
    let focus_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let sftp_sink = Rc::clone(sink);
    let tunnels_sink = Rc::clone(sink);

    let mut action_pill = div()
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if is_ssh {
        action_pill = action_pill
            .child(
                IconButton::new(("ssh-sess-sftp", pane_key), IconName::Folder, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.t("ssh.tooltip.open_sftp").into_owned())
                    .motion(motion)
                    .on_click(move |window, cx| {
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
                    }),
            )
            .child(
                IconButton::new(("ssh-sess-tunnels", pane_key), IconName::Wifi, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.t("ssh.tooltip.open_tunnels").into_owned())
                    .motion(motion)
                    .on_click(move |window, cx| {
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
                    }),
            );
    }

    action_pill = action_pill.child(
        IconButton::new(("ssh-sess-close", pane_key), IconName::Close, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(ICON_SM)
            .tooltip(view.t("ssh.tooltip.close_session").into_owned())
            .motion(motion)
            .on_click(move |window, cx| {
                cx.stop_propagation();
                close_sink(HostAction::ClosePane(pane_id), window, cx);
            }),
    );

    let row_actions = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(6.0))
        .flex()
        .items_center()
        .invisible()
        .group_hover(grp.clone(), Styled::visible)
        .child(action_pill);

    let row = ListRow::new(("ssh-sess-row", pane_key), item.title.clone(), ct)
        .subtitle(item.subtitle.clone())
        .icon(if is_ssh {
            IconName::Server
        } else {
            IconName::Terminal
        })
        .status_color(dot)
        .selected(item.is_active)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            focus_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
        });

    div()
        .group(grp)
        .relative()
        .mx(px(6.0))
        .child(row)
        .child(row_actions)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_profile_row(
    profile: &Arc<SshProfile>,
    is_imported: bool,
    sync_enabled: bool,
    grp: SharedString,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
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

    let tag_color = resolve_color_tag(profile.color_tag.as_deref(), theme);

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

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;

    if !is_imported && profile.favorite {
        has_trailing = true;
        trailing = trailing.child(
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
        has_trailing = true;
        let (env_fg, env_bg) = resolve_env_pill_colors(env, theme, glass);
        trailing = trailing.child(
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
        has_trailing = true;
        trailing = trailing.child(Badge::new(".ssh", ct));
    }

    if let Some(group) = &profile.group
        && !group.trim().is_empty()
    {
        has_trailing = true;
        trailing = trailing.child(
            div()
                .max_w(px(72.0))
                .overflow_hidden()
                .child(Badge::new(group.clone(), ct)),
        );
    }

    let mut action_pill = div()
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(glass.subtle_border)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            IconButton::new((split_ns, key), IconName::SplitHorizontal, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(pawsh_core::t("ssh.tooltip.connect_split").into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    split_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ConnectProfileInSplit(Arc::clone(&p_split)),
                        ),
                        window,
                        cx,
                    );
                }),
        )
        .child(
            IconButton::new((edit_ns, key), IconName::Edit, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(pawsh_core::t("ssh.tooltip.edit_host").into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    edit_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::OpenEditHostModal(Arc::clone(&p_edit)),
                        ),
                        window,
                        cx,
                    );
                }),
        );

    if !is_imported || sync_enabled {
        let del_ns = if is_imported {
            "ssh-imp-del"
        } else {
            "ssh-sav-del"
        };
        action_pill = action_pill.child(
            IconButton::new((del_ns, key), IconName::Trash, ct)
                .variant(ButtonVariant::DangerOutline)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(pawsh_core::t("ssh.tooltip.delete_host").into_owned())
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    del_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::DeleteProfile(p_del_id.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    let actions = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(6.0))
        .flex()
        .items_center()
        .invisible()
        .group_hover(grp.clone(), Styled::visible)
        .child(action_pill);

    let mut row = ListRow::new((row_ns, key), profile.display_name(), ct)
        .subtitle(profile.display_address())
        .icon(IconName::Server)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            click_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    SshUiMessage::ConnectProfile(Arc::clone(&p_click)),
                ),
                window,
                cx,
            );
        });

    if let Some(color) = tag_color {
        row = row.status_color(color);
    }
    if has_trailing {
        row = row.trailing(trailing);
    }

    div()
        .group(grp)
        .relative()
        .mx(px(6.0))
        .child(row)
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
        EnvironmentPreset::Sandbox | EnvironmentPreset::Custom(_) => {
            (rgb_to_hsla(theme.palette.ansi.magenta, 1.0), glass.pill_bg)
        }
    }
}

fn render_empty_hosts_state(
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui::Div {
    let ct = &view.theme.components;
    let add_sink = Rc::clone(sink);
    div().mx(px(8.0)).child(
        EmptyState::new(view.t("ssh.sidebar.empty_title").into_owned(), ct)
            .icon(IconName::Server)
            .description(view.t("ssh.sidebar.empty_subtitle").into_owned())
            .action(
                view.t("ssh.sidebar.add_host").into_owned(),
                move |window, cx| {
                    add_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenNewHostModal),
                        window,
                        cx,
                    );
                },
            )
            .motion(motion),
    )
}

fn render_zero_match_state(
    query: &str,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui::Div {
    let ct = &view.theme.components;
    let mut box_el = div()
        .mx(px(10.0))
        .mt(px(4.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            EmptyState::new(
                view.t_args("ssh.sidebar.no_matches", &[("query", query)]),
                ct,
            )
            .icon(IconName::Search)
            .motion(motion),
        );

    if let Some(target) = parse_quick_connect_target(query) {
        let qc_sink = Rc::clone(sink);
        let target_click = target.clone();
        box_el = box_el.child(
            Button::new(
                "ssh-sidebar-quick-connect-match",
                view.t_args("ssh.sidebar.connect_to", &[("target", &target)]),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Zap)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                qc_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::ConnectQuickTarget(target_click.clone()),
                    ),
                    window,
                    cx,
                );
            }),
        );
    }

    box_el
}
