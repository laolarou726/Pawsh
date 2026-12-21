//! Performance-optimized translucent SSH & Sessions sidebar (`264px` default).
//!
//! Performance invariants:
//! - Profiles are stored as `Arc<SshProfile>` (zero `SshProfile` clones per row).
//! - Filtered & sorted indices + row hover group names are cached in [`SidebarFilterCache`]
//!   and recomputed ONLY when filter text or profile list version changes (never per frame).
//! - Interactive controls use zero-allocation tuple `ElementId`s (`(&'static str, usize)`).

use crate::PLUGIN_ID;
use crate::quick_connect::parse_quick_connect_target;
use crate::state::{
    SidebarFilterCache, SshInputFocus, SshUiMessage, SshUiState, profile_sidebar_subtitle,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::TabId;
use pawsh_plugin_api::{HostAction, TabGroupSnapshot, TabOrgSnapshot, TabOrganizationProvider};
use pawsh_ssh::{EnvironmentPreset, SSH_TRANSPORT_ID, SshEnvironmentTag, SshProfile};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, EmptyState, IconButton, ListRow,
    SearchInput, SectionHeader, Tone, TooltipView,
};
use pawsh_ui::motion::{
    MotionExt, MotionPolicy, SmoothScrollExt, TransitionPreset, lerp_hsla, with_hover_motion,
};
use pawsh_ui::{
    ActiveSessionSummary, GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName,
    ResolvedTheme, WorkspaceRenderView, hsla_relative_luminance, render_icon, resolve_color_tag,
    rgb_to_hsla, status_dot_color,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Runtime toggle between Flat and Tree presentation for the Active Sessions section
/// whenever `pawsh.tabs` publishes [`TabOrganizationProvider`] in `ServiceRegistry`.
static ACTIVE_SESSIONS_TREE_MODE: AtomicBool = AtomicBool::new(true);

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
    let motion = view.effective_motion();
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
    let sel_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let add_sink = Rc::clone(sink);
    let (filter_anchor, filter_cursor) = ui_state.input_selection(SshInputFocus::SidebarFilter);

    let search_input = SearchInput::new(
        "ssh-sidebar-search-input",
        ui_state.sidebar_filter.clone(),
        IconName::Search,
        ct,
    )
    .selection(filter_anchor, filter_cursor)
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
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SshUiMessage::SetInputSelection {
                    focus: SshInputFocus::SidebarFilter,
                    anchor,
                    cursor,
                },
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

    let keymgr_sink = Rc::clone(sink);
    let import_sink = Rc::clone(sink);

    let keymgr_btn = IconButton::new("ssh-sidebar-key-manager", IconName::Key, ct)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .icon_size(ICON_SM)
        .tooltip(view.t("ssh.tooltip.key_manager").into_owned())
        .motion(motion)
        .on_click(move |window, cx| {
            keymgr_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenKeyManager),
                window,
                cx,
            );
        });

    let import_btn = IconButton::new("ssh-sidebar-import-hosts", IconName::Download, ct)
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .icon_size(ICON_SM)
        .tooltip(view.t("ssh.tooltip.import_hosts").into_owned())
        .motion(motion)
        .on_click(move |window, cx| {
            import_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenHostImporter),
                window,
                cx,
            );
        });

    let add_btn = IconButton::new("ssh-sidebar-add-host", IconName::Plus, ct)
        .variant(ButtonVariant::Subtle)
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
        .px(px(8.0))
        .py(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .border_b_1()
        .border_color(glass.divider)
        .child(div().flex_1().min_w(px(0.0)).child(search_input))
        .child(keymgr_btn)
        .child(import_btn)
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

    // 1. Active Sessions section (supports Flat / Tree view when `pawsh.tabs` is active)
    if !filtered_sessions.is_empty() {
        let tab_org_provider = view
            .services
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|outer| Arc::clone(&*outer));
        let tree_mode =
            tab_org_provider.is_some() && ACTIVE_SESSIONS_TREE_MODE.load(Ordering::Relaxed);

        let mut header = SectionHeader::new(view.t("ssh.sidebar.active_sessions").into_owned(), ct)
            .trailing(format!("{}", filtered_sessions.len()));

        if tab_org_provider.is_some() {
            let toggle_sink = Rc::clone(sink);
            let tooltip = if tree_mode {
                view.t("tabs.sidebar.view_flat").into_owned()
            } else {
                view.t("tabs.sidebar.view_tree").into_owned()
            };
            let tree_btn =
                IconButton::new("ssh-sidebar-sessions-tree-toggle", IconName::Layers, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .active(tree_mode)
                    .tooltip(tooltip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        ACTIVE_SESSIONS_TREE_MODE.fetch_xor(true, Ordering::Relaxed);
                        toggle_sink(HostAction::NotifyPluginUi, window, cx);
                    });
            header = header.trailing_element(tree_btn);
        }

        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(div().px(px(12.0)).py(px(2.0)).child(header));

        if let Some(provider) = tab_org_provider.filter(|_| tree_mode) {
            let org = provider.snapshot();
            sec = sec.child(render_active_sessions_tree(
                &filtered_sessions,
                &org,
                &provider,
                view,
                theme,
                motion,
                sink,
            ));
        } else {
            for session in &filtered_sessions {
                sec = sec.child(render_active_session_row(
                    session, view, theme, motion, sink,
                ));
            }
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
                    view,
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

        let mut ssh_header = SectionHeader::new("~/.ssh/config", ct)
            .trailing(format!("{}", imported_indices.len()))
            .trailing_element(reload_btn);
        if sync_enabled {
            ssh_header = ssh_header.badge(
                Badge::new(view.t("ssh.sidebar.sync_badge").into_owned(), ct).tone(Tone::Accent),
            );
        }

        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(div().px(px(12.0)).py(px(2.0)).child(ssh_header));

        for (pos, &idx) in imported_indices.iter().enumerate() {
            if let Some(profile) = imported_profiles.get(idx) {
                sec = sec.child(render_profile_row(
                    profile,
                    true,
                    sync_enabled,
                    cache.imported_group(pos),
                    view,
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
        .h(px(38.0))
        .w_full()
        .flex_shrink_0()
        .px(px(10.0))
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
                .size(ControlSize::Sm)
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
                .size(ControlSize::Sm)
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

fn render_active_sessions_tree(
    filtered_sessions: &[&ActiveSessionSummary],
    org: &TabOrgSnapshot,
    provider: &Arc<dyn TabOrganizationProvider>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let mut sessions_by_tab: HashMap<TabId, Vec<&ActiveSessionSummary>> = HashMap::new();
    for &sess in filtered_sessions {
        sessions_by_tab.entry(sess.tab_id).or_default().push(sess);
    }
    let unread_tabs: HashSet<TabId> = org.unread_tabs.iter().copied().collect();
    let unread_sessions: HashSet<_> = org.unread_sessions.iter().copied().collect();
    let pinned_set: HashSet<TabId> = org.pinned_tabs.iter().copied().collect();
    let mut grouped_tabs: HashSet<TabId> = HashSet::new();
    for g in &org.groups {
        grouped_tabs.extend(g.tab_ids.iter().copied());
    }

    let mut tree = div().flex().flex_col().gap(px(3.0));

    // 1. Pinned tabs section
    let pinned_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|id| pinned_set.contains(id) && sessions_by_tab.contains_key(id))
        .collect();
    if !pinned_tabs.is_empty() {
        tree = tree.child(
            div()
                .px(px(14.0))
                .pt(px(2.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(render_icon(IconName::Star, 11.0, theme.accent))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text_muted)
                        .child(view.t("tabs.sidebar.pinned").into_owned()),
                ),
        );
        for tab_id in pinned_tabs {
            if let Some(items) = sessions_by_tab.get(&tab_id) {
                tree = tree.child(render_tree_tab_branch(
                    tab_id,
                    items,
                    unread_tabs.contains(&tab_id),
                    &unread_sessions,
                    false,
                    view,
                    theme,
                    motion,
                    sink,
                ));
            }
        }
    }

    // 2. Tab groups
    for group in &org.groups {
        let member_tabs: Vec<TabId> = group
            .tab_ids
            .iter()
            .copied()
            .filter(|id| !pinned_set.contains(id) && sessions_by_tab.contains_key(id))
            .collect();
        if member_tabs.is_empty() {
            continue;
        }
        let group_has_unread = member_tabs.iter().any(|id| unread_tabs.contains(id));
        tree = tree.child(render_ssh_tree_group_header(
            group,
            member_tabs.len(),
            group_has_unread,
            provider,
            theme,
            motion,
            sink,
        ));
        if !group.collapsed {
            let group_color =
                resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
            let mut branch = div()
                .ml(px(14.0))
                .pl(px(6.0))
                .border_l_2()
                .border_color(group_color.alpha(0.55))
                .flex()
                .flex_col()
                .gap(px(2.0));
            for tab_id in member_tabs {
                if let Some(items) = sessions_by_tab.get(&tab_id) {
                    branch = branch.child(render_tree_tab_branch(
                        tab_id,
                        items,
                        unread_tabs.contains(&tab_id),
                        &unread_sessions,
                        true,
                        view,
                        theme,
                        motion,
                        sink,
                    ));
                }
            }
            tree = tree.child(branch);
        }
    }

    // 3. Ungrouped tabs
    let ungrouped_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|id| {
            !pinned_set.contains(id)
                && !grouped_tabs.contains(id)
                && sessions_by_tab.contains_key(id)
        })
        .collect();
    for tab_id in ungrouped_tabs {
        if let Some(items) = sessions_by_tab.get(&tab_id) {
            tree = tree.child(render_tree_tab_branch(
                tab_id,
                items,
                unread_tabs.contains(&tab_id),
                &unread_sessions,
                false,
                view,
                theme,
                motion,
                sink,
            ));
        }
    }

    tree.into_any_element()
}

fn render_ssh_tree_group_header(
    group: &TabGroupSnapshot,
    count: usize,
    has_unread: bool,
    provider: &Arc<dyn TabOrganizationProvider>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let color = resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
    let group_id = group.id;
    let toggle_provider = Arc::clone(provider);
    let toggle_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;
    let chevron = if group.collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let label = if group.name.trim().is_empty() {
        format!("Group {}", group.id)
    } else {
        group.name.clone()
    };
    let radius_sm = ct.radius_sm;
    let text_color = ct.text;
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let is_collapsed = group.collapsed;

    with_hover_motion(
        ("ssh-sess-tree-grp-hover", group_id as usize),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-grp", group_id as usize))
                .mx(px(8.0))
                .px(px(7.0))
                .py(px(4.0))
                .rounded(px(radius_sm))
                .bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    toggle_provider.toggle_group_collapsed(group_id);
                    toggle_sink(HostAction::NotifyPluginUi, window, cx);
                })
                .child(render_icon(chevron, 12.0, text_muted))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_color)
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(text_muted)
                        .child(count.to_string()),
                );

            if has_unread && is_collapsed {
                row = row.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(accent));
            }
            row
        },
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_tree_tab_branch(
    tab_id: TabId,
    items: &[&ActiveSessionSummary],
    tab_unread: bool,
    unread_sessions: &HashSet<pawsh_core::SessionId>,
    indented: bool,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    if items.len() == 1 {
        let item = items[0];
        let has_unread = tab_unread || unread_sessions.contains(&item.session_id);
        let row = render_active_session_row(item, view, theme, motion, sink);
        if !has_unread {
            return row;
        }
        return div()
            .relative()
            .child(row)
            .child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .left(px(if indented { 4.0 } else { 10.0 }))
                    .w(px(5.0))
                    .h(px(5.0))
                    .rounded_full()
                    .bg(theme.accent),
            )
            .into_any_element();
    }

    // Multi-pane tab: render parent tab node with indented split-pane leaf rows
    let tab_title = view
        .tabs
        .iter()
        .find(|t| t.id == tab_id)
        .map_or_else(|| items[0].title.clone(), |t| t.title.clone());
    let is_active_tab = view.active_tab == tab_id;
    let select_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;

    let tab_title_fg = if is_active_tab {
        ct.text
    } else {
        ct.text_muted
    };
    let tab_icon_fg = if is_active_tab {
        theme.accent
    } else {
        ct.text_muted
    };
    let radius_sm = ct.radius_sm;
    let tab_key = tab_id.as_u64() as usize;

    let count_text = format!("{}×", items.len());
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let header = with_hover_motion(
        ("ssh-sess-tree-tab-hover", tab_key),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-tab", tab_key))
                .mx(px(8.0))
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(radius_sm))
                .bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    select_sink(HostAction::SelectTab(tab_id), window, cx);
                })
                .child(render_icon(IconName::SplitHorizontal, 12.0, tab_icon_fg))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(if is_active_tab {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(tab_title_fg)
                        .truncate()
                        .child(tab_title),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(text_muted)
                        .child(count_text),
                );
            if tab_unread {
                row = row.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(accent));
            }
            row
        },
    )
    .into_any_element();

    let mut container = div().flex().flex_col().gap(px(1.0)).child(header);
    let mut panes = div()
        .ml(px(14.0))
        .pl(px(4.0))
        .border_l_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(1.0));
    for &item in items {
        let has_unread = unread_sessions.contains(&item.session_id);
        let row = render_active_session_row(item, view, theme, motion, sink);
        if has_unread {
            panes = panes.child(
                div().relative().child(row).child(
                    div()
                        .absolute()
                        .top(px(8.0))
                        .left(px(4.0))
                        .w(px(5.0))
                        .h(px(5.0))
                        .rounded_full()
                        .bg(theme.accent),
                ),
            );
        } else {
            panes = panes.child(row);
        }
    }
    container = container.child(panes);
    container.into_any_element()
}

