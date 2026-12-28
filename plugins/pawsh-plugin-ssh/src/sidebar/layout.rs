//! Main SSH & Sessions sidebar layout and scroll container.

use super::ACTIVE_SESSIONS_TREE_MODE;
use super::SECTION_ACTIVE_SESSIONS;
use super::SECTION_SSH_CONFIG;
use super::SECTION_SSH_SAVED;
use super::SidebarPeerVisibility;
use super::SshSidebarRenderCtx;
use super::collect_sidebar_providers;
use super::default_ssh_provider_meta;
use super::dispatch_actions;
use super::hash_str_key;
use super::header::is_section_badge_homogeneous;
use super::header::render_collapsible_section_header;
use super::header::render_footer_text_action;
use super::header::render_quick_connect_row;
use super::host_row::render_empty_connections_state;
use super::host_row::render_empty_hosts_state;
use super::host_row::render_empty_provider_state;
use super::host_row::render_profile_row;
use super::host_row::render_zero_match_state;
use super::resolve_provider_label;
use super::sessions::render_active_session_row;
use super::sessions::render_plugin_tab_row;
use super::transport_fallback_icon;
use super::tree::ActiveSessionTreeRow;
use super::tree::flatten_active_sessions_tree;
use super::tree::is_active_session_legacy;
use super::tree::render_active_session_tree_row;
use crate::OVERLAY_NEW_CONNECTION_MENU;
use crate::OVERLAY_TYPE_FILTER_MENU;
use crate::folders::FlattenedFolderEntry;
use crate::folders::SshHostDragPayload;
use crate::folders::build_folder_tree;
use crate::folders::flatten_folder_tree;
use crate::folders::render_folder_header_row;
use crate::i18n::SshKey;
use crate::latency::LatencyUiSnapshot;
use crate::state::SidebarFilterCache;
use crate::state::SshInputFocus;
use crate::state::SshUiMessage;
use crate::state::SshUiState;
use crate::ui_plugin::ACTIONS;
use gpui_kit::AnyElement;
use gpui_kit::FontWeight;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::SharedString;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::div;
use pawsh_core::TabId;
use pawsh_plugin_api::ConnectionProviderMeta;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::QuickConnectEntry;
use pawsh_plugin_api::TabOrganizationProvider;
use pawsh_plugin_api::WorkspaceHub;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ssh::SshProfile;
use pawsh_ui::ActiveSessionSummary;
use pawsh_ui::HostActionSink;
use pawsh_ui::I18nUiExt;
use pawsh_ui::ICON_SM;
use pawsh_ui::IconName;
use pawsh_ui::TabSummary;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::Banner;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::ControlSize;
use pawsh_ui::components::DynamicList;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::IconSource;
use pawsh_ui::components::SearchInput;
use pawsh_ui::components::Tone;
use pawsh_ui::components::render_svg_icon;
use pawsh_ui::motion::MotionExt;
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::motion::TransitionPreset;
use pawsh_ui::ui_rem;
use std::collections::HashMap;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

struct NonSshProviderSection {
    meta: ConnectionProviderMeta,
    entries: Vec<QuickConnectEntry>,
    visible_in_filter: bool,
}

enum SshSidebarItem {
    SyncErrorBanner(String),
    ActiveSessionsHeader {
        count: usize,
        collapsed: bool,
        tree_mode: bool,
        has_groups: bool,
        all_groups_collapsed: bool,
        top_gap: bool,
    },
    ActiveSessionTree(ActiveSessionTreeRow),
    ActiveSessionFlat {
        session: ActiveSessionSummary,
        tab_summary: Option<TabSummary>,
        is_pinned: bool,
        has_unread: bool,
        is_legacy: bool,
    },
    PluginTabFlat {
        tab: TabSummary,
        is_pinned: bool,
        has_unread: bool,
    },
    SavedHostsHeader {
        count: usize,
        collapsed: bool,
        top_gap: bool,
    },
    FolderHeader {
        full_path: String,
        name: String,
        depth: usize,
        total_host_count: usize,
        is_collapsed: bool,
    },
    ProfileRow {
        profile: Arc<SshProfile>,
        is_imported: bool,
        sync_enabled: bool,
        grp: SharedString,
        indent_depth: usize,
        in_folder_tree: bool,
        root_drop_target: bool,
    },
    ImportedConfigHeader {
        count: usize,
        collapsed: bool,
        sync_enabled: bool,
        top_gap: bool,
    },
    ProviderHeader {
        section_id: String,
        title: SharedString,
        count: usize,
        collapsed: bool,
        section_key_hash: u64,
        refresh_cmd: Option<pawsh_plugin_api::CommandId>,
        create_cmd: Option<pawsh_plugin_api::CommandId>,
        top_gap: bool,
    },
    QuickConnectRow {
        entry: QuickConnectEntry,
        meta: Rc<ConnectionProviderMeta>,
        section_title: SharedString,
        section_short_name: SharedString,
        section_is_homogeneous: bool,
    },
}

/// Renders the collapsible translucent multi-protocol Connections & Sessions sidebar body inside
/// `DrawerContainer` using pre-computed [`SidebarFilterCache`] indices, `Arc<SshProfile>` handles,
/// and dynamically discovered [`QuickConnectProvider`] connection types.
#[allow(
    clippy::too_many_arguments,
    reason = "SSH sidebar renderer takes width, saved/imported profiles, filter cache, UI state, sync status, view, and sink"
)]
pub fn render_ssh_sidebar(
    _width: f32,
    saved_profiles: &[Arc<SshProfile>],
    imported_profiles: &[Arc<SshProfile>],
    cache: &SidebarFilterCache,
    ui_state: &SshUiState,
    latency_snapshot: &LatencyUiSnapshot,
    sync_enabled: bool,
    sync_error: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = view.theme;
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let query = ui_state.sidebar_filter.trim();
    let query_lower = if query.is_empty() {
        String::new()
    } else {
        query.to_ascii_lowercase()
    };
    let search_focused = ui_state.focused_input == Some(SshInputFocus::SidebarFilter);
    let menu_open = view
        .active_popover
        .is_some_and(|id| id.as_str() == OVERLAY_NEW_CONNECTION_MENU);
    let filter_menu_open = view
        .active_popover
        .is_some_and(|id| id.as_str() == OVERLAY_TYPE_FILTER_MENU);

    // Collect enabled connection providers dynamically (SSH, Telnet/TCP, Serial, Mosh, Containers, Mux, External)
    let sorted_providers = collect_sidebar_providers(view);
    let mut ssh_meta = default_ssh_provider_meta();
    let mut non_ssh_sections: Vec<NonSshProviderSection> = Vec::new();
    for (provider, meta) in sorted_providers {
        if meta.provider_id == SSH_TRANSPORT_ID {
            ssh_meta = meta;
            continue;
        }
        let entries = provider.search_entries(query);
        let visible_in_filter = meta.show_when_empty_in_filter
            || !entries.is_empty()
            || (!query.is_empty() && !provider.search_entries("").is_empty());
        non_ssh_sections.push(NonSshProviderSection {
            meta,
            entries,
            visible_in_filter,
        });
    }

    // Build ordered filter chip list (SSH + visible non-SSH providers sorted by priority)
    let mut filter_providers: Vec<&ConnectionProviderMeta> =
        Vec::with_capacity(1 + non_ssh_sections.len());
    filter_providers.push(&ssh_meta);
    for section in &non_ssh_sections {
        if section.visible_in_filter {
            filter_providers.push(&section.meta);
        }
    }
    filter_providers.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    let has_multiple_types = filter_providers.len() > 1;

    // Resiliently clear stale filter if the filtered plugin was disabled live
    let effective_filter = ui_state
        .sidebar_type_filter
        .as_deref()
        .filter(|fid| filter_providers.iter().any(|meta| meta.provider_id == *fid));
    let active_filter_meta = effective_filter.and_then(|fid| {
        filter_providers
            .iter()
            .copied()
            .find(|meta| meta.provider_id == fid)
    });

    // Filter active sessions & plugin view tabs only when left-list display is enabled
    let show_active_sessions = view.active_sessions_display.shows_left_list();
    let filtered_sessions: Vec<&ActiveSessionSummary> = if show_active_sessions {
        view.all_sessions
            .iter()
            .filter(|s| {
                let matches_query = query_lower.is_empty()
                    || s.title.to_ascii_lowercase().contains(&query_lower)
                    || s.subtitle.to_ascii_lowercase().contains(&query_lower)
                    || s.transport_id.to_ascii_lowercase().contains(&query_lower);
                let matches_type = active_filter_meta.is_none_or(|meta| {
                    meta.transport_schemes
                        .iter()
                        .any(|scheme| scheme.eq_ignore_ascii_case(&s.transport_id))
                });
                matches_query && matches_type
            })
            .collect()
    } else {
        Vec::new()
    };
    let filtered_plugin_tabs: Vec<&TabSummary> = if show_active_sessions {
        view.tabs
            .iter()
            .filter(|t| {
                if !t.is_plugin_view {
                    return false;
                }
                let matches_query = query_lower.is_empty()
                    || t.title.to_ascii_lowercase().contains(&query_lower)
                    || t.transport_id.to_ascii_lowercase().contains(&query_lower);
                let matches_type = active_filter_meta.is_none();
                matches_query && matches_type
            })
            .collect()
    } else {
        Vec::new()
    };
    let total_active_count = filtered_sessions.len() + filtered_plugin_tabs.len();

    let show_ssh = effective_filter.is_none() || effective_filter == Some(SSH_TRANSPORT_ID);
    let saved_indices = if show_ssh { cache.saved_indices() } else { &[] };
    let imported_indices = if show_ssh {
        cache.imported_indices()
    } else {
        &[]
    };

    // Top bar: wide SearchInput + compact Filter popover button (multi-protocol) + quiet `+` button
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let add_sink = Rc::clone(sink);
    let (filter_anchor, filter_cursor) = ui_state.input_selection(SshInputFocus::SidebarFilter);
    let search_placeholder = if has_multiple_types {
        view.msg(SshKey::SidebarFilterConnectionsPlaceholder)
    } else {
        view.msg(SshKey::SidebarFilterPlaceholder)
    };

    let search_input = SearchInput::new(
        "ssh-sidebar-search-input",
        ui_state.sidebar_filter.clone(),
        IconName::Search,
        ct,
    )
    .selection(filter_anchor, filter_cursor)
    .placeholder(search_placeholder)
    .clear_icon(IconName::Close)
    .clear_tooltip(view.msg(SshKey::TooltipClear))
    .focused(search_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            ACTIONS.message(SshUiMessage::FocusInput(Some(SshInputFocus::SidebarFilter))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            ACTIONS.message(SshUiMessage::SetInputSelection {
                focus: SshInputFocus::SidebarFilter,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        cx.stop_propagation();
        clear_sink(
            ACTIONS.message(SshUiMessage::UpdateSidebarFilter(String::new())),
            window,
            cx,
        );
    });

    let filter_btn = has_multiple_types.then(|| {
        let filter_sink = Rc::clone(sink);
        let filter_tip = active_filter_meta.map_or_else(
            || view.msg(SshKey::TooltipFilterConnections),
            |meta| {
                let name = resolve_provider_label(view, &meta.short_name);
                view.fmt(SshKey::tooltip_filter_active(name.as_ref()))
            },
        );
        div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("ssh-sidebar-type-filter", IconName::Filter, ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon_size(ICON_SM)
                    .active(effective_filter.is_some() || filter_menu_open)
                    .tooltip(filter_tip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        filter_sink(
                            ACTIONS.message(SshUiMessage::ToggleTypeFilterMenu),
                            window,
                            cx,
                        );
                    }),
            )
    });

    let add_btn = div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            IconButton::new("ssh-sidebar-add-host", IconName::Plus, ct)
                .variant(if menu_open {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Subtle
                })
                .size(ControlSize::Sm)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipNewConnection))
                .motion(motion)
                .on_click(move |window, cx| {
                    add_sink(
                        ACTIONS.message(SshUiMessage::ToggleNewConnectionMenu),
                        window,
                        cx,
                    );
                }),
        );

    let mut top_bar = div()
        .h(ui_rem(density.sidebar_header_h))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(8.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(div().flex_1().min_w(ui_rem(0.0)).child(search_input));
    if let Some(btn) = filter_btn {
        top_bar = top_bar.child(btn);
    }
    top_bar = top_bar.child(add_btn);

    // Slim active-filter context bar shown ONLY when a specific protocol filter is active
    let active_filter_strip = active_filter_meta.map(|meta| {
        let clear_filter_sink = Rc::clone(sink);
        let label = resolve_provider_label(view, &meta.display_name);
        let icon: IconSource = meta.icon_path.as_ref().map_or_else(
            || transport_fallback_icon(&meta.provider_id).into(),
            |p| IconSource::new(p.clone()),
        );
        div()
            .id("ssh-sidebar-active-filter-strip")
            .h(ui_rem(28.0))
            .w_full()
            .flex_shrink_0()
            .px(ui_rem(10.0))
            .bg(ct
                .accent_subtle
                .alpha(if ct.is_light { 0.52 } else { 0.42 }))
            .border_b_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(render_svg_icon(icon, 12.0, theme.accent))
                    .child(
                        div()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            )
            .child(
                IconButton::new("ssh-sidebar-clear-type-filter", IconName::Close, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(11.0)
                    .tooltip(view.msg(SshKey::SidebarFilterClear))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        clear_filter_sink(
                            ACTIONS.message(SshUiMessage::SetSidebarTypeFilter(None)),
                            window,
                            cx,
                        );
                    }),
            )
    });

    // Flatten scrollable body into virtualized `DynamicList` items so large SSH host lists
    // (1k+ saved / `~/.ssh/config` profiles) only build GPUI elements for visible viewport rows.
    let mut items: Vec<SshSidebarItem> = Vec::new();
    let mut layout_hasher = std::collections::hash_map::DefaultHasher::new();
    density.sidebar_row_py.to_bits().hash(&mut layout_hasher);

    let tab_org_provider = view
        .services
        .get::<Arc<dyn TabOrganizationProvider>>()
        .map(|outer| Arc::clone(&*outer));
    let org_snapshot = tab_org_provider.as_ref().map(|p| p.snapshot());
    let drag_indicator = tab_org_provider.as_ref().and_then(|p| p.drag_indicator());

    // Optional dismissible SSH config sync error banner
    if show_ssh && let Some(err) = sync_error {
        0u8.hash(&mut layout_hasher);
        items.push(SshSidebarItem::SyncErrorBanner(err.to_string()));
    }

    // 1. Active Sessions section (shown only when `active_sessions_display` includes left list;
    // supports Flat / Grouped Tree view, drag-and-drop, and full right-click menus via `pawsh.tabs`)
    if show_active_sessions && total_active_count > 0 {
        let tree_mode =
            tab_org_provider.is_some() && ACTIVE_SESSIONS_TREE_MODE.load(Ordering::Relaxed);
        let collapsed = query.is_empty()
            && ui_state
                .collapsed_sections
                .contains(SECTION_ACTIVE_SESSIONS);
        let (has_groups, all_groups_collapsed) =
            org_snapshot.as_ref().map_or((false, false), |org| {
                (
                    !org.groups.is_empty(),
                    !org.groups.is_empty() && org.groups.iter().all(|g| g.collapsed),
                )
            });
        let top_gap = !items.is_empty();
        (1u8, collapsed, tree_mode, total_active_count).hash(&mut layout_hasher);
        items.push(SshSidebarItem::ActiveSessionsHeader {
            count: total_active_count,
            collapsed,
            tree_mode,
            has_groups,
            all_groups_collapsed,
            top_gap,
        });

        let tabs_by_id: HashMap<TabId, &TabSummary> = view.tabs.iter().map(|t| (t.id, t)).collect();
        if !collapsed {
            if let (Some(_provider), Some(org)) = (
                tab_org_provider.as_ref().filter(|_| tree_mode),
                &org_snapshot,
            ) {
                let tree_rows = flatten_active_sessions_tree(
                    &filtered_sessions,
                    &filtered_plugin_tabs,
                    &tabs_by_id,
                    &ui_state.legacy_sessions,
                    org,
                    view,
                );
                for row in tree_rows {
                    match &row {
                        ActiveSessionTreeRow::PinnedHeader(_) => 2u8.hash(&mut layout_hasher),
                        ActiveSessionTreeRow::GroupHeader { group, .. } => {
                            (3u8, group.id, group.collapsed).hash(&mut layout_hasher);
                        }
                        ActiveSessionTreeRow::TabBranch { tab_id, items, .. } => {
                            (4u8, tab_id.as_u64(), items.len()).hash(&mut layout_hasher);
                        }
                    }
                    items.push(SshSidebarItem::ActiveSessionTree(row));
                }
            } else {
                let pinned_set: HashSet<TabId> = org_snapshot
                    .as_ref()
                    .map_or_default(|org| org.pinned_tabs.iter().copied().collect());
                let unread_tabs: HashSet<TabId> = org_snapshot
                    .as_ref()
                    .map_or_default(|org| org.unread_tabs.iter().copied().collect());
                let unread_sessions: HashSet<_> = org_snapshot
                    .as_ref()
                    .map_or_default(|org| org.unread_sessions.iter().copied().collect());

                for session in &filtered_sessions {
                    let tab_summary = tabs_by_id.get(&session.tab_id).copied().cloned();
                    let is_pinned = pinned_set.contains(&session.tab_id);
                    let has_unread = unread_tabs.contains(&session.tab_id)
                        || unread_sessions.contains(&session.session_id);
                    let is_legacy = is_active_session_legacy(
                        session.session_id,
                        &ui_state.legacy_sessions,
                        view,
                    );
                    (5u8, session.pane_id.as_u64()).hash(&mut layout_hasher);
                    items.push(SshSidebarItem::ActiveSessionFlat {
                        session: (*session).clone(),
                        tab_summary,
                        is_pinned,
                        has_unread,
                        is_legacy,
                    });
                }
                for &ptab in &filtered_plugin_tabs {
                    let is_pinned = pinned_set.contains(&ptab.id);
                    let has_unread = unread_tabs.contains(&ptab.id);
                    (6u8, ptab.id.as_u64()).hash(&mut layout_hasher);
                    items.push(SshSidebarItem::PluginTabFlat {
                        tab: ptab.clone(),
                        is_pinned,
                        has_unread,
                    });
                }
            }
        }
    }

    // 2. Saved SSH Hosts section (O(1) cached indices + Arc<SshProfile>, zero SshProfile clones!)
    if show_ssh && !saved_indices.is_empty() {
        let collapsed = query.is_empty() && ui_state.collapsed_sections.contains(SECTION_SSH_SAVED);
        let top_gap = !items.is_empty();
        (7u8, collapsed, saved_indices.len()).hash(&mut layout_hasher);
        items.push(SshSidebarItem::SavedHostsHeader {
            count: saved_indices.len(),
            collapsed,
            top_gap,
        });

        if !collapsed {
            let folder_tree = build_folder_tree(saved_profiles, saved_indices);
            let in_folder_tree = folder_tree.has_folders();
            let flat =
                flatten_folder_tree(&folder_tree, &ui_state.collapsed_folders, !query.is_empty());
            (8u8, in_folder_tree, flat.len()).hash(&mut layout_hasher);
            for entry in flat {
                match entry {
                    FlattenedFolderEntry::FolderHeader {
                        full_path,
                        name,
                        depth,
                        total_host_count,
                        is_collapsed,
                    } => {
                        items.push(SshSidebarItem::FolderHeader {
                            full_path,
                            name,
                            depth,
                            total_host_count,
                            is_collapsed,
                        });
                    }
                    FlattenedFolderEntry::Host {
                        cache_pos,
                        profile_idx,
                        depth,
                        in_root,
                    } => {
                        if let Some(profile) = saved_profiles.get(profile_idx) {
                            items.push(SshSidebarItem::ProfileRow {
                                profile: Arc::clone(profile),
                                is_imported: false,
                                sync_enabled,
                                grp: cache.saved_group(cache_pos),
                                indent_depth: depth,
                                in_folder_tree,
                                root_drop_target: in_root && in_folder_tree,
                            });
                        }
                    }
                }
            }
        }
    }

    // 3. Imported (`~/.ssh/config`) section
    if show_ssh
        && (!imported_indices.is_empty() || (query.is_empty() && !imported_profiles.is_empty()))
    {
        let collapsed =
            query.is_empty() && ui_state.collapsed_sections.contains(SECTION_SSH_CONFIG);
        let top_gap = !items.is_empty();
        (9u8, collapsed, imported_indices.len()).hash(&mut layout_hasher);
        items.push(SshSidebarItem::ImportedConfigHeader {
            count: imported_indices.len(),
            collapsed,
            sync_enabled,
            top_gap,
        });
        if !collapsed {
            for (pos, &idx) in imported_indices.iter().enumerate() {
                if let Some(profile) = imported_profiles.get(idx) {
                    items.push(SshSidebarItem::ProfileRow {
                        profile: Arc::clone(profile),
                        is_imported: true,
                        sync_enabled,
                        grp: cache.imported_group(pos),
                        indent_depth: 0,
                        in_folder_tree: false,
                        root_drop_target: false,
                    });
                }
            }
        }
    }

    // 4. Other Enabled Connection Types (Telnet/Raw TCP, Serial Ports, Mosh, Containers, Mux, External)
    let mut visible_non_ssh_entry_count: usize = 0;
    let mut empty_provider_fallback: Option<(&ConnectionProviderMeta, SharedString)> = None;
    for section in &non_ssh_sections {
        if let Some(fid) = effective_filter
            && section.meta.provider_id != fid
        {
            continue;
        }
        let explicitly_selected = effective_filter == Some(section.meta.provider_id.as_str());
        if section.entries.is_empty() && !(explicitly_selected && query.is_empty()) {
            continue;
        }
        visible_non_ssh_entry_count =
            visible_non_ssh_entry_count.saturating_add(section.entries.len());

        let section_id = format!("provider:{}", section.meta.provider_id);
        let collapsed = !explicitly_selected
            && query.is_empty()
            && ui_state.collapsed_sections.contains(&section_id);
        let title = resolve_provider_label(view, &section.meta.display_name);
        let short_name = resolve_provider_label(view, &section.meta.short_name);
        let section_key_hash = hash_str_key(&section.meta.provider_id);
        let section_is_homogeneous = is_section_badge_homogeneous(&section.entries);
        let top_gap = !items.is_empty();
        (10u8, section_key_hash, collapsed, section.entries.len()).hash(&mut layout_hasher);

        items.push(SshSidebarItem::ProviderHeader {
            section_id,
            title: title.clone(),
            count: section.entries.len(),
            collapsed,
            section_key_hash,
            refresh_cmd: section.meta.refresh_command.clone(),
            create_cmd: section.meta.primary_create_command.clone(),
            top_gap,
        });

        if !collapsed {
            if section.entries.is_empty() {
                empty_provider_fallback = Some((&section.meta, title));
            } else {
                let meta_rc = Rc::new(section.meta.clone());
                for entry in &section.entries {
                    items.push(SshSidebarItem::QuickConnectRow {
                        entry: entry.clone(),
                        meta: Rc::clone(&meta_rc),
                        section_title: title.clone(),
                        section_short_name: short_name.clone(),
                        section_is_homogeneous,
                    });
                }
            }
        }
    }

    // 5. Empty or Zero-Match State
    let no_ssh_profiles = saved_profiles.is_empty() && imported_profiles.is_empty();
    let no_matches = !query.is_empty()
        && total_active_count == 0
        && saved_indices.is_empty()
        && imported_indices.is_empty()
        && visible_non_ssh_entry_count == 0;

    let empty_state_el: Option<AnyElement> = if let Some((meta, title)) = empty_provider_fallback {
        Some(render_empty_provider_state(meta, &title, view, motion, sink).into_any_element())
    } else if no_matches {
        Some(
            render_zero_match_state(query, effective_filter, view, motion, sink)
                .motion_enter("ssh-sidebar-zero-match", &motion, TransitionPreset::Fade)
                .into_any_element(),
        )
    } else if query.is_empty() {
        if effective_filter == Some(SSH_TRANSPORT_ID) && no_ssh_profiles {
            Some(
                render_empty_hosts_state(view, motion, sink)
                    .motion_enter("ssh-sidebar-empty-hosts", &motion, TransitionPreset::Fade)
                    .into_any_element(),
            )
        } else if effective_filter.is_none() && no_ssh_profiles && visible_non_ssh_entry_count == 0
        {
            let empty_el = if has_multiple_types {
                render_empty_connections_state(view, motion, sink)
            } else {
                render_empty_hosts_state(view, motion, sink)
            };
            Some(
                empty_el
                    .motion_enter("ssh-sidebar-empty-hosts", &motion, TransitionPreset::Fade)
                    .into_any_element(),
            )
        } else {
            None
        }
    } else {
        None
    };

    let peers = SidebarPeerVisibility::from_view(view);
    let render_ctx = Rc::new(SshSidebarRenderCtx {
        theme: Arc::clone(view.theme),
        i18n: Arc::clone(view.i18n),
        window_id: view.window_id,
        active_tab: view.active_tab,
        sidebar_row_py: density.sidebar_row_py,
        peers,
        preview_hub: view
            .services
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|outer| Arc::clone(&*outer)),
        tab_org_provider: tab_org_provider.clone(),
        drag_indicator,
        latency_snapshot: latency_snapshot.clone(),
        motion,
        sink: Rc::clone(sink),
    });

    let body_el: AnyElement = if let Some(empty_el) = empty_state_el {
        // When showing an empty / zero-match / empty-provider view, there are at most a couple of
        // header rows (e.g. sync error + provider header) followed by the fade-animated EmptyState.
        let mut scroll = div()
            .id("ssh-sidebar-scroll")
            .flex_1()
            .min_h(ui_rem(0.0))
            .w_full()
            .overflow_y_scroll()
            .py(ui_rem(8.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0));
        for item in &items {
            scroll = scroll.child(render_ssh_sidebar_item(item, &render_ctx));
        }
        scroll.child(empty_el).smooth_scroll().into_any_element()
    } else {
        let layout_key = layout_hasher.finish();
        let item_count = items.len();
        let items_rc = Rc::new(items);
        let list = DynamicList::new("ssh-sidebar-scroll", item_count, move |idx, _, _| {
            let Some(item) = items_rc.get(idx) else {
                return div().into_any_element();
            };
            render_ssh_sidebar_item(item, &render_ctx)
        })
        .estimated_item_height(ui_rem(40.0))
        .layout_key(layout_key)
        .flex_1()
        .min_h(ui_rem(0.0))
        .w_full()
        .py(ui_rem(8.0));

        if let Some(ref provider) = tab_org_provider
            && drag_indicator.is_some()
        {
            let clear_up_provider = Arc::clone(provider);
            let clear_up_sink = Rc::clone(sink);
            let clear_out_provider = Arc::clone(provider);
            let clear_out_sink = Rc::clone(sink);
            div()
                .flex_1()
                .min_h(ui_rem(0.0))
                .w_full()
                .flex()
                .flex_col()
                .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                    if !cx.has_active_drag() {
                        dispatch_actions(
                            clear_up_provider.set_drag_indicator(None),
                            &clear_up_sink,
                            window,
                            cx,
                        );
                    }
                })
                .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
                    if !cx.has_active_drag() {
                        dispatch_actions(
                            clear_out_provider.set_drag_indicator(None),
                            &clear_out_sink,
                            window,
                            cx,
                        );
                    }
                })
                .child(list)
                .into_any_element()
        } else {
            list.into_any_element()
        }
    };

    // Quiet borderless utility footer: peer SFTP / Tunnels links (only when enabled) on left,
    // SSH-owned Key Manager & Import Hosts on right.
    let sftp_footer_sink = Rc::clone(sink);
    let tunnels_footer_sink = Rc::clone(sink);
    let keymgr_footer_sink = Rc::clone(sink);
    let import_footer_sink = Rc::clone(sink);
    let active_ssh_id = view
        .active_session
        .filter(|s| s.target.transport_id == SSH_TRANSPORT_ID)
        .map(|s| s.id);
    let active_ssh_label = view
        .active_session
        .filter(|s| s.target.transport_id == SSH_TRANSPORT_ID)
        .map_or_else(|| "SFTP".to_string(), |s| s.target.display_label());

    let mut footer_bar = div()
        .h(ui_rem(34.0))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(6.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0));

    if peers.has_footer_peer_actions() {
        let mut left_actions = div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0));
        if peers.show_sftp {
            left_actions = left_actions.child(render_footer_text_action(
                "ssh-sidebar-open-sftp",
                IconName::FolderSync,
                view.msg(SshKey::SidebarQuickSftp),
                view.msg(SshKey::TooltipOpenSftp),
                ct,
                motion,
                move |window, cx| {
                    sftp_footer_sink(
                        ACTIONS.message(SshUiMessage::OpenSftpForSession {
                            session_id: active_ssh_id,
                            title: format!("SFTP · {active_ssh_label}"),
                        }),
                        window,
                        cx,
                    );
                },
            ));
        }
        if peers.show_tunnels {
            left_actions = left_actions.child(render_footer_text_action(
                "ssh-sidebar-open-tunnels",
                IconName::Route,
                view.msg(SshKey::SidebarQuickTunnels),
                view.msg(SshKey::TooltipOpenTunnels),
                ct,
                motion,
                move |window, cx| {
                    tunnels_footer_sink(
                        ACTIONS.message(SshUiMessage::OpenTunnelsView {
                            session_id: active_ssh_id,
                        }),
                        window,
                        cx,
                    );
                },
            ));
        }
        footer_bar = footer_bar.justify_between().child(left_actions);
    } else {
        footer_bar = footer_bar.justify_end();
    }

    let footer_bar = footer_bar.child(
        div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
            .child(
                IconButton::new("ssh-sidebar-key-manager", IconName::Key, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(24.0)
                    .icon_size(13.5)
                    .tooltip(view.msg(SshKey::TooltipKeyManager))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        keymgr_footer_sink(
                            ACTIONS.message(SshUiMessage::OpenKeyManager),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                IconButton::new("ssh-sidebar-import-hosts", IconName::FileInput, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(24.0)
                    .icon_size(13.5)
                    .tooltip(view.msg(SshKey::TooltipImportHosts))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        import_footer_sink(
                            ACTIONS.message(SshUiMessage::OpenHostImporter),
                            window,
                            cx,
                        );
                    }),
            ),
    );

    let mut root = div()
        .id("pawsh-ssh-sidebar")
        .w_full()
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(top_bar);
    if let Some(strip) = active_filter_strip {
        root = root.child(strip);
    }
    root.child(body_el).child(footer_bar)
}