fn render_active_session_row(
    item: &ActiveSessionSummary,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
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
        .rounded(px(ct.radius_sm))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.control_shadow())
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
                    .box_size(22.0)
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
                    .box_size(22.0)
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
            .danger_hover(true)
            .box_size(22.0)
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
    view: &WorkspaceRenderView<'_>,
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
    let p_pill_fav_id = profile.id.clone();

    let click_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);
    let edit_sink = Rc::clone(sink);
    let del_sink = Rc::clone(sink);
    let fav_sink = Rc::clone(sink);
    let pill_fav_sink = Rc::clone(sink);

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;

    if !is_imported && profile.favorite {
        has_trailing = true;
        let fav_hover_bg = theme.control_hover_bg;
        let fav_active_bg = theme.control_active_bg;
        let fav_tip = view.t("ssh.tooltip.favorite_remove").into_owned();
        let comp_copy = *ct;
        let warn_fg = theme.warning;
        trailing = trailing.child(with_hover_motion(
            ("ssh-sav-fav-hover", key),
            true,
            &motion,
            move |hover_t| {
                div()
                    .id(("ssh-sav-fav", key))
                    .w(px(20.0))
                    .h(px(20.0))
                    .rounded(px(4.0))
                    .bg(lerp_hsla(gpui::transparent_black(), fav_hover_bg, hover_t))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(move |s| s.bg(fav_active_bg))
                    .tooltip(TooltipView::for_text(fav_tip, &comp_copy, motion))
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
                    .child(render_icon(IconName::Star, ICON_SM, warn_fg))
            },
        ));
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
        trailing = trailing.child(Badge::new(group.clone(), ct).max_width(72.0));
    }

    let edit_tip = if is_imported {
        view.t("ssh.tooltip.clone_host").into_owned()
    } else {
        view.t("ssh.tooltip.edit_host").into_owned()
    };

    let mut action_pill = div()
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(ct.radius_sm))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.control_shadow())
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if !is_imported {
        let fav_tip = if profile.favorite {
            view.t("ssh.tooltip.favorite_remove").into_owned()
        } else {
            view.t("ssh.tooltip.favorite_add").into_owned()
        };
        action_pill = action_pill.child(
            IconButton::new(("ssh-sav-pill-fav", key), IconName::Star, ct)
                .variant(ButtonVariant::Ghost)
                .active(profile.favorite)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(fav_tip)
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    pill_fav_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleProfileFavorite(p_pill_fav_id.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    action_pill = action_pill
        .child(
            IconButton::new((split_ns, key), IconName::SplitHorizontal, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.t("ssh.tooltip.connect_split").into_owned())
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
                .tooltip(edit_tip)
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
                .variant(ButtonVariant::Ghost)
                .danger_hover(true)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.t("ssh.tooltip.delete_host").into_owned())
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
        .subtitle(profile_sidebar_subtitle(profile))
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
    let is_light = theme.components.is_light;
    if let Some(hex) = env.effective_top_bar_color()
        && let Ok(rgb) = pawsh_core::parse_hex_color(hex)
    {
        let mut fg = rgb_to_hsla(rgb, 1.0);
        let lum = hsla_relative_luminance(fg);
        if is_light && lum > 0.55 {
            fg.l = (fg.l * 0.62).clamp(0.18, 0.42);
        } else if !is_light && lum < 0.16 {
            fg.l = (fg.l + 0.32).clamp(0.58, 0.82);
        }
        return (fg, rgb_to_hsla(rgb, if is_light { 0.14 } else { 0.18 }));
    }
    match env.preset {
        EnvironmentPreset::Production => (theme.danger, glass.danger_tint),
        EnvironmentPreset::Staging => (theme.warning, glass.warning_tint),
        EnvironmentPreset::Development => (
            theme.success,
            theme.success.alpha(if is_light { 0.12 } else { 0.16 }),
        ),
        EnvironmentPreset::Testing => (theme.accent, glass.accent_tint),
        EnvironmentPreset::Sandbox | EnvironmentPreset::Custom(_) => {
            let mag = rgb_to_hsla(theme.palette.ansi.magenta, 1.0);
            (mag, mag.alpha(if is_light { 0.12 } else { 0.16 }))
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
    let import_sink = Rc::clone(sink);
    div()
        .mx(px(8.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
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
        .child(
            Button::new(
                "ssh-sidebar-empty-import",
                view.t("ssh.sidebar.import_hosts").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                import_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::OpenHostImporter),
                    window,
                    cx,
                );
            }),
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