fn render_ssh_sidebar_item(item: &SshSidebarItem, ctx: &SshSidebarRenderCtx) -> AnyElement {
    let theme = ctx.theme.as_ref();
    let ct = &theme.components;
    let i18n = ctx.i18n.as_ref();
    let motion = ctx.motion;
    let sink = &ctx.sink;

    match item {
        SshSidebarItem::SyncErrorBanner(err) => {
            let dismiss_sink = Rc::clone(sink);
            let msg = I18nUiExt::fmt(i18n, SshKey::sync_error_prefix(err));
            div()
                .w_full()
                .px(ui_rem(8.0))
                .pb(ui_rem(10.0))
                .child(
                    Banner::new("ssh-sidebar-sync-error", msg, ct)
                        .tone(Tone::Danger)
                        .motion(motion)
                        .dismiss(IconName::Close, move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissSshSyncError),
                                window,
                                cx,
                            );
                        }),
                )
                .into_any_element()
        }
        SshSidebarItem::ActiveSessionsHeader {
            count,
            collapsed,
            tree_mode,
            has_groups,
            all_groups_collapsed,
            top_gap,
        } => {
            let mut trailing_controls = Vec::new();
            if let Some(ref provider) = ctx.tab_org_provider {
                if *tree_mode && *has_groups {
                    let all_collapsed = *all_groups_collapsed;
                    let col_provider = Arc::clone(provider);
                    let col_sink = Rc::clone(sink);
                    let col_btn = IconButton::new(
                        "ssh-sidebar-sessions-collapse-groups",
                        if all_collapsed {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronUp
                        },
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.5)
                    .tooltip(if all_collapsed {
                        I18nUiExt::tr(i18n, "tabs.sidebar.expand_all")
                    } else {
                        I18nUiExt::tr(i18n, "tabs.sidebar.collapse_all")
                    })
                    .motion(motion)
                    .on_click(move |window, cx| {
                        dispatch_actions(
                            col_provider.set_all_groups_collapsed(!all_collapsed),
                            &col_sink,
                            window,
                            cx,
                        );
                    });
                    trailing_controls.push(col_btn.into_any_element());
                }

                let grp_provider = Arc::clone(provider);
                let grp_sink = Rc::clone(sink);
                let active_tab_id = ctx.active_tab;
                let grp_btn =
                    IconButton::new("ssh-sidebar-sessions-new-group", IconName::FolderPlus, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(12.5)
                        .tooltip(I18nUiExt::tr(i18n, "tabs.sidebar.new_group"))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            ACTIVE_SESSIONS_TREE_MODE.store(true, Ordering::Relaxed);
                            dispatch_actions(
                                grp_provider.create_group_for_tab(active_tab_id),
                                &grp_sink,
                                window,
                                cx,
                            );
                        });
                trailing_controls.push(grp_btn.into_any_element());

                let toggle_sink = Rc::clone(sink);
                let tooltip = if *tree_mode {
                    I18nUiExt::tr(i18n, "tabs.sidebar.view_flat")
                } else {
                    I18nUiExt::tr(i18n, "tabs.sidebar.view_tree")
                };
                let tree_btn =
                    IconButton::new("ssh-sidebar-sessions-tree-toggle", IconName::ListTree, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(12.5)
                        .active(*tree_mode)
                        .tooltip(tooltip)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            ACTIVE_SESSIONS_TREE_MODE.fetch_xor(true, Ordering::Relaxed);
                            toggle_sink(HostAction::NotifyPluginUi, window, cx);
                        });
                trailing_controls.push(tree_btn.into_any_element());
            }

            let new_tab_sink = Rc::clone(sink);
            let new_tab_btn = IconButton::new("ssh-sidebar-sessions-new-tab", IconName::Plus, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.5)
                .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipNewLocalTab))
                .motion(motion)
                .on_click(move |window, cx| {
                    new_tab_sink(HostAction::OpenLocalTab, window, cx);
                });
            trailing_controls.push(new_tab_btn.into_any_element());

            let header = render_collapsible_section_header(
                "ssh-sec-active",
                SECTION_ACTIVE_SESSIONS,
                I18nUiExt::msg(i18n, SshKey::SidebarActiveSessions),
                *count,
                *collapsed,
                None,
                trailing_controls,
                theme,
                motion,
                sink,
            );
            let mut wrap = div().w_full().pb(ui_rem(1.5));
            if *top_gap {
                wrap = wrap.pt(ui_rem(10.0));
            }
            wrap.child(header).into_any_element()
        }
        SshSidebarItem::ActiveSessionTree(row) => render_active_session_tree_row(row, ctx),
        SshSidebarItem::ActiveSessionFlat {
            session,
            tab_summary,
            is_pinned,
            has_unread,
            is_legacy,
        } => div()
            .w_full()
            .pb(ui_rem(1.5))
            .child(render_active_session_row(
                session,
                tab_summary.as_ref(),
                *is_pinned,
                false,
                *has_unread,
                *is_legacy,
                false,
                ctx,
            ))
            .into_any_element(),
        SshSidebarItem::PluginTabFlat {
            tab,
            is_pinned,
            has_unread,
        } => div()
            .w_full()
            .pb(ui_rem(1.5))
            .child(render_plugin_tab_row(
                tab,
                *is_pinned,
                *has_unread,
                false,
                ctx,
            ))
            .into_any_element(),
        SshSidebarItem::SavedHostsHeader {
            count,
            collapsed,
            top_gap,
        } => {
            let new_ssh_sink = Rc::clone(sink);
            let add_ssh_btn = IconButton::new("ssh-sidebar-sec-add-ssh", IconName::Plus, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.5)
                .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipAddHost))
                .motion(motion)
                .on_click(move |window, cx| {
                    new_ssh_sink(ACTIONS.message(SshUiMessage::OpenNewHostModal), window, cx);
                });

            let header = render_collapsible_section_header(
                "ssh-sec-saved",
                SECTION_SSH_SAVED,
                I18nUiExt::msg(i18n, SshKey::SidebarSavedHosts),
                *count,
                *collapsed,
                None,
                vec![add_ssh_btn.into_any_element()],
                theme,
                motion,
                sink,
            );

            let root_drop_sink = Rc::clone(sink);
            let root_drop_accent = theme.accent;
            let root_drop_bg = ct.accent_subtle;
            let header_drop = div()
                .id("ssh-sec-saved-root-drop")
                .rounded(ui_rem(ct.radius_sm))
                .drag_over::<SshHostDragPayload>(move |style, _, _, _| {
                    style
                        .bg(root_drop_bg)
                        .border_1()
                        .border_color(root_drop_accent)
                })
                .on_drop::<SshHostDragPayload>(move |payload: &SshHostDragPayload, window, cx| {
                    if payload.current_folder.is_some() {
                        root_drop_sink(
                            ACTIONS.message(SshUiMessage::MoveProfileToFolder {
                                profile_id: payload.profile_id.clone(),
                                folder: None,
                            }),
                            window,
                            cx,
                        );
                    }
                })
                .child(header);

            let mut wrap = div().w_full().pb(ui_rem(1.5));
            if *top_gap {
                wrap = wrap.pt(ui_rem(10.0));
            }
            wrap.child(header_drop).into_any_element()
        }
        SshSidebarItem::FolderHeader {
            full_path,
            name,
            depth,
            total_host_count,
            is_collapsed,
        } => div()
            .w_full()
            .pb(ui_rem(1.5))
            .child(render_folder_header_row(
                full_path,
                name,
                *depth,
                *total_host_count,
                *is_collapsed,
                theme,
                motion,
                sink,
            ))
            .into_any_element(),
        SshSidebarItem::ProfileRow {
            profile,
            is_imported,
            sync_enabled,
            grp,
            indent_depth,
            in_folder_tree,
            root_drop_target,
        } => {
            let row = render_profile_row(
                profile,
                *is_imported,
                *sync_enabled,
                grp.clone(),
                *indent_depth,
                *in_folder_tree,
                ctx.latency_snapshot.for_profile(&profile.id),
                ctx,
            );
            if *root_drop_target {
                let drop_sink = Rc::clone(sink);
                let accent = theme.accent;
                let accent_bg = ct.accent_subtle;
                div()
                    .id(("ssh-saved-hosts-root-drop", profile.id.as_u64()))
                    .w_full()
                    .pb(ui_rem(1.5))
                    .rounded(ui_rem(ct.radius_sm))
                    .drag_over::<SshHostDragPayload>(move |style, _, _, _| {
                        style.bg(accent_bg).border_1().border_color(accent)
                    })
                    .on_drop::<SshHostDragPayload>(
                        move |payload: &SshHostDragPayload, window, cx| {
                            if payload.current_folder.is_some() {
                                drop_sink(
                                    ACTIONS.message(SshUiMessage::MoveProfileToFolder {
                                        profile_id: payload.profile_id.clone(),
                                        folder: None,
                                    }),
                                    window,
                                    cx,
                                );
                            }
                        },
                    )
                    .child(row)
                    .into_any_element()
            } else {
                div().w_full().pb(ui_rem(1.5)).child(row).into_any_element()
            }
        }
        SshSidebarItem::ImportedConfigHeader {
            count,
            collapsed,
            sync_enabled,
            top_gap,
        } => {
            let sync_flag = *sync_enabled;
            let reload_sink = Rc::clone(sink);
            let reload_tip = I18nUiExt::msg(
                i18n,
                if sync_flag {
                    SshKey::TooltipSyncConfig
                } else {
                    SshKey::TooltipReloadConfig
                },
            );
            let reload_btn = IconButton::new("ssh-sidebar-reload-config", IconName::RefreshCw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.5)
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
                    let msg = if sync_flag {
                        SshUiMessage::SyncSshConfigNow
                    } else {
                        SshUiMessage::ReloadSshConfig
                    };
                    reload_sink(ACTIONS.message(msg), window, cx);
                });

            let sync_badge = sync_flag.then(|| {
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent.alpha(0.82))
                    .whitespace_nowrap()
                    .child(I18nUiExt::msg(i18n, SshKey::SidebarSyncBadge))
                    .into_any_element()
            });

            let header = render_collapsible_section_header(
                "ssh-sec-config",
                SECTION_SSH_CONFIG,
                SharedString::new_static("~/.ssh/config"),
                *count,
                *collapsed,
                sync_badge,
                vec![reload_btn.into_any_element()],
                theme,
                motion,
                sink,
            );
            let mut wrap = div().w_full().pb(ui_rem(1.5));
            if *top_gap {
                wrap = wrap.pt(ui_rem(10.0));
            }
            wrap.child(header).into_any_element()
        }
        SshSidebarItem::ProviderHeader {
            section_id,
            title,
            count,
            collapsed,
            section_key_hash,
            refresh_cmd,
            create_cmd,
            top_gap,
        } => {
            let mut trailing_controls = Vec::new();
            if let Some(cmd) = refresh_cmd {
                let refresh_sink = Rc::clone(sink);
                let cmd = cmd.clone();
                trailing_controls.push(
                    IconButton::new(
                        ("conn-sec-refresh", *section_key_hash),
                        IconName::RefreshCw,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.5)
                    .tooltip(I18nUiExt::msg(i18n, SshKey::TooltipRefreshConnections))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        refresh_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    })
                    .into_any_element(),
                );
            }
            if let Some(cmd) = create_cmd {
                let create_sink = Rc::clone(sink);
                let cmd = cmd.clone();
                let tip = I18nUiExt::fmt(i18n, SshKey::tooltip_new_of_type(title.as_ref()));
                trailing_controls.push(
                    IconButton::new(("conn-sec-add", *section_key_hash), IconName::Plus, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(20.0)
                        .icon_size(12.5)
                        .tooltip(tip)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            create_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                        })
                        .into_any_element(),
                );
            }

            let header = render_collapsible_section_header(
                "conn-sec",
                section_id,
                title.clone(),
                *count,
                *collapsed,
                None,
                trailing_controls,
                theme,
                motion,
                sink,
            );
            let mut wrap = div().w_full().pb(ui_rem(1.5));
            if *top_gap {
                wrap = wrap.pt(ui_rem(10.0));
            }
            wrap.child(header).into_any_element()
        }
        SshSidebarItem::QuickConnectRow {
            entry,
            meta,
            section_title,
            section_short_name,
            section_is_homogeneous,
        } => div()
            .w_full()
            .pb(ui_rem(1.5))
            .child(render_quick_connect_row(
                entry,
                meta,
                section_title.as_ref(),
                section_short_name.as_ref(),
                *section_is_homogeneous,
                ctx,
            ))
            .into_any_element(),
    }
}
