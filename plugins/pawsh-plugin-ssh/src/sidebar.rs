//! Performance-optimized translucent SSH & Sessions sidebar (`264px` default).
//!
//! Performance invariants:
//! - Profiles are stored as `Arc<SshProfile>` (zero `SshProfile` clones per row).
//! - Filtered & sorted indices + row hover group names are cached in [`SidebarFilterCache`]
//!   and recomputed ONLY when filter text or profile list version changes (never per frame).
//! - Interactive controls use zero-allocation tuple `ElementId`s (`(&'static str, usize)`).

use crate::folders::{
    FolderTreeRenderCtx, SshHostDragPayload, SshHostDragPreview, build_folder_tree,
    normalize_optional_folder_path, render_saved_hosts_folder_tree,
};
use crate::i18n::SshKey;
use crate::latency::{
    LatencyBadgeVariant, LatencyUiSnapshot, SessionLatencySample, render_latency_badge,
};
use crate::quick_connect::{build_quick_connect_profile, parse_quick_connect_target};
use crate::session_banner::render_legacy_compat_badge;
use crate::state::{
    SidebarFilterCache, SshInputFocus, SshUiMessage, SshUiState, profile_sidebar_subtitle,
};
use crate::ui_plugin::ACTIONS;
use crate::{
    CMD_NEW_HOST, OVERLAY_NEW_CONNECTION_MENU, OVERLAY_TYPE_FILTER_MENU, PEER_SFTP_PLUGIN_ID,
    PEER_TUNNELS_PLUGIN_ID,
};
use gpui_kit::{
    AnyElement, AppContext, Context, DragMoveEvent, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div,
};
use pawsh_core::{CoreKey, LOCAL_TRANSPORT_ID, TabId};
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, HostAction, QuickConnectEntry,
    QuickConnectProvider, TabDragPayload, TabDragVisualMode, TabDropIndicator, TabGroupSnapshot,
    TabOrgSnapshot, TabOrganizationProvider, WorkspaceHub,
};
use pawsh_ssh::{EnvironmentPreset, SSH_TRANSPORT_ID, SshEnvironmentTag, SshProfile};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, ControlSize, Divider, EmptyState, Icon, IconButton,
    IconSource, ListRow, Popover, SearchInput, Tone, TooltipView, render_svg_icon,
};
use pawsh_ui::motion::{
    MotionExt, MotionPolicy, PopoverEdge, SmoothScrollExt, TransitionPreset, lerp_hsla,
    with_hover_motion,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ActiveSessionSummary, BASE_UI_REM_PX, HostActionSink, I18nUiExt, ICON_SM, IconName,
    ResolvedTheme, TabSummary, ViewportScaleMetrics, WorkspaceRenderView, hsla_relative_luminance,
    looks_like_i18n_key, render_icon, resolve_color_tag, rgb_to_hsla, status_dot_color,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Runtime toggle between Flat and Tree presentation for the Active Sessions section
/// whenever `pawsh.tabs` publishes [`TabOrganizationProvider`] in `ServiceRegistry`.
static ACTIVE_SESSIONS_TREE_MODE: AtomicBool = AtomicBool::new(true);

const SECTION_ACTIVE_SESSIONS: &str = "active_sessions";
const SECTION_SSH_SAVED: &str = "ssh_saved";
const SECTION_SSH_CONFIG: &str = "ssh_config";
const PEER_SPLIT_PANES_PLUGIN_ID: &str = "pawsh.split_panes";

/// Resolved visibility flags for peer-plugin UI triggers rendered inside the SSH sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SidebarPeerVisibility {
    pub show_sftp: bool,
    pub show_tunnels: bool,
    pub show_split: bool,
}

impl SidebarPeerVisibility {
    #[inline]
    #[must_use]
    pub(crate) fn from_view(view: &WorkspaceRenderView<'_>) -> Self {
        Self {
            show_sftp: view.is_plugin_active(PEER_SFTP_PLUGIN_ID),
            show_tunnels: view.is_plugin_active(PEER_TUNNELS_PLUGIN_ID),
            show_split: view.is_plugin_active(PEER_SPLIT_PANES_PLUGIN_ID),
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn has_footer_peer_actions(self) -> bool {
        self.show_sftp || self.show_tunnels
    }

    #[inline]
    #[must_use]
    pub(crate) const fn has_ssh_session_hover_actions(
        self,
        is_ssh: bool,
        allow_close: bool,
    ) -> bool {
        allow_close || (is_ssh && (self.show_sftp || self.show_tunnels))
    }
}

/// Floating translucent ghost preview shown while dragging an active session tab or tab group
/// inside the left sidebar.
struct SidebarTabDragPreview {
    label: SharedString,
    accent: Hsla,
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    is_group: bool,
    count: Option<usize>,
    workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    detach_label: SharedString,
    dock_label: SharedString,
}

impl Render for SidebarTabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut pill = div()
            .px(ui_rem(10.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(7.0))
            .bg(self.bg.alpha(0.92))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(7.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(self.accent),
            )
            .child(
                div()
                    .max_w(ui_rem(180.0))
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(if self.is_group {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

        if let Some(count) = self.count {
            pill = pill.child(
                div()
                    .px(ui_rem(4.5))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.22))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .child(count.to_string()),
            );
        }

        if let Some(badge_label) =
            self.workspace_hub
                .as_ref()
                .and_then(|hub| match hub.active_tab_drag_visual_mode() {
                    TabDragVisualMode::InWindow => None,
                    TabDragVisualMode::DetachNewWindow => Some(self.detach_label.clone()),
                    TabDragVisualMode::DockIntoWindow => Some(self.dock_label.clone()),
                })
        {
            pill = pill.child(
                div()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.26))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .child(badge_label),
            );
        }

        pill
    }
}

#[inline]
fn dispatch_actions(
    actions: Vec<HostAction>,
    sink: &HostActionSink,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    for action in actions {
        sink(action, window, cx);
    }
}

/// Computes the responsive effective sidebar width matching `render_sidebar` clamping rules.
pub(crate) fn compute_sidebar_width(stored_width: f32, metrics: ViewportScaleMetrics) -> f32 {
    if !metrics.has_valid_width() {
        return stored_width.clamp(180.0, 380.0);
    }
    let design_vw = metrics.design_width();
    if design_vw > 420.0 {
        metrics
            .clamp_drawer_width_rems(stored_width.clamp(180.0, 380.0), 0.42, 210.0)
            .0
            * BASE_UI_REM_PX
    } else {
        let max_w = (design_vw - 48.0).clamp(180.0, 380.0);
        stored_width.clamp(180.0_f32.min(max_w), max_w)
    }
}

/// Resolves an i18n key or literal label contributed by a connection provider.
fn resolve_provider_label(view: &WorkspaceRenderView<'_>, raw: &str) -> SharedString {
    if looks_like_i18n_key(raw) {
        I18nUiExt::tr_dyn(view, raw)
    } else {
        SharedString::new(raw)
    }
}

/// Collects all enabled connection-creation submenu actions from active [`QuickConnectProvider`]s,
/// sorted deterministically by `(priority, id)` and deduplicated by `id`.
pub fn collect_connection_create_actions(
    view: &WorkspaceRenderView<'_>,
) -> Vec<ConnectionCreateAction> {
    collect_connection_create_actions_from(view.quick_connect)
}

/// Slice-based helper collecting sorted, deduplicated [`ConnectionCreateAction`]s from `providers`.
pub fn collect_connection_create_actions_from(
    providers: &[Arc<dyn QuickConnectProvider>],
) -> Vec<ConnectionCreateAction> {
    let mut actions: Vec<ConnectionCreateAction> = providers
        .iter()
        .flat_map(|provider| provider.create_actions())
        .collect();

    if actions.is_empty() {
        actions.push(ConnectionCreateAction {
            id: CMD_NEW_HOST.to_string(),
            label: SshKey::MenuNewSsh.key().to_string(),
            description: Some(SshKey::MenuNewSshDesc.key().to_string()),
            icon_path: Some(IconName::Server.asset_path().to_string()),
            command_id: CommandId::new(CMD_NEW_HOST),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⇧H"
                } else {
                    "Ctrl+Shift+H"
                }
                .to_string(),
            ),
            priority: 10,
        });
    }

    actions.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
    let mut seen = HashSet::new();
    actions.retain(|action| seen.insert(action.id.clone()));
    actions
}

/// Collects all active [`QuickConnectProvider`]s together with their [`ConnectionProviderMeta`],
/// sorted deterministically by `(priority, provider_id)`.
pub fn collect_sidebar_providers<'a>(
    view: &WorkspaceRenderView<'a>,
) -> Vec<(&'a Arc<dyn QuickConnectProvider>, ConnectionProviderMeta)> {
    collect_sidebar_providers_from(view.quick_connect)
}

/// Slice-based helper collecting sorted `(provider, meta)` pairs from `providers`.
pub fn collect_sidebar_providers_from(
    providers: &[Arc<dyn QuickConnectProvider>],
) -> Vec<(&Arc<dyn QuickConnectProvider>, ConnectionProviderMeta)> {
    let mut sorted: Vec<_> = providers
        .iter()
        .map(|provider| (provider, provider.provider_meta()))
        .collect();
    sorted.sort_by(|(_, a), (_, b)| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    sorted
}

/// Resolves all ad-hoc direct connection targets for `query` across enabled providers matching
/// `type_filter`, giving explicit non-SSH protocols (`telnet://`, `tcp://`, `COM3`, `mosh://`,
/// `docker://`, `k8s://`, `tmux-cc://`, `mux://`) priority over generic SSH fallback parsing.
pub fn collect_direct_connect_entries(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
) -> Vec<QuickConnectEntry> {
    collect_direct_connect_entries_from(query, type_filter, view.quick_connect, |target| {
        I18nUiExt::fmt(view, SshKey::connect_to(target)).to_string()
    })
}

/// Slice-based helper resolving ad-hoc direct connection targets across `providers`.
pub fn collect_direct_connect_entries_from(
    query: &str,
    type_filter: Option<&str>,
    providers: &[Arc<dyn QuickConnectProvider>],
    format_ssh_fallback_title: impl FnOnce(&str) -> String,
) -> Vec<QuickConnectEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return Vec::new();
    }

    let sorted_providers = collect_sidebar_providers_from(providers);
    let mut non_ssh_entries = Vec::new();
    let mut ssh_provider_entry = None;

    for (provider, meta) in &sorted_providers {
        if let Some(filter_id) = type_filter
            && meta.provider_id != filter_id
        {
            continue;
        }
        if meta.provider_id == SSH_TRANSPORT_ID {
            ssh_provider_entry = provider.parse_direct_target(trimmed);
        } else if let Some(entry) = provider.parse_direct_target(trimmed) {
            non_ssh_entries.push(entry);
        }
    }

    if !non_ssh_entries.is_empty() {
        return non_ssh_entries;
    }

    if type_filter.is_none() || type_filter == Some(SSH_TRANSPORT_ID) {
        if let Some(entry) = ssh_provider_entry {
            return vec![entry];
        }
        if let Some(parsed) = parse_quick_connect_target(trimmed)
            && let Some(profile) = build_quick_connect_profile(&parsed)
        {
            let addr = profile.display_address();
            return vec![QuickConnectEntry {
                id: format!("ssh:direct:{addr}"),
                provider_id: SSH_TRANSPORT_ID.to_string(),
                title: format_ssh_fallback_title(parsed.as_str()),
                subtitle: addr,
                badge: Some("SSH".to_string()),
                icon_path: Some(IconName::Zap.asset_path().to_string()),
                color_tag: None,
                favorite: false,
                is_direct: true,
                target: profile.to_session_target(),
                edit_command: None,
                delete_command: None,
            }];
        }
    }

    Vec::new()
}

/// Resolves the highest-priority direct connection entry for pressing `Enter` in the sidebar filter.
pub fn resolve_direct_connect_entry(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
) -> Option<QuickConnectEntry> {
    collect_direct_connect_entries(query, type_filter, view)
        .into_iter()
        .next()
}

fn default_ssh_provider_meta() -> ConnectionProviderMeta {
    ConnectionProviderMeta {
        provider_id: SSH_TRANSPORT_ID.to_string(),
        display_name: SshKey::SidebarSshSectionTitle.key().to_string(),
        short_name: SshKey::SidebarTypeSsh.key().to_string(),
        icon_path: Some(IconName::Server.asset_path().to_string()),
        transport_schemes: vec![SSH_TRANSPORT_ID.to_string()],
        primary_create_command: Some(CommandId::new(CMD_NEW_HOST)),
        refresh_command: None,
        priority: 10,
        show_when_empty_in_filter: true,
    }
}

fn transport_fallback_icon(transport_id: &str) -> IconName {
    IconName::for_transport(transport_id)
}

fn transport_badge_label(transport_id: &str) -> Option<SharedString> {
    match transport_id {
        LOCAL_TRANSPORT_ID | "" => None,
        "ssh" => Some(SharedString::new_static("SSH")),
        "telnet" => Some(SharedString::new_static("Telnet")),
        "tcp" => Some(SharedString::new_static("TCP")),
        "serial" => Some(SharedString::new_static("Serial")),
        "mosh" => Some(SharedString::new_static("Mosh")),
        "docker" => Some(SharedString::new_static("Docker")),
        "podman" => Some(SharedString::new_static("Podman")),
        "k8s" => Some(SharedString::new_static("K8s")),
        "tmux-cc" => Some(SharedString::new_static("tmux")),
        "mux" => Some(SharedString::new_static("Mux")),
        other => Some(SharedString::from(other.to_ascii_uppercase())),
    }
}

fn hash_str_key(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in s.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

struct SidebarPopoverGeometry {
    left: gpui_kit::Pixels,
    top: gpui_kit::Rems,
    width_design: f32,
    list_max_h: gpui_kit::Rems,
}

fn compute_sidebar_popover_geometry(
    sidebar_width: f32,
    preferred_w: f32,
    max_h: f32,
    view: &WorkspaceRenderView<'_>,
) -> SidebarPopoverGeometry {
    let metrics = view.viewport_metrics();
    let titlebar_h = view.chrome_layout.titlebar_height();
    let bottom_h = view.chrome_layout.status_bar_height();
    let header_h = view.density().sidebar_header_h;
    let top_design = titlebar_h + header_h + 2.0;

    let width_rems = metrics.clamp_width_rems(preferred_w, 180.0, preferred_w, 16.0);
    let width_design = width_rems.0 * BASE_UI_REM_PX;
    let anchor_x_design = (sidebar_width - width_design - 8.0).max(8.0);
    let rect = metrics.clamp_anchored_rect(
        gpui_kit::point(
            metrics.scale.to_px(anchor_x_design),
            metrics.scale.to_px(top_design),
        ),
        gpui_kit::size(width_design, 140.0),
        titlebar_h,
        bottom_h,
        8.0,
    );
    let max_h_rems = metrics.clamp_height_rems(max_h, 140.0, max_h, top_design + bottom_h, 8.0);
    let list_max_h_design = (max_h_rems.0 * BASE_UI_REM_PX - 44.0).max(96.0);

    SidebarPopoverGeometry {
        left: rect.left,
        top: ui_rem(top_design),
        width_design: rect.width_design(),
        list_max_h: ui_rem(list_max_h_design),
    }
}

/// Renders the dynamic multi-protocol "New Connection" submenu popover anchored below the
/// sidebar's `+ ▾` button (`OVERLAY_NEW_CONNECTION_MENU`).
pub fn render_new_connection_menu_popover(
    sidebar_width: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let geom = compute_sidebar_popover_geometry(sidebar_width, 252.0, 420.0, view);

    let close_sink = Rc::clone(sink);
    let header = div()
        .w_full()
        .px(ui_rem(4.0))
        .py(ui_rem(2.0))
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
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Plus, 13.0, theme.accent))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(view.msg(SshKey::MenuNewConnectionTitle)),
                ),
        )
        .child(
            IconButton::new("ssh-new-conn-menu-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(11.0)
                .tooltip(view.msg(SshKey::TooltipClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    close_sink(HostAction::ClosePopover, window, cx);
                }),
        );

    let actions = collect_connection_create_actions(view);
    let mut list = div()
        .id("ssh-new-conn-menu-list")
        .w_full()
        .max_h(geom.list_max_h)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(2.0));

    for (idx, action) in actions.into_iter().enumerate() {
        let item_sink = Rc::clone(sink);
        let cmd_id = action.command_id.clone();
        let label = resolve_provider_label(view, &action.label);
        let icon = IconSource::new(
            action
                .icon_path
                .unwrap_or_else(|| IconName::Plus.asset_path().to_string()),
        );
        let mut row = ListRow::new(("ssh-new-conn-item", idx), label, ct)
            .icon(icon)
            .compact(true)
            .motion(motion)
            .on_click(move |window, cx| {
                item_sink(
                    ACTIONS.message(SshUiMessage::InvokeConnectionAction(cmd_id.clone())),
                    window,
                    cx,
                );
            });
        if let Some(ref desc) = action.description {
            row = row.subtitle(resolve_provider_label(view, desc));
        }
        if let Some(ref shortcut) = action.shortcut_hint {
            row = row.trailing(Badge::new(shortcut.clone(), ct).monospace(true));
        }
        list = list.child(row);
    }

    let popover = Popover::new("ssh-new-connection-popover", ct)
        .edge(PopoverEdge::Top)
        .width(geom.width_design)
        .padding(6.0)
        .motion(motion)
        .child(header)
        .child(Divider::horizontal(ct))
        .child(list.smooth_scroll());

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != OVERLAY_NEW_CONNECTION_MENU);

    let mut container = div().absolute().left(geom.left).top(geom.top);
    if !exiting {
        container = container
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    container
        .child(popover.interactive(!exiting))
        .into_any_element()
}

/// Renders the compact multi-protocol "Filter by Type" popover anchored below the sidebar's
/// filter button (`OVERLAY_TYPE_FILTER_MENU`).
pub fn render_type_filter_popover(
    sidebar_width: f32,
    ssh_count: usize,
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let geom = compute_sidebar_popover_geometry(sidebar_width, 232.0, 380.0, view);

    let sorted_providers = collect_sidebar_providers(view);
    let mut ssh_meta = default_ssh_provider_meta();
    let mut items: Vec<(ConnectionProviderMeta, usize)> = Vec::new();
    let mut total_count = ssh_count;

    for (provider, meta) in sorted_providers {
        if meta.provider_id == SSH_TRANSPORT_ID {
            ssh_meta = meta;
            continue;
        }
        let count = provider.search_entries("").len();
        let visible = meta.show_when_empty_in_filter || count > 0;
        if visible {
            total_count = total_count.saturating_add(count);
            items.push((meta, count));
        }
    }
    items.push((ssh_meta, ssh_count));
    items.sort_by(|(a, _), (b, _)| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });

    let effective_filter = ui_state
        .sidebar_type_filter
        .as_deref()
        .filter(|fid| items.iter().any(|(meta, _)| meta.provider_id == *fid));

    let close_sink = Rc::clone(sink);
    let header = div()
        .w_full()
        .px(ui_rem(4.0))
        .py(ui_rem(2.0))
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
                .items_center()
                .gap(ui_rem(6.0))
                .child(render_icon(IconName::Filter, 12.5, theme.accent))
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .truncate()
                        .child(view.msg(SshKey::MenuFilterConnectionsTitle)),
                ),
        )
        .child(
            IconButton::new("ssh-type-filter-menu-close", IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(11.0)
                .tooltip(view.msg(SshKey::TooltipClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    close_sink(HostAction::ClosePopover, window, cx);
                }),
        );

    let all_selected = effective_filter.is_none();
    let all_sink = Rc::clone(sink);
    let all_trailing = render_filter_popover_trailing(total_count, all_selected, theme);
    let all_row = ListRow::new(
        "ssh-type-filter-all",
        view.msg(SshKey::SidebarFilterAllConnections),
        ct,
    )
    .icon(IconName::Layers)
    .selected(all_selected)
    .compact(true)
    .trailing(all_trailing)
    .motion(motion)
    .on_click(move |window, cx| {
        all_sink(HostAction::ClosePopover, window, cx);
        all_sink(
            ACTIONS.message(SshUiMessage::SetSidebarTypeFilter(None)),
            window,
            cx,
        );
    });

    let mut list = div()
        .id("ssh-type-filter-menu-list")
        .w_full()
        .max_h(geom.list_max_h)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(ui_rem(2.0))
        .child(all_row)
        .child(Divider::horizontal(ct).margin(2.0));

    for (idx, (meta, count)) in items.into_iter().enumerate() {
        let is_selected = effective_filter == Some(meta.provider_id.as_str());
        let item_sink = Rc::clone(sink);
        let provider_id = meta.provider_id.clone();
        let label = resolve_provider_label(view, &meta.display_name);
        let icon: IconSource = meta.icon_path.as_ref().map_or_else(
            || transport_fallback_icon(&meta.provider_id).into(),
            |path| IconSource::new(path.clone()),
        );
        let trailing = render_filter_popover_trailing(count, is_selected, theme);
        let row = ListRow::new(("ssh-type-filter-item", idx), label, ct)
            .icon(icon)
            .selected(is_selected)
            .compact(true)
            .trailing(trailing)
            .motion(motion)
            .on_click(move |window, cx| {
                item_sink(HostAction::ClosePopover, window, cx);
                item_sink(
                    ACTIONS.message(SshUiMessage::SetSidebarTypeFilter(Some(
                        provider_id.clone(),
                    ))),
                    window,
                    cx,
                );
            });
        list = list.child(row);
    }

    let popover = Popover::new("ssh-type-filter-popover", ct)
        .edge(PopoverEdge::Top)
        .width(geom.width_design)
        .padding(6.0)
        .motion(motion)
        .child(header)
        .child(Divider::horizontal(ct))
        .child(list.smooth_scroll());

    let exiting = view
        .active_popover
        .is_none_or(|id| id.as_str() != OVERLAY_TYPE_FILTER_MENU);

    let mut container = div().absolute().left(geom.left).top(geom.top);
    if !exiting {
        container = container
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    container
        .child(popover.interactive(!exiting))
        .into_any_element()
}

fn render_filter_popover_trailing(
    count: usize,
    selected: bool,
    theme: &ResolvedTheme,
) -> AnyElement {
    let ct = &theme.components;
    let count_color = if selected {
        theme.accent
    } else if count == 0 {
        ct.text_muted.alpha(0.42)
    } else {
        ct.text_muted.alpha(0.76)
    };
    let mut wrap = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(5.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(count_color)
                .child(count.to_string()),
        );
    if selected {
        wrap = wrap.child(render_icon(IconName::Check, 12.0, theme.accent));
    }
    wrap.into_any_element()
}

struct NonSshProviderSection {
    meta: ConnectionProviderMeta,
    entries: Vec<QuickConnectEntry>,
    visible_in_filter: bool,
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

    // Scrollable body
    let mut scroll = div()
        .id("ssh-sidebar-scroll")
        .flex_1()
        .min_h(ui_rem(0.0))
        .w_full()
        .overflow_y_scroll()
        .py(ui_rem(8.0))
        .flex()
        .flex_col()
        .gap(ui_rem(12.0));

    // Optional dismissible SSH config sync error banner
    if show_ssh && let Some(err) = sync_error {
        let dismiss_sink = Rc::clone(sink);
        let msg = view.fmt(SshKey::sync_error_prefix(err));
        scroll = scroll.child(
            div().mx(ui_rem(8.0)).child(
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
            ),
        );
    }

    // 1. Active Sessions section (shown only when `active_sessions_display` includes left list;
    // supports Flat / Grouped Tree view, drag-and-drop, and full right-click menus via `pawsh.tabs`)
    if show_active_sessions && total_active_count > 0 {
        let tab_org_provider = view
            .services
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|outer| Arc::clone(&*outer));
        let org_snapshot = tab_org_provider.as_ref().map(|p| p.snapshot());
        let drag_indicator = tab_org_provider.as_ref().and_then(|p| p.drag_indicator());
        let tree_mode =
            tab_org_provider.is_some() && ACTIVE_SESSIONS_TREE_MODE.load(Ordering::Relaxed);
        let collapsed = query.is_empty()
            && ui_state
                .collapsed_sections
                .contains(SECTION_ACTIVE_SESSIONS);

        if let Some(ref provider) = tab_org_provider
            && drag_indicator.is_some()
        {
            let clear_up_provider = Arc::clone(provider);
            let clear_up_sink = Rc::clone(sink);
            let clear_out_provider = Arc::clone(provider);
            let clear_out_sink = Rc::clone(sink);
            scroll = scroll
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
                });
        }

        let mut trailing_controls = Vec::new();
        if let Some(ref provider) = tab_org_provider {
            if let Some(ref org) = org_snapshot
                && tree_mode
                && !org.groups.is_empty()
            {
                let all_collapsed = org.groups.iter().all(|g| g.collapsed);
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
                    view.tr("tabs.sidebar.expand_all")
                } else {
                    view.tr("tabs.sidebar.collapse_all")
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
            let active_tab_id = view.active_tab;
            let grp_btn =
                IconButton::new("ssh-sidebar-sessions-new-group", IconName::FolderPlus, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.5)
                    .tooltip(view.tr("tabs.sidebar.new_group"))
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
            let tooltip = if tree_mode {
                view.tr("tabs.sidebar.view_flat")
            } else {
                view.tr("tabs.sidebar.view_tree")
            };
            let tree_btn =
                IconButton::new("ssh-sidebar-sessions-tree-toggle", IconName::ListTree, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.5)
                    .active(tree_mode)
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
            .tooltip(view.msg(SshKey::TooltipNewLocalTab))
            .motion(motion)
            .on_click(move |window, cx| {
                new_tab_sink(HostAction::OpenLocalTab, window, cx);
            });
        trailing_controls.push(new_tab_btn.into_any_element());

        let header = render_collapsible_section_header(
            "ssh-sec-active",
            SECTION_ACTIVE_SESSIONS,
            view.msg(SshKey::SidebarActiveSessions),
            total_active_count,
            collapsed,
            None,
            trailing_controls,
            theme,
            motion,
            sink,
        );

        let tabs_by_id: HashMap<TabId, &TabSummary> = view.tabs.iter().map(|t| (t.id, t)).collect();
        let mut sec = div().flex().flex_col().gap(ui_rem(1.5)).child(header);
        if !collapsed {
            if let (Some(provider), Some(org)) = (
                tab_org_provider.as_ref().filter(|_| tree_mode),
                &org_snapshot,
            ) {
                sec = sec.child(render_active_sessions_tree(
                    &filtered_sessions,
                    &filtered_plugin_tabs,
                    &tabs_by_id,
                    &ui_state.legacy_sessions,
                    org,
                    provider,
                    drag_indicator,
                    latency_snapshot,
                    view,
                    theme,
                    motion,
                    sink,
                ));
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
                    let tab_summary = tabs_by_id.get(&session.tab_id).copied();
                    let is_pinned = pinned_set.contains(&session.tab_id);
                    let has_unread = unread_tabs.contains(&session.tab_id)
                        || unread_sessions.contains(&session.session_id);
                    let is_legacy = is_active_session_legacy(
                        session.session_id,
                        &ui_state.legacy_sessions,
                        view,
                    );
                    sec = sec.child(render_active_session_row(
                        session,
                        tab_summary,
                        is_pinned,
                        false,
                        has_unread,
                        is_legacy,
                        false,
                        tab_org_provider.as_ref(),
                        drag_indicator,
                        latency_snapshot,
                        view,
                        theme,
                        motion,
                        sink,
                    ));
                }
                for &ptab in &filtered_plugin_tabs {
                    let is_pinned = pinned_set.contains(&ptab.id);
                    let has_unread = unread_tabs.contains(&ptab.id);
                    sec = sec.child(render_plugin_tab_row(
                        ptab,
                        is_pinned,
                        has_unread,
                        false,
                        tab_org_provider.as_ref(),
                        drag_indicator,
                        view,
                        theme,
                        motion,
                        sink,
                    ));
                }
            }
        }
        scroll = scroll.child(sec);
    }

    // 2. Saved SSH Hosts section (O(1) cached indices + Arc<SshProfile>, zero SshProfile clones!)
    if show_ssh && !saved_indices.is_empty() {
        let collapsed = query.is_empty() && ui_state.collapsed_sections.contains(SECTION_SSH_SAVED);
        let new_ssh_sink = Rc::clone(sink);
        let add_ssh_btn = IconButton::new("ssh-sidebar-sec-add-ssh", IconName::Plus, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(12.5)
            .tooltip(view.msg(SshKey::TooltipAddHost))
            .motion(motion)
            .on_click(move |window, cx| {
                new_ssh_sink(ACTIONS.message(SshUiMessage::OpenNewHostModal), window, cx);
            });

        let header = render_collapsible_section_header(
            "ssh-sec-saved",
            SECTION_SSH_SAVED,
            view.msg(SshKey::SidebarSavedHosts),
            saved_indices.len(),
            collapsed,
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

        let mut sec = div().flex().flex_col().gap(ui_rem(1.5)).child(header_drop);
        if !collapsed {
            let folder_tree = build_folder_tree(saved_profiles, saved_indices);
            let in_folder_tree = folder_tree.has_folders();
            let folder_ctx = FolderTreeRenderCtx {
                collapsed_folders: &ui_state.collapsed_folders,
                force_expand_all: !query.is_empty(),
                theme,
                motion,
                sink,
            };
            let tree_items = render_saved_hosts_folder_tree(
                &folder_tree,
                &folder_ctx,
                &mut |pos, idx, depth| {
                    let profile = saved_profiles.get(idx)?;
                    Some(render_profile_row(
                        profile,
                        false,
                        sync_enabled,
                        cache.saved_group(pos),
                        depth,
                        in_folder_tree,
                        latency_snapshot.for_profile(&profile.id),
                        view,
                        theme,
                        motion,
                        sink,
                    ))
                },
            );
            for item in tree_items {
                sec = sec.child(item);
            }
        }
        scroll = scroll.child(sec);
    }

    // 3. Imported (`~/.ssh/config`) section
    if show_ssh
        && (!imported_indices.is_empty() || (query.is_empty() && !imported_profiles.is_empty()))
    {
        let collapsed =
            query.is_empty() && ui_state.collapsed_sections.contains(SECTION_SSH_CONFIG);
        let reload_sink = Rc::clone(sink);
        let reload_tip = if sync_enabled {
            view.msg(SshKey::TooltipSyncConfig)
        } else {
            view.msg(SshKey::TooltipReloadConfig)
        };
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
                let msg = if sync_enabled {
                    SshUiMessage::SyncSshConfigNow
                } else {
                    SshUiMessage::ReloadSshConfig
                };
                reload_sink(ACTIONS.message(msg), window, cx);
            });

        let sync_badge = sync_enabled.then(|| {
            div()
                .flex_shrink_0()
                .text_size(ui_rem(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent.alpha(0.82))
                .whitespace_nowrap()
                .child(view.msg(SshKey::SidebarSyncBadge))
                .into_any_element()
        });

        let header = render_collapsible_section_header(
            "ssh-sec-config",
            SECTION_SSH_CONFIG,
            SharedString::new_static("~/.ssh/config"),
            imported_indices.len(),
            collapsed,
            sync_badge,
            vec![reload_btn.into_any_element()],
            theme,
            motion,
            sink,
        );

        let mut sec = div().flex().flex_col().gap(ui_rem(1.5)).child(header);
        if !collapsed {
            for (pos, &idx) in imported_indices.iter().enumerate() {
                if let Some(profile) = imported_profiles.get(idx) {
                    sec = sec.child(render_profile_row(
                        profile,
                        true,
                        sync_enabled,
                        cache.imported_group(pos),
                        0,
                        false,
                        latency_snapshot.for_profile(&profile.id),
                        view,
                        theme,
                        motion,
                        sink,
                    ));
                }
            }
        }
        scroll = scroll.child(sec);
    }

    // 4. Other Enabled Connection Types (Telnet/Raw TCP, Serial Ports, Mosh, Containers, Mux, External)
    let mut visible_non_ssh_entry_count: usize = 0;
    let mut rendered_filtered_empty = false;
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

        let mut trailing_controls = Vec::new();
        if let Some(ref refresh_cmd) = section.meta.refresh_command {
            let refresh_sink = Rc::clone(sink);
            let cmd = refresh_cmd.clone();
            trailing_controls.push(
                IconButton::new(
                    ("conn-sec-refresh", section_key_hash),
                    IconName::RefreshCw,
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.5)
                .tooltip(view.msg(SshKey::TooltipRefreshConnections))
                .motion(motion)
                .on_click(move |window, cx| {
                    refresh_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                })
                .into_any_element(),
            );
        }
        if let Some(ref create_cmd) = section.meta.primary_create_command {
            let create_sink = Rc::clone(sink);
            let cmd = create_cmd.clone();
            let tip = view.fmt(SshKey::tooltip_new_of_type(title.as_ref()));
            trailing_controls.push(
                IconButton::new(("conn-sec-add", section_key_hash), IconName::Plus, ct)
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
            &section_id,
            title.clone(),
            section.entries.len(),
            collapsed,
            None,
            trailing_controls,
            theme,
            motion,
            sink,
        );

        let mut sec = div().flex().flex_col().gap(ui_rem(1.5)).child(header);
        if !collapsed {
            if section.entries.is_empty() {
                rendered_filtered_empty = true;
                sec = sec.child(render_empty_provider_state(
                    &section.meta,
                    &title,
                    view,
                    motion,
                    sink,
                ));
            } else {
                for entry in &section.entries {
                    sec = sec.child(render_quick_connect_row(
                        entry,
                        &section.meta,
                        title.as_ref(),
                        short_name.as_ref(),
                        section_is_homogeneous,
                        view,
                        theme,
                        motion,
                        sink,
                    ));
                }
            }
        }
        scroll = scroll.child(sec);
    }

    // 5. Empty or Zero-Match State
    let no_ssh_profiles = saved_profiles.is_empty() && imported_profiles.is_empty();
    let no_matches = !query.is_empty()
        && total_active_count == 0
        && saved_indices.is_empty()
        && imported_indices.is_empty()
        && visible_non_ssh_entry_count == 0;

    if no_matches {
        scroll = scroll.child(
            render_zero_match_state(query, effective_filter, view, motion, sink).motion_enter(
                "ssh-sidebar-zero-match",
                &motion,
                TransitionPreset::Fade,
            ),
        );
    } else if query.is_empty() && !rendered_filtered_empty {
        if effective_filter == Some(SSH_TRANSPORT_ID) && no_ssh_profiles {
            scroll = scroll.child(render_empty_hosts_state(view, motion, sink).motion_enter(
                "ssh-sidebar-empty-hosts",
                &motion,
                TransitionPreset::Fade,
            ));
        } else if effective_filter.is_none() && no_ssh_profiles && visible_non_ssh_entry_count == 0
        {
            let empty_el = if has_multiple_types {
                render_empty_connections_state(view, motion, sink)
            } else {
                render_empty_hosts_state(view, motion, sink)
            };
            scroll = scroll.child(empty_el.motion_enter(
                "ssh-sidebar-empty-hosts",
                &motion,
                TransitionPreset::Fade,
            ));
        }
    }

    // Quiet borderless utility footer: peer SFTP / Tunnels links (only when enabled) on left,
    // SSH-owned Key Manager & Import Hosts on right.
    let peers = SidebarPeerVisibility::from_view(view);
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
    root.child(scroll.smooth_scroll()).child(footer_bar)
}

fn render_footer_text_action(
    id: &'static str,
    icon: IconName,
    label: SharedString,
    tooltip: SharedString,
    ct: &pawsh_ui::ComponentTheme,
    motion: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let comp = *ct;
    let hover_bg = comp.control_hover;
    let active_bg = comp.control_active;
    let rest_fg = comp.text_muted;
    let hover_fg = comp.text;
    let radius_sm = comp.radius_sm;
    let click_cb = Rc::new(on_click);

    with_hover_motion((id, 1usize), true, &motion, move |hover_t| {
        let bg = lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t);
        let fg = lerp_hsla(rest_fg, hover_fg, hover_t);
        let cb = Rc::clone(&click_cb);
        div()
            .id(id)
            .h(ui_rem(24.0))
            .min_w(ui_rem(0.0))
            .px(ui_rem(6.5))
            .rounded(ui_rem(radius_sm))
            .bg(bg)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.5))
            .cursor_pointer()
            .active(move |s| s.bg(active_bg))
            .tooltip(TooltipView::for_text(tooltip.clone(), &comp, motion))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                cb(window, cx);
            })
            .child(render_icon(icon, 13.0, fg))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(label.clone()),
            )
    })
    .into_any_element()
}

fn render_quiet_meta_label(
    label: impl Into<SharedString>,
    monospace: bool,
    ct: &pawsh_ui::ComponentTheme,
) -> AnyElement {
    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };
    let mut el = div()
        .flex_shrink_0()
        .max_w(ui_rem(74.0))
        .text_size(ui_rem(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ct.text_muted.alpha(0.62))
        .whitespace_nowrap()
        .truncate();
    if monospace {
        el = el.font_family(mono_family);
    }
    el.child(label.into()).into_any_element()
}

fn looks_like_short_hex_id(s: &str) -> bool {
    let len = s.len();
    (8..=12).contains(&len)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Returns `true` when every non-empty badge in `entries` shares the exact same simple tag
/// (e.g. every container in the Containers section is `"Docker"`), making per-row badge
/// repetition pure visual noise.
pub(crate) fn is_section_badge_homogeneous(entries: &[QuickConnectEntry]) -> bool {
    let mut first: Option<&str> = None;
    for entry in entries {
        let Some(raw) = entry.badge.as_deref() else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains('·') || trimmed.to_ascii_lowercase().contains("logs") {
            return false;
        }
        match first {
            None => first = Some(trimmed),
            Some(prev) if !prev.eq_ignore_ascii_case(trimmed) => return false,
            Some(_) => {}
        }
    }
    first.is_some()
}

/// Decides whether a `QuickConnectEntry`'s badge carries genuine distinguishing signal inside
/// its sidebar section rather than repeating the section header or row title.
pub(crate) fn should_show_sidebar_badge(
    badge: &str,
    entry_title: &str,
    section_title: &str,
    section_short_name: &str,
    section_is_homogeneous: bool,
) -> bool {
    let trimmed = badge.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.contains('·') || lower.contains("logs") {
        return true;
    }
    if entry_title.to_ascii_lowercase().contains(&lower) {
        return false;
    }
    let sec_title_lower = section_title.to_ascii_lowercase();
    let sec_short_lower = section_short_name.to_ascii_lowercase();
    if lower == sec_short_lower || lower == sec_title_lower || sec_title_lower.starts_with(&lower) {
        return false;
    }
    !section_is_homogeneous
}

/// Formats a `QuickConnectEntry` subtitle cleanly for the narrow sidebar by removing duplicated
/// titles, redundant trailing Docker/Podman container ID hashes, and default Mosh UDP ranges.
pub(crate) fn format_sidebar_entry_subtitle(entry: &QuickConnectEntry) -> Option<String> {
    let trimmed = entry.subtitle.trim();
    if trimmed.is_empty() {
        return None;
    }

    if entry.provider_id == "containers"
        && matches!(entry.target.transport_id.as_str(), "docker" | "podman")
    {
        let parts: Vec<&str> = trimmed.split(" · ").map(str::trim).collect();
        if parts.len() >= 2 && looks_like_short_hex_id(parts[parts.len() - 1]) {
            let short_id = parts[parts.len() - 1];
            let prefix = &parts[..parts.len() - 1];
            if prefix.len() == 1 {
                let image = prefix[0];
                let image_base = image.strip_suffix(":latest").unwrap_or(image);
                if image.eq_ignore_ascii_case(entry.title.trim())
                    || image_base.eq_ignore_ascii_case(entry.title.trim())
                {
                    let compact_len = short_id.len().min(8);
                    return Some(short_id[..compact_len].to_string());
                }
                return Some(image.to_string());
            }
            return Some(prefix.join(" · "));
        }
        return Some(trimmed.to_string());
    }

    if entry.provider_id == "mosh"
        && let Some(addr) = trimmed.strip_suffix(" · UDP 60000:61000")
        && !addr.is_empty()
    {
        return Some(addr.to_string());
    }

    if trimmed.eq_ignore_ascii_case(entry.title.trim()) {
        return None;
    }

    Some(trimmed.to_string())
}

#[allow(
    clippy::too_many_arguments,
    reason = "collapsible section header renderer accepts id/title/count/collapsed state, badge, trailing controls, theme, motion, and sink"
)]
fn render_collapsible_section_header(
    id_prefix: &'static str,
    section_key: &str,
    title: SharedString,
    count: usize,
    collapsed: bool,
    badge: Option<AnyElement>,
    trailing_controls: Vec<AnyElement>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let key_hash = hash_str_key(section_key);
    let hdr_grp = SharedString::from(format!("{id_prefix}-g-{key_hash:x}"));
    let sec_owned = section_key.to_string();
    let toggle_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;
    let text_muted = ct.text_muted;
    let radius_sm = ct.radius_sm;
    let chevron_deg = if collapsed { 0.0 } else { 90.0 };
    let has_trailing = !trailing_controls.is_empty();

    let right_controls = has_trailing.then(|| {
        let mut right = div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
            .invisible()
            .group_hover(hdr_grp.clone(), Styled::visible)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for ctrl in trailing_controls {
            right = right.child(ctrl);
        }
        right
    });

    let row = with_hover_motion((id_prefix, key_hash), true, &motion, move |hover_t| {
        let mut left = div()
            .id(("conn-sec-hdr-toggle", key_hash))
            .flex_1()
            .min_w(ui_rem(0.0))
            .h_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(5.0))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                toggle_sink(
                    ACTIONS.message(SshUiMessage::ToggleSidebarSection(sec_owned.clone())),
                    window,
                    cx,
                );
            })
            .child(
                Icon::new(IconName::ChevronRight, 10.0, text_muted.alpha(0.62))
                    .rotate_deg(chevron_deg),
            )
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_muted.alpha(0.84))
                    .whitespace_nowrap()
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_muted.alpha(0.46))
                    .child(count.to_string()),
            );

        if let Some(badge_el) = badge {
            left = left.child(div().flex_shrink_0().child(badge_el));
        }

        let mut bar = div()
            .group(hdr_grp)
            .mx(ui_rem(6.0))
            .px(ui_rem(6.0))
            .h(ui_rem(24.0))
            .rounded(ui_rem(radius_sm))
            .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(4.0))
            .child(left);
        if let Some(right) = right_controls {
            bar = bar.child(right);
        }
        bar
    });

    row.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "quick-connect row renderer accepts entry, provider metadata, section context, view, theme, motion, and sink"
)]
fn render_quick_connect_row(
    entry: &QuickConnectEntry,
    meta: &ConnectionProviderMeta,
    section_title: &str,
    section_short_name: &str,
    section_is_homogeneous: bool,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let key = hash_str_key(&entry.id);
    let grp = SharedString::from(format!("conn-qc-g-{key:x}"));
    let tag_color = resolve_color_tag(entry.color_tag.as_deref(), theme);
    let icon: IconSource = entry
        .icon_path
        .as_ref()
        .or(meta.icon_path.as_ref())
        .map_or_else(
            || transport_fallback_icon(&entry.target.transport_id).into(),
            |path| IconSource::new(path.clone()),
        );

    let click_target = entry.target.clone();
    let split_target = entry.target.clone();
    let click_sink = Rc::clone(sink);
    let split_sink = Rc::clone(sink);

    let mut trailing = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;
    if entry.favorite {
        has_trailing = true;
        trailing = trailing.child(render_icon(IconName::Star, 12.5, theme.warning));
    }
    if let Some(ref badge) = entry.badge
        && should_show_sidebar_badge(
            badge,
            &entry.title,
            section_title,
            section_short_name,
            section_is_homogeneous,
        )
    {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(badge.clone(), false, ct));
    }

    let peers = SidebarPeerVisibility::from_view(view);
    let fallback_manage_cmd = if entry.edit_command.is_none() && !entry.is_direct {
        meta.primary_create_command.as_ref()
    } else {
        None
    };
    let has_hover_actions = peers.show_split
        || entry.edit_command.is_some()
        || entry.delete_command.is_some()
        || fallback_manage_cmd.is_some();
    let actions = has_hover_actions.then(|| {
        let mut action_pill = div()
            .px(ui_rem(2.0))
            .py(ui_rem(1.5))
            .rounded(ui_rem(ct.radius_sm))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.control_shadow())
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if peers.show_split {
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-split", key), IconName::SplitHorizontal, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(view.msg(SshKey::TooltipConnectSplit))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        split_sink(
                            ACTIONS.message(SshUiMessage::ConnectSessionTargetInSplit(
                                split_target.clone(),
                            )),
                            window,
                            cx,
                        );
                    }),
            );
        }

        if let Some(ref edit_cmd) = entry.edit_command {
            let edit_sink = Rc::clone(sink);
            let cmd = edit_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-edit", key), IconName::Edit, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(view.msg(CoreKey::CommonEdit))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        edit_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        } else if let Some(manage_cmd) = fallback_manage_cmd {
            let manage_sink = Rc::clone(sink);
            let cmd = manage_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-manage", key), IconName::Sliders, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(view.msg(SshKey::TooltipManageConnections))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        manage_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        }

        if let Some(ref del_cmd) = entry.delete_command {
            let del_sink = Rc::clone(sink);
            let cmd = del_cmd.clone();
            action_pill = action_pill.child(
                IconButton::new(("conn-qc-del", key), IconName::Trash, ct)
                    .variant(ButtonVariant::Ghost)
                    .danger_hover(true)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(view.msg(CoreKey::CommonDelete))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        del_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
                    }),
            );
        }

        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(ui_rem(6.0))
            .flex()
            .items_center()
            .invisible()
            .group_hover(grp.clone(), Styled::visible)
            .child(action_pill)
    });

    let mut row = ListRow::new(("conn-qc-row", key), entry.title.clone(), ct)
        .icon(icon)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            click_sink(
                ACTIONS.message(SshUiMessage::ConnectSessionTarget(click_target.clone())),
                window,
                cx,
            );
        });
    if let Some(sub) = format_sidebar_entry_subtitle(entry) {
        row = row.subtitle(sub);
    }
    if let Some(color) = tag_color {
        row = row.status_color(color);
    }
    if has_trailing {
        row = row.trailing(trailing);
    }

    let mut wrapper = div().group(grp).relative().mx(ui_rem(6.0)).child(row);
    if let Some(actions) = actions {
        wrapper = wrapper.child(actions);
    }
    wrapper.into_any_element()
}

fn is_active_session_legacy(
    session_id: pawsh_core::SessionId,
    legacy_sessions: &HashSet<pawsh_core::SessionId>,
    view: &WorkspaceRenderView<'_>,
) -> bool {
    if legacy_sessions.contains(&session_id) {
        return true;
    }
    if let Some(active) = view.active_session
        && active.id == session_id
        && active.target.transport_id == SSH_TRANSPORT_ID
        && SshProfile::from_session_target(&active.target).is_ok_and(|p| p.legacy_compatibility)
    {
        return true;
    }
    if let Some(reg) = view.services.get::<pawsh_ssh::SshSessionRegistry>()
        && reg
            .get(session_id)
            .is_some_and(|live| live.profile().legacy_compatibility)
    {
        return true;
    }
    false
}

#[allow(
    clippy::too_many_arguments,
    reason = "active sessions tree renderer accepts sessions, tabs, legacy flags, tab organization state/provider, drag state, view, theme, motion, and sink"
)]
fn render_active_sessions_tree(
    filtered_sessions: &[&ActiveSessionSummary],
    filtered_plugin_tabs: &[&TabSummary],
    tabs_by_id: &HashMap<TabId, &TabSummary>,
    legacy_sessions: &HashSet<pawsh_core::SessionId>,
    org: &TabOrgSnapshot,
    provider: &Arc<dyn TabOrganizationProvider>,
    drag_indicator: Option<TabDropIndicator>,
    latency_snapshot: &LatencyUiSnapshot,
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
    let plugin_tabs_by_id: HashMap<TabId, &TabSummary> =
        filtered_plugin_tabs.iter().map(|&t| (t.id, t)).collect();
    let has_tab_content =
        |id: TabId| sessions_by_tab.contains_key(&id) || plugin_tabs_by_id.contains_key(&id);

    let unread_tabs: HashSet<TabId> = org.unread_tabs.iter().copied().collect();
    let unread_sessions: HashSet<_> = org.unread_sessions.iter().copied().collect();
    let pinned_set: HashSet<TabId> = org.pinned_tabs.iter().copied().collect();
    let mut grouped_tabs: HashSet<TabId> = HashSet::new();
    for g in &org.groups {
        grouped_tabs.extend(g.tab_ids.iter().copied());
    }

    let mut tree = div().flex().flex_col().gap(ui_rem(3.0));

    // 1. Pinned tabs section
    let pinned_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|&id| pinned_set.contains(&id) && has_tab_content(id))
        .collect();
    if !pinned_tabs.is_empty() {
        tree = tree.child(
            div()
                .px(ui_rem(14.0))
                .pt(ui_rem(2.0))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(IconName::Pin, 11.0, theme.accent))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text_muted)
                        .child(view.tr("tabs.sidebar.pinned")),
                ),
        );
        for tab_id in pinned_tabs {
            let items = sessions_by_tab.get(&tab_id).map_or(&[][..], Vec::as_slice);
            let tab_summary = tabs_by_id
                .get(&tab_id)
                .copied()
                .or_else(|| plugin_tabs_by_id.get(&tab_id).copied());
            tree = tree.child(render_tree_tab_branch(
                tab_id,
                tab_summary,
                items,
                true,
                unread_tabs.contains(&tab_id),
                &unread_sessions,
                legacy_sessions,
                false,
                provider,
                drag_indicator,
                latency_snapshot,
                view,
                theme,
                motion,
                sink,
            ));
        }
    }

    // 2. Tab groups
    for group in &org.groups {
        let member_tabs: Vec<TabId> = group
            .tab_ids
            .iter()
            .copied()
            .filter(|&id| !pinned_set.contains(&id) && has_tab_content(id))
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
            drag_indicator,
            view,
            theme,
            motion,
            sink,
        ));
        if !group.collapsed {
            let group_color =
                resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
            let mut branch = div()
                .ml(ui_rem(14.0))
                .pl(ui_rem(6.0))
                .border_l_2()
                .border_color(group_color.alpha(0.55))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0));
            for tab_id in member_tabs {
                let items = sessions_by_tab.get(&tab_id).map_or(&[][..], Vec::as_slice);
                let tab_summary = tabs_by_id
                    .get(&tab_id)
                    .copied()
                    .or_else(|| plugin_tabs_by_id.get(&tab_id).copied());
                branch = branch.child(render_tree_tab_branch(
                    tab_id,
                    tab_summary,
                    items,
                    false,
                    unread_tabs.contains(&tab_id),
                    &unread_sessions,
                    legacy_sessions,
                    true,
                    provider,
                    drag_indicator,
                    latency_snapshot,
                    view,
                    theme,
                    motion,
                    sink,
                ));
            }
            tree = tree.child(branch);
        }
    }

    // 3. Ungrouped tabs (including any synthetic sessions whose tab_id isn't in `view.tabs`)
    let mut emitted_tabs: HashSet<TabId> = pinned_set;
    emitted_tabs.extend(grouped_tabs);

    let mut ungrouped_tabs: Vec<TabId> = view
        .tabs
        .iter()
        .map(|t| t.id)
        .filter(|&id| !emitted_tabs.contains(&id) && has_tab_content(id))
        .collect();
    for &id in &ungrouped_tabs {
        emitted_tabs.insert(id);
    }
    for &sess in filtered_sessions {
        if emitted_tabs.insert(sess.tab_id) {
            ungrouped_tabs.push(sess.tab_id);
        }
    }

    for tab_id in ungrouped_tabs {
        let items = sessions_by_tab.get(&tab_id).map_or(&[][..], Vec::as_slice);
        let tab_summary = tabs_by_id
            .get(&tab_id)
            .copied()
            .or_else(|| plugin_tabs_by_id.get(&tab_id).copied());
        tree = tree.child(render_tree_tab_branch(
            tab_id,
            tab_summary,
            items,
            false,
            unread_tabs.contains(&tab_id),
            &unread_sessions,
            legacy_sessions,
            false,
            provider,
            drag_indicator,
            latency_snapshot,
            view,
            theme,
            motion,
            sink,
        ));
    }

    tree.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "session tree group header renderer accepts group, count, unread state, provider, drag indicator, view, theme, motion, and sink"
)]
fn render_ssh_tree_group_header(
    group: &TabGroupSnapshot,
    count: usize,
    has_unread: bool,
    provider: &Arc<dyn TabOrganizationProvider>,
    drag_indicator: Option<TabDropIndicator>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let color = resolve_color_tag(Some(group.color.as_str()), theme).unwrap_or(theme.accent);
    let group_id = group.id;
    let is_drop_into = drag_indicator == Some(TabDropIndicator::IntoGroup(group_id));
    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeGroup(group_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterGroup(group_id));

    let toggle_provider = Arc::clone(provider);
    let toggle_sink = Rc::clone(sink);
    let ctx_provider = Arc::clone(provider);
    let ctx_sink = Rc::clone(sink);
    let drag_move_provider = Arc::clone(provider);
    let drag_move_sink = Rc::clone(sink);
    let drop_provider = Arc::clone(provider);
    let drop_sink = Rc::clone(sink);

    let hover_bg = ct.control_hover;
    let rest_bg = if is_drop_into {
        color.alpha(0.24)
    } else {
        gpui_kit::transparent_black()
    };
    let border_col = if is_drop_into {
        color
    } else {
        gpui_kit::transparent_black()
    };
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
    let target_window_id = view.window_id;
    let drag_payload = TabDragPayload::Group {
        source_window_id: target_window_id,
        group_id,
        name: label.clone(),
        color: group.color.clone(),
        count,
    };
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = color.alpha(0.65);
    let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
    let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

    let row_py = view.density().sidebar_row_py;
    let row = with_hover_motion(
        ("ssh-sess-tree-grp-hover", group_id),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-grp", group_id))
                .mx(ui_rem(8.0))
                .px(ui_rem(7.0))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(rest_bg, hover_bg, hover_t))
                .border_1()
                .border_color(border_col)
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    dispatch_actions(
                        ctx_provider.open_group_context_menu(
                            group_id,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                        ),
                        &ctx_sink,
                        window,
                        cx,
                    );
                })
                .on_click(move |_, window, cx| {
                    toggle_provider.toggle_group_collapsed(group_id);
                    toggle_sink(HostAction::NotifyPluginUi, window, cx);
                })
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let (name, count) = match payload {
                        TabDragPayload::Group { name, count, .. } => (name.clone(), Some(*count)),
                        TabDragPayload::Tab { title, .. } => (title.clone(), None),
                    };
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| SidebarTabDragPreview {
                        label: SharedString::from(name),
                        accent: color,
                        bg: preview_bg,
                        fg: preview_fg,
                        border: preview_border,
                        is_group: true,
                        count,
                        workspace_hub: hub,
                        detach_label: detach,
                        dock_label: dock,
                    })
                })
                .can_drop(|value, _, _| value.is::<TabDragPayload>())
                .on_drag_move::<TabDragPayload>(
                    move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        let next = match ev.drag(cx) {
                            TabDragPayload::Tab { .. } => TabDropIndicator::IntoGroup(group_id),
                            TabDragPayload::Group {
                                group_id: dragged, ..
                            } => {
                                if *dragged == group_id {
                                    return;
                                }
                                let mid_y = f32::from(ev.bounds.origin.y)
                                    + f32::from(ev.bounds.size.height) * 0.5;
                                if f32::from(ev.event.position.y) >= mid_y {
                                    TabDropIndicator::AfterGroup(group_id)
                                } else {
                                    TabDropIndicator::BeforeGroup(group_id)
                                }
                            }
                        };
                        if drag_indicator != Some(next) {
                            dispatch_actions(
                                drag_move_provider.set_drag_indicator(Some(next)),
                                &drag_move_sink,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after =
                        matches!(drag_indicator, Some(TabDropIndicator::AfterGroup(_)));
                    dispatch_actions(
                        drop_provider.drop_on_group(
                            payload.clone(),
                            target_window_id,
                            group_id,
                            place_after,
                        ),
                        &drop_sink,
                        window,
                        cx,
                    );
                })
                .child(render_icon(chevron, 12.0, text_muted))
                .child(
                    div()
                        .w(ui_rem(8.0))
                        .h(ui_rem(8.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_color)
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(text_muted)
                        .child(count.to_string()),
                );

            if has_unread && is_collapsed {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .bg(accent),
                );
            }
            row
        },
    );

    wrap_with_vertical_drop_bars(
        row.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "tab tree branch renderer accepts tab metadata, sessions, pin/unread/indent flags, provider, drag indicator, view, theme, motion, and sink"
)]
fn render_tree_tab_branch(
    tab_id: TabId,
    tab_summary: Option<&TabSummary>,
    items: &[&ActiveSessionSummary],
    is_pinned: bool,
    tab_unread: bool,
    unread_sessions: &HashSet<pawsh_core::SessionId>,
    legacy_sessions: &HashSet<pawsh_core::SessionId>,
    indented: bool,
    provider: &Arc<dyn TabOrganizationProvider>,
    drag_indicator: Option<TabDropIndicator>,
    latency_snapshot: &LatencyUiSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    if items.is_empty() {
        if let Some(tab) = tab_summary {
            return render_plugin_tab_row(
                tab,
                is_pinned,
                tab_unread,
                indented,
                Some(provider),
                drag_indicator,
                view,
                theme,
                motion,
                sink,
            );
        }
        return div().into_any_element();
    }

    if items.len() == 1 {
        let item = items[0];
        let has_unread = tab_unread || unread_sessions.contains(&item.session_id);
        let is_legacy = is_active_session_legacy(item.session_id, legacy_sessions, view);
        return render_active_session_row(
            item,
            tab_summary,
            is_pinned,
            false,
            has_unread,
            is_legacy,
            indented,
            Some(provider),
            drag_indicator,
            latency_snapshot,
            view,
            theme,
            motion,
            sink,
        );
    }

    // Multi-pane tab: render parent tab node with right-click menu, drag-and-drop, and
    // indented split-pane leaf rows
    let tab_title = tab_summary.map_or_else(|| items[0].title.clone(), |t| t.title.clone());
    let focused_session_id = tab_summary
        .and_then(|t| t.focused_session_id)
        .or_else(|| items.first().map(|s| s.session_id));
    let tab_color_tag = tab_summary.and_then(|t| t.color_tag.clone());
    let custom_color = resolve_color_tag(tab_color_tag.as_deref(), theme);
    let is_active_tab = view.active_tab == tab_id;
    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    let select_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);
    let ctx_provider = Arc::clone(provider);
    let ctx_sink = Rc::clone(sink);
    let drag_move_provider = Arc::clone(provider);
    let drag_move_sink = Rc::clone(sink);
    let drop_provider = Arc::clone(provider);
    let drop_sink = Rc::clone(sink);
    let hover_bg = ct.control_hover;

    let tab_title_fg = if is_active_tab {
        ct.text
    } else {
        ct.text_muted
    };
    let tab_icon_fg = if is_active_tab {
        custom_color.unwrap_or(theme.accent)
    } else {
        ct.text_muted
    };
    let radius_sm = ct.radius_sm;
    let tab_key = tab_id.as_u64();
    let target_window_id = view.window_id;
    let drag_payload = TabDragPayload::Tab {
        source_window_id: target_window_id,
        tab_id,
        title: tab_title.clone(),
        color: tab_color_tag,
        pinned: is_pinned,
    };
    let preview_accent = custom_color.unwrap_or(theme.accent);
    let preview_bg = ct.popover_bg;
    let preview_fg = ct.text;
    let preview_border = preview_accent.alpha(0.65);
    let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
    let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

    let count_text = format!("{}×", items.len());
    let text_muted = ct.text_muted;
    let accent = theme.accent;
    let row_py = view.density().sidebar_row_py;
    let header_row = with_hover_motion(
        ("ssh-sess-tree-tab-hover", tab_key),
        true,
        &motion,
        move |hover_t| {
            let mut row = div()
                .id(("ssh-sess-tree-tab", tab_key))
                .mx(ui_rem(8.0))
                .px(ui_rem(7.0))
                .py(ui_rem(row_py))
                .rounded(ui_rem(radius_sm))
                .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    if !is_pinned {
                        mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
                    }
                })
                .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                    cx.stop_propagation();
                    dispatch_actions(
                        ctx_provider.open_tab_context_menu(
                            tab_id,
                            focused_session_id,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                        ),
                        &ctx_sink,
                        window,
                        cx,
                    );
                })
                .on_click(move |_, window, cx| {
                    select_sink(HostAction::SelectTab(tab_id), window, cx);
                })
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let label = match payload {
                        TabDragPayload::Tab { title, .. } => title.clone(),
                        TabDragPayload::Group { name, .. } => name.clone(),
                    };
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| SidebarTabDragPreview {
                        label: SharedString::from(label),
                        accent: preview_accent,
                        bg: preview_bg,
                        fg: preview_fg,
                        border: preview_border,
                        is_group: false,
                        count: None,
                        workspace_hub: hub,
                        detach_label: detach,
                        dock_label: dock,
                    })
                })
                .can_drop(|value, _, _| value.is::<TabDragPayload>())
                .on_drag_move::<TabDragPayload>(
                    move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        if let TabDragPayload::Tab {
                            tab_id: dragged, ..
                        } = ev.drag(cx)
                            && *dragged == tab_id
                        {
                            return;
                        }
                        let mid_y =
                            f32::from(ev.bounds.origin.y) + f32::from(ev.bounds.size.height) * 0.5;
                        let next = if f32::from(ev.event.position.y) >= mid_y {
                            TabDropIndicator::AfterTab(tab_id)
                        } else {
                            TabDropIndicator::BeforeTab(tab_id)
                        };
                        if drag_indicator != Some(next) {
                            dispatch_actions(
                                drag_move_provider.set_drag_indicator(Some(next)),
                                &drag_move_sink,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after = matches!(drag_indicator, Some(TabDropIndicator::AfterTab(_)));
                    dispatch_actions(
                        drop_provider.drop_on_tab(
                            payload.clone(),
                            target_window_id,
                            tab_id,
                            place_after,
                        ),
                        &drop_sink,
                        window,
                        cx,
                    );
                });

            if let Some(color) = custom_color {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(color),
                );
            }
            row = row
                .child(render_icon(IconName::SplitHorizontal, 12.0, tab_icon_fg))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(if is_active_tab {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(tab_title_fg)
                        .truncate()
                        .child(tab_title),
                );
            if is_pinned {
                row = row.child(render_icon(IconName::Pin, 10.5, preview_accent));
            }
            row = row.child(
                div()
                    .text_size(ui_rem(10.0))
                    .text_color(text_muted)
                    .child(count_text),
            );
            if tab_unread {
                row = row.child(
                    div()
                        .w(ui_rem(6.0))
                        .h(ui_rem(6.0))
                        .rounded_full()
                        .bg(accent),
                );
            }
            row
        },
    );

    let header = wrap_with_vertical_drop_bars(
        header_row.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    );

    let mut container = div().flex().flex_col().gap(ui_rem(1.0)).child(header);
    let mut panes = div()
        .ml(ui_rem(14.0))
        .pl(ui_rem(4.0))
        .border_l_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(ui_rem(1.0));
    for &item in items {
        let has_unread = unread_sessions.contains(&item.session_id);
        let is_legacy = is_active_session_legacy(item.session_id, legacy_sessions, view);
        panes = panes.child(render_active_session_row(
            item,
            tab_summary,
            is_pinned,
            true,
            has_unread,
            is_legacy,
            true,
            Some(provider),
            drag_indicator,
            latency_snapshot,
            view,
            theme,
            motion,
            sink,
        ));
    }
    container = container.child(panes);
    container.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "plugin tab row renderer accepts tab summary, pin/unread/indent flags, provider, drag indicator, view, theme, motion, and sink"
)]
fn render_plugin_tab_row(
    tab: &TabSummary,
    is_pinned: bool,
    has_unread: bool,
    indented: bool,
    tab_org_provider: Option<&Arc<dyn TabOrganizationProvider>>,
    drag_indicator: Option<TabDropIndicator>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let tab_id = tab.id;
    let tab_key = tab_id.as_u64();
    let grp = SharedString::from(format!("ssh-ptab-g-{tab_key:x}"));
    let dot = resolve_color_tag(tab.color_tag.as_deref(), theme)
        .unwrap_or_else(|| status_dot_color(&tab.connection_state, theme));

    let select_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);

    let row_icon: IconSource = tab
        .icon_path
        .clone()
        .map_or_else(|| IconName::AppWindow.into(), IconSource::new);

    let mut row = ListRow::new(("ssh-ptab-row", tab_key), tab.title.clone(), ct)
        .icon(row_icon)
        .status_color(dot)
        .selected(tab.is_active)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            select_sink(HostAction::SelectTab(tab_id), window, cx);
        });
    if is_pinned {
        row = row.trailing(render_icon(IconName::Pin, 11.0, dot));
    }

    let mut wrapper = div()
        .id(("ssh-ptab-wrap", tab_key))
        .group(grp.clone())
        .relative()
        .mx(ui_rem(6.0))
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            if !is_pinned {
                mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
            }
        })
        .child(row);

    if !is_pinned {
        let action_pill = div()
            .px(ui_rem(2.0))
            .py(ui_rem(2.0))
            .rounded(ui_rem(ct.radius_sm))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.control_shadow())
            .flex()
            .flex_row()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new(("ssh-ptab-close", tab_key), IconName::Close, ct)
                    .variant(ButtonVariant::Ghost)
                    .danger_hover(true)
                    .box_size(22.0)
                    .icon_size(ICON_SM)
                    .tooltip(view.msg(SshKey::TooltipCloseSession))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        close_sink(HostAction::CloseTab(tab_id), window, cx);
                    }),
            );
        wrapper = wrapper.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(ui_rem(6.0))
                .flex()
                .items_center()
                .invisible()
                .group_hover(grp, Styled::visible)
                .child(action_pill),
        );
    }

    if has_unread {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(ui_rem(8.0))
                .left(ui_rem(if indented { 4.0 } else { 10.0 }))
                .w(ui_rem(5.0))
                .h(ui_rem(5.0))
                .rounded_full()
                .bg(theme.accent),
        );
    }

    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    if let Some(provider) = tab_org_provider {
        let ctx_provider = Arc::clone(provider);
        let ctx_sink = Rc::clone(sink);
        let drag_move_provider = Arc::clone(provider);
        let drag_move_sink = Rc::clone(sink);
        let drop_provider = Arc::clone(provider);
        let drop_sink = Rc::clone(sink);
        let focused_sid = tab.focused_session_id;
        let target_window_id = view.window_id;
        let drag_payload = TabDragPayload::Tab {
            source_window_id: target_window_id,
            tab_id,
            title: tab.title.clone(),
            color: tab.color_tag.clone(),
            pinned: is_pinned,
        };
        let preview_bg = ct.popover_bg;
        let preview_fg = ct.text;
        let preview_border = dot.alpha(0.65);
        let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
            .services
            .get::<Arc<dyn WorkspaceHub>>()
            .map(|outer| Arc::clone(&*outer));
        let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
        let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

        wrapper = wrapper
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                dispatch_actions(
                    ctx_provider.open_tab_context_menu(
                        tab_id,
                        focused_sid,
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                    ),
                    &ctx_sink,
                    window,
                    cx,
                );
            })
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let label = match payload {
                    TabDragPayload::Tab { title, .. } => title.clone(),
                    TabDragPayload::Group { name, .. } => name.clone(),
                };
                let hub = preview_hub.clone();
                let detach = detach_label.clone();
                let dock = dock_label.clone();
                cx.new(|_| SidebarTabDragPreview {
                    label: SharedString::from(label),
                    accent: dot,
                    bg: preview_bg,
                    fg: preview_fg,
                    border: preview_border,
                    is_group: false,
                    count: None,
                    workspace_hub: hub,
                    detach_label: detach,
                    dock_label: dock,
                })
            })
            .can_drop(|value, _, _| value.is::<TabDragPayload>())
            .on_drag_move::<TabDragPayload>(
                move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
                    if !ev.bounds.contains(&ev.event.position) {
                        return;
                    }
                    if let TabDragPayload::Tab {
                        tab_id: dragged, ..
                    } = ev.drag(cx)
                        && *dragged == tab_id
                    {
                        return;
                    }
                    let mid_y =
                        f32::from(ev.bounds.origin.y) + f32::from(ev.bounds.size.height) * 0.5;
                    let next = if f32::from(ev.event.position.y) >= mid_y {
                        TabDropIndicator::AfterTab(tab_id)
                    } else {
                        TabDropIndicator::BeforeTab(tab_id)
                    };
                    if drag_indicator != Some(next) {
                        dispatch_actions(
                            drag_move_provider.set_drag_indicator(Some(next)),
                            &drag_move_sink,
                            window,
                            cx,
                        );
                    }
                },
            )
            .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                let place_after = matches!(drag_indicator, Some(TabDropIndicator::AfterTab(_)));
                dispatch_actions(
                    drop_provider.drop_on_tab(
                        payload.clone(),
                        target_window_id,
                        tab_id,
                        place_after,
                    ),
                    &drop_sink,
                    window,
                    cx,
                );
            });
    }

    wrap_with_vertical_drop_bars(
        wrapper.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "active session row renderer accepts session/tab summaries, display flags, provider, drag indicator, view, theme, motion, and sink"
)]
fn render_active_session_row(
    item: &ActiveSessionSummary,
    tab_summary: Option<&TabSummary>,
    is_pinned: bool,
    is_multi_pane_child: bool,
    has_unread: bool,
    is_legacy: bool,
    indented: bool,
    tab_org_provider: Option<&Arc<dyn TabOrganizationProvider>>,
    drag_indicator: Option<TabDropIndicator>,
    latency_snapshot: &LatencyUiSnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let pane_key = item.pane_id.as_u64();
    let grp = SharedString::from(format!("ssh-sess-g-{pane_key:x}"));
    let is_ssh = item.transport_id == SSH_TRANSPORT_ID;
    let custom_color = if is_multi_pane_child {
        None
    } else {
        tab_summary
            .and_then(|t| t.color_tag.as_deref())
            .and_then(|tag| resolve_color_tag(Some(tag), theme))
    };
    let dot = custom_color.unwrap_or_else(|| status_dot_color(&item.connection_state, theme));

    let tab_id = item.tab_id;
    let pane_id = item.pane_id;
    let session_id = item.session_id;
    let session_title = item.title.clone();
    let focus_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let mid_close_sink = Rc::clone(sink);
    let sftp_sink = Rc::clone(sink);
    let tunnels_sink = Rc::clone(sink);
    let peers = SidebarPeerVisibility::from_view(view);
    let allow_close = is_multi_pane_child || !is_pinned;

    let mut action_pill = div()
        .px(ui_rem(2.0))
        .py(ui_rem(2.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.control_shadow())
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if is_ssh && peers.show_sftp {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-sftp", pane_key), IconName::FolderSync, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipOpenSftp))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    sftp_sink(
                        ACTIONS.message(SshUiMessage::OpenSftpForSession {
                            session_id: Some(session_id),
                            title: format!("SFTP · {session_title}"),
                        }),
                        window,
                        cx,
                    );
                }),
        );
    }

    if is_ssh && peers.show_tunnels {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-tunnels", pane_key), IconName::Route, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipOpenTunnels))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    tunnels_sink(
                        ACTIONS.message(SshUiMessage::OpenTunnelsView {
                            session_id: Some(session_id),
                        }),
                        window,
                        cx,
                    );
                }),
        );
    }

    if allow_close {
        action_pill = action_pill.child(
            IconButton::new(("ssh-sess-close", pane_key), IconName::Close, ct)
                .variant(ButtonVariant::Ghost)
                .danger_hover(true)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(SshKey::TooltipCloseSession))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    close_sink(HostAction::ClosePane(pane_id), window, cx);
                }),
        );
    }

    let has_hover_actions = peers.has_ssh_session_hover_actions(is_ssh, allow_close);
    let row_icon: IconSource = item.icon_path.clone().map_or_else(
        || transport_fallback_icon(&item.transport_id).into(),
        IconSource::new,
    );
    let mut row = ListRow::new(("ssh-sess-row", pane_key), item.title.clone(), ct)
        .subtitle(item.subtitle.clone())
        .icon(row_icon)
        .status_color(dot)
        .selected(item.is_active)
        .compact(true)
        .motion(motion)
        .on_click(move |window, cx| {
            focus_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
        });

    let proto_badge = transport_badge_label(&item.transport_id);
    let latency_sample = is_ssh
        .then(|| latency_snapshot.for_session(item.session_id))
        .flatten();
    let show_pin = is_pinned && !is_multi_pane_child;
    if show_pin || is_legacy || latency_sample.is_some() || proto_badge.is_some() {
        let mut trailing = div().flex().items_center().gap(ui_rem(4.0));
        if show_pin {
            trailing = trailing.child(render_icon(
                IconName::Pin,
                11.0,
                custom_color.unwrap_or(theme.accent),
            ));
        }
        if is_legacy {
            trailing = trailing.child(render_legacy_compat_badge(view));
        }
        if let Some(sample) = latency_sample {
            trailing = trailing.child(render_latency_badge(
                ("ssh-sess-rtt", pane_key),
                sample,
                LatencyBadgeVariant::Sidebar,
                view,
                motion,
                None,
            ));
        } else if let Some(badge) = proto_badge {
            trailing = trailing.child(render_quiet_meta_label(badge, false, ct));
        }
        row = row.trailing(trailing);
    }

    let mut wrapper = div()
        .id(("ssh-sess-wrap", pane_key))
        .group(grp.clone())
        .relative()
        .mx(ui_rem(6.0))
        .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
            cx.stop_propagation();
            if allow_close {
                mid_close_sink(HostAction::ClosePane(pane_id), window, cx);
            }
        })
        .child(row);

    if has_hover_actions {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(ui_rem(6.0))
                .flex()
                .items_center()
                .invisible()
                .group_hover(grp, Styled::visible)
                .child(action_pill),
        );
    }

    if has_unread {
        wrapper = wrapper.child(
            div()
                .absolute()
                .top(ui_rem(8.0))
                .left(ui_rem(if indented { 4.0 } else { 10.0 }))
                .w(ui_rem(5.0))
                .h(ui_rem(5.0))
                .rounded_full()
                .bg(theme.accent),
        );
    }

    if let Some(provider) = tab_org_provider {
        let ctx_provider = Arc::clone(provider);
        let ctx_sink = Rc::clone(sink);
        wrapper = wrapper.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            dispatch_actions(
                ctx_provider.open_tab_context_menu(
                    tab_id,
                    Some(session_id),
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                ),
                &ctx_sink,
                window,
                cx,
            );
        });

        if !is_multi_pane_child {
            let drag_move_provider = Arc::clone(provider);
            let drag_move_sink = Rc::clone(sink);
            let drop_provider = Arc::clone(provider);
            let drop_sink = Rc::clone(sink);
            let target_window_id = view.window_id;
            let drag_payload = TabDragPayload::Tab {
                source_window_id: target_window_id,
                tab_id,
                title: tab_summary.map_or_else(|| item.title.clone(), |t| t.title.clone()),
                color: tab_summary.and_then(|t| t.color_tag.clone()),
                pinned: is_pinned,
            };
            let preview_accent = custom_color.unwrap_or(theme.accent);
            let preview_bg = ct.popover_bg;
            let preview_fg = ct.text;
            let preview_border = preview_accent.alpha(0.65);
            let preview_hub: Option<Arc<dyn WorkspaceHub>> = view
                .services
                .get::<Arc<dyn WorkspaceHub>>()
                .map(|outer| Arc::clone(&*outer));
            let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
            let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));

            wrapper = wrapper
                .on_drag(drag_payload, move |payload, _, _, cx| {
                    let label = match payload {
                        TabDragPayload::Tab { title, .. } => title.clone(),
                        TabDragPayload::Group { name, .. } => name.clone(),
                    };
                    let hub = preview_hub.clone();
                    let detach = detach_label.clone();
                    let dock = dock_label.clone();
                    cx.new(|_| SidebarTabDragPreview {
                        label: SharedString::from(label),
                        accent: preview_accent,
                        bg: preview_bg,
                        fg: preview_fg,
                        border: preview_border,
                        is_group: false,
                        count: None,
                        workspace_hub: hub,
                        detach_label: detach,
                        dock_label: dock,
                    })
                })
                .can_drop(|value, _, _| value.is::<TabDragPayload>())
                .on_drag_move::<TabDragPayload>(
                    move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        if let TabDragPayload::Tab {
                            tab_id: dragged, ..
                        } = ev.drag(cx)
                            && *dragged == tab_id
                        {
                            return;
                        }
                        let mid_y =
                            f32::from(ev.bounds.origin.y) + f32::from(ev.bounds.size.height) * 0.5;
                        let next = if f32::from(ev.event.position.y) >= mid_y {
                            TabDropIndicator::AfterTab(tab_id)
                        } else {
                            TabDropIndicator::BeforeTab(tab_id)
                        };
                        if drag_indicator != Some(next) {
                            dispatch_actions(
                                drag_move_provider.set_drag_indicator(Some(next)),
                                &drag_move_sink,
                                window,
                                cx,
                            );
                        }
                    },
                )
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    let place_after = matches!(drag_indicator, Some(TabDropIndicator::AfterTab(_)));
                    dispatch_actions(
                        drop_provider.drop_on_tab(
                            payload.clone(),
                            target_window_id,
                            tab_id,
                            place_after,
                        ),
                        &drop_sink,
                        window,
                        cx,
                    );
                });
        }
    }

    let is_drop_before =
        !is_multi_pane_child && drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after =
        !is_multi_pane_child && drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    wrap_with_vertical_drop_bars(
        wrapper.into_any_element(),
        is_drop_before,
        is_drop_after,
        theme.accent,
    )
}

fn wrap_with_vertical_drop_bars(
    child: AnyElement,
    before: bool,
    after: bool,
    accent: Hsla,
) -> AnyElement {
    if !before && !after {
        return child;
    }
    let mut wrap = div().relative().w_full().child(child);
    if before {
        wrap = wrap.child(
            div()
                .absolute()
                .top(ui_rem(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(ui_rem(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    if after {
        wrap = wrap.child(
            div()
                .absolute()
                .bottom(ui_rem(-1.5))
                .left(ui_rem(10.0))
                .right(ui_rem(10.0))
                .h(ui_rem(2.5))
                .rounded_full()
                .bg(accent),
        );
    }
    wrap.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "saved/imported profile row renderer accepts profile, source/sync flags, hover group, view, theme, motion, and sink"
)]
fn render_profile_row(
    profile: &Arc<SshProfile>,
    is_imported: bool,
    sync_enabled: bool,
    grp: SharedString,
    indent_depth: usize,
    in_folder_tree: bool,
    latency: Option<&SessionLatencySample>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let key = profile.id.as_u64();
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
        .gap(ui_rem(4.0))
        .flex_shrink_0();
    let mut has_trailing = false;

    if !is_imported && profile.favorite {
        has_trailing = true;
        let fav_hover_bg = theme.control_hover_bg;
        let fav_active_bg = theme.control_active_bg;
        let fav_tip = view.msg(SshKey::TooltipFavoriteRemove);
        let comp_copy = *ct;
        let warn_fg = theme.warning;
        trailing = trailing.child(with_hover_motion(
            ("ssh-sav-fav-hover", key),
            true,
            &motion,
            move |hover_t| {
                div()
                    .id(("ssh-sav-fav", key))
                    .w(ui_rem(18.0))
                    .h(ui_rem(18.0))
                    .rounded(ui_rem(4.0))
                    .bg(lerp_hsla(
                        gpui_kit::transparent_black(),
                        fav_hover_bg,
                        hover_t,
                    ))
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
                            ACTIONS.message(SshUiMessage::ToggleProfileFavorite(p_fav_id.clone())),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(IconName::Star, 12.5, warn_fg))
            },
        ));
    }

    if profile.legacy_compatibility {
        has_trailing = true;
        trailing = trailing.child(render_legacy_compat_badge(view));
    }

    if let Some(env) = profile.environment.as_ref().filter(|e| e.enabled) {
        has_trailing = true;
        let (env_fg, env_bg) = resolve_env_pill_colors(env, theme);
        trailing = trailing.child(
            div()
                .flex_shrink_0()
                .max_w(ui_rem(72.0))
                .px(ui_rem(5.0))
                .py(ui_rem(1.0))
                .rounded(ui_rem(4.0))
                .bg(env_bg)
                .text_size(ui_rem(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(env_fg)
                .whitespace_nowrap()
                .truncate()
                .child(env.effective_label().to_string()),
        );
    }

    if let Some(sample) = latency {
        has_trailing = true;
        trailing = trailing.child(render_latency_badge(
            ("ssh-prof-rtt", key),
            sample,
            LatencyBadgeVariant::Sidebar,
            view,
            motion,
            None,
        ));
    }

    if !is_imported && profile.sync_with_ssh_config && profile.ssh_config_alias.is_some() {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(".ssh", true, ct));
    }

    if !in_folder_tree
        && let Some(group) = &profile.group
        && !group.trim().is_empty()
    {
        has_trailing = true;
        trailing = trailing.child(render_quiet_meta_label(group.clone(), false, ct));
    }

    let edit_tip = if is_imported {
        view.msg(SshKey::TooltipCloneHost)
    } else {
        view.msg(SshKey::TooltipEditHost)
    };

    let mut action_pill = div()
        .px(ui_rem(2.0))
        .py(ui_rem(1.5))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.popover_bg)
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.control_shadow())
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if !is_imported {
        if profile.totp.as_ref().is_some_and(|t| t.enabled) {
            let totp_sink = Rc::clone(sink);
            let p_totp = Arc::clone(profile);
            action_pill = action_pill.child(
                IconButton::new(("ssh-sav-pill-totp", key), IconName::ShieldCheck, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(20.0)
                    .icon_size(12.0)
                    .tooltip(view.msg(SshKey::TooltipOpenTotp))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        totp_sink(
                            ACTIONS.message(SshUiMessage::OpenTotpViewer(Arc::clone(&p_totp))),
                            window,
                            cx,
                        );
                    }),
            );
        }
        let fav_tip = if profile.favorite {
            view.msg(SshKey::TooltipFavoriteRemove)
        } else {
            view.msg(SshKey::TooltipFavoriteAdd)
        };
        let move_sink = Rc::clone(sink);
        let p_move = Arc::clone(profile);
        action_pill = action_pill
            .child(
                IconButton::new(("ssh-sav-pill-fav", key), IconName::Star, ct)
                    .variant(ButtonVariant::Ghost)
                    .active(profile.favorite)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(fav_tip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        pill_fav_sink(
                            ACTIONS.message(SshUiMessage::ToggleProfileFavorite(
                                p_pill_fav_id.clone(),
                            )),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                IconButton::new(("ssh-sav-move-folder", key), IconName::Folder, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(21.0)
                    .icon_size(13.0)
                    .tooltip(view.msg(SshKey::TooltipMoveToFolder))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cx.stop_propagation();
                        move_sink(
                            ACTIONS
                                .message(SshUiMessage::OpenMoveToFolderModal(Arc::clone(&p_move))),
                            window,
                            cx,
                        );
                    }),
            );
    }

    let peers = SidebarPeerVisibility::from_view(view);
    if peers.show_split {
        action_pill = action_pill.child(
            IconButton::new((split_ns, key), IconName::SplitHorizontal, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(21.0)
                .icon_size(13.0)
                .tooltip(view.msg(SshKey::TooltipConnectSplit))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    split_sink(
                        ACTIONS.message(SshUiMessage::ConnectProfileInSplit(Arc::clone(&p_split))),
                        window,
                        cx,
                    );
                }),
        );
    }

    action_pill = action_pill.child(
        IconButton::new((edit_ns, key), IconName::Edit, ct)
            .variant(ButtonVariant::Ghost)
            .box_size(21.0)
            .icon_size(13.0)
            .tooltip(edit_tip)
            .motion(motion)
            .on_click(move |window, cx| {
                cx.stop_propagation();
                edit_sink(
                    ACTIONS.message(SshUiMessage::OpenEditHostModal(Arc::clone(&p_edit))),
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
                .box_size(21.0)
                .icon_size(13.0)
                .tooltip(view.msg(SshKey::TooltipDeleteHost))
                .motion(motion)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    del_sink(
                        ACTIONS.message(SshUiMessage::DeleteProfile(p_del_id.clone())),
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
        .right(ui_rem(6.0))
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
                ACTIONS.message(SshUiMessage::ConnectProfile(Arc::clone(&p_click))),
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

    let indent_px = (indent_depth.min(5) as f32) * 12.0;
    let mut wrapper = div()
        .id((
            if is_imported {
                "ssh-imp-wrap"
            } else {
                "ssh-sav-wrap"
            },
            key,
        ))
        .group(grp)
        .relative()
        .ml(ui_rem(6.0 + indent_px))
        .mr(ui_rem(6.0))
        .child(row)
        .child(actions);

    if !is_imported {
        let drag_payload = SshHostDragPayload {
            profile_id: profile.id.clone(),
            host_name: profile.display_name(),
            current_folder: normalize_optional_folder_path(profile.group.as_deref()),
        };
        let preview_accent = tag_color.unwrap_or(theme.accent);
        let preview_bg = ct.popover_bg;
        let preview_fg = ct.text;
        let preview_muted = ct.text_muted;
        let preview_border = preview_accent.alpha(0.75);
        wrapper = wrapper.on_drag(drag_payload, move |payload, _, _, cx| {
            let label = SharedString::from(payload.host_name.clone());
            let folder_hint = payload
                .current_folder
                .as_ref()
                .map(|f| SharedString::from(f.clone()));
            cx.new(|_| SshHostDragPreview {
                label,
                folder_hint,
                accent: preview_accent,
                bg: preview_bg,
                fg: preview_fg,
                muted_fg: preview_muted,
                border: preview_border,
            })
        });
    }

    wrapper.into_any_element()
}

fn resolve_env_pill_colors(env: &SshEnvironmentTag, theme: &ResolvedTheme) -> (Hsla, Hsla) {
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
        EnvironmentPreset::Production => (theme.danger, theme.danger_tint()),
        EnvironmentPreset::Staging => (theme.warning, theme.warning_tint()),
        EnvironmentPreset::Development => (
            theme.success,
            theme.success.alpha(if is_light { 0.12 } else { 0.16 }),
        ),
        EnvironmentPreset::Testing => (theme.accent, theme.accent_subtle_bg),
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
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let add_sink = Rc::clone(sink);
    let import_sink = Rc::clone(sink);
    div()
        .mx(ui_rem(8.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            EmptyState::new(view.msg(SshKey::SidebarEmptyTitle), ct)
                .icon(IconName::Server)
                .description(view.msg(SshKey::SidebarEmptySubtitle))
                .action(view.msg(SshKey::SidebarAddHost), move |window, cx| {
                    add_sink(ACTIONS.message(SshUiMessage::OpenNewHostModal), window, cx);
                })
                .motion(motion),
        )
        .child(
            Button::new(
                "ssh-sidebar-empty-import",
                view.msg(SshKey::SidebarImportHosts),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileInput)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                import_sink(ACTIONS.message(SshUiMessage::OpenHostImporter), window, cx);
            }),
        )
}

fn render_empty_connections_state(
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let menu_sink = Rc::clone(sink);
    let import_sink = Rc::clone(sink);
    div()
        .mx(ui_rem(8.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            EmptyState::new(view.msg(SshKey::SidebarConnectionsEmptyTitle), ct)
                .icon(IconName::Server)
                .action(
                    view.msg(SshKey::SidebarNewConnectionBtn),
                    move |window, cx| {
                        menu_sink(
                            ACTIONS.message(SshUiMessage::ToggleNewConnectionMenu),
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
                view.msg(SshKey::SidebarImportHosts),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FileInput)
            .full_width()
            .motion(motion)
            .on_click(move |window, cx| {
                import_sink(ACTIONS.message(SshUiMessage::OpenHostImporter), window, cx);
            }),
        )
}

fn render_empty_provider_state(
    meta: &ConnectionProviderMeta,
    title: &SharedString,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let icon: IconSource = meta
        .icon_path
        .as_ref()
        .map_or_else(|| IconName::Terminal.into(), |p| IconSource::new(p.clone()));
    let mut empty = EmptyState::new(view.fmt(SshKey::provider_empty_title(title.as_ref())), ct)
        .icon(icon)
        .motion(motion);

    if let Some(ref create_cmd) = meta.primary_create_command {
        let create_sink = Rc::clone(sink);
        let cmd = create_cmd.clone();
        empty = empty.action(
            view.fmt(SshKey::provider_empty_action(title.as_ref())),
            move |window, cx| {
                create_sink(HostAction::InvokeCommand(cmd.clone()), window, cx);
            },
        );
    }

    div().mx(ui_rem(8.0)).child(empty)
}

fn render_zero_match_state(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Div {
    let ct = &view.theme.components;
    let mut box_el = div()
        .mx(ui_rem(10.0))
        .mt(ui_rem(4.0))
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            EmptyState::new(view.fmt(SshKey::no_matches(query)), ct)
                .icon(IconName::Search)
                .motion(motion),
        );

    let direct_entries = collect_direct_connect_entries(query, type_filter, view);
    for (idx, entry) in direct_entries.into_iter().enumerate() {
        let qc_sink = Rc::clone(sink);
        let target_click = entry.target.clone();
        let icon: IconSource = entry
            .icon_path
            .map_or_else(|| IconName::Zap.into(), IconSource::new);
        box_el = box_el.child(
            Button::new(("ssh-sidebar-quick-connect-match", idx), entry.title, ct)
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(icon)
                .full_width()
                .motion(motion)
                .on_click(move |window, cx| {
                    qc_sink(
                        ACTIONS.message(SshUiMessage::ConnectSessionTarget(target_click.clone())),
                        window,
                        cx,
                    );
                }),
        );
    }

    box_el
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use pawsh_core::SessionTarget;

    fn make_entry(
        provider_id: &str,
        transport_id: &str,
        title: &str,
        subtitle: &str,
        badge: Option<&str>,
    ) -> QuickConnectEntry {
        let mut target = SessionTarget::local_default();
        target.transport_id = transport_id.to_string();
        target.label = title.to_string();
        QuickConnectEntry {
            id: format!("{provider_id}:{title}"),
            provider_id: provider_id.to_string(),
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            badge: badge.map(ToString::to_string),
            icon_path: None,
            color_tag: None,
            favorite: false,
            is_direct: false,
            target,
            edit_command: None,
            delete_command: None,
        }
    }

    #[test]
    fn homogeneous_docker_badges_are_hidden_while_mixed_or_remote_badges_remain() {
        let uniform = vec![
            make_entry(
                "containers",
                "docker",
                "firstfractal-dashboard",
                "firstfractal-dashboard · cc5bbb123456",
                Some("Docker"),
            ),
            make_entry(
                "containers",
                "docker",
                "video-studio-web-1",
                "video-studio:local · a6f5526c7e12",
                Some("Docker"),
            ),
        ];
        assert!(is_section_badge_homogeneous(&uniform));
        assert!(!should_show_sidebar_badge(
            "Docker",
            "firstfractal-dashboard",
            "Containers",
            "Containers",
            true
        ));

        let mixed = vec![
            make_entry(
                "containers",
                "docker",
                "web-1",
                "nginx:latest · 112233445566",
                Some("Docker"),
            ),
            make_entry(
                "containers",
                "podman",
                "cache-1",
                "redis:7 · aabbccddeeff",
                Some("Podman"),
            ),
        ];
        assert!(!is_section_badge_homogeneous(&mixed));
        assert!(should_show_sidebar_badge(
            "Podman",
            "cache-1",
            "Containers",
            "Containers",
            false
        ));

        // Remote container badges and Logs badges always remain visible for context
        assert!(should_show_sidebar_badge(
            "Docker · prod-eu",
            "gateway @ prod-eu",
            "Containers",
            "Containers",
            true
        ));
        assert!(should_show_sidebar_badge(
            "Docker Logs",
            "api-1",
            "Containers",
            "Containers",
            true
        ));

        // Redundant protocol/title badges are suppressed
        assert!(!should_show_sidebar_badge(
            "tmux -CC",
            "tmux -CC (main)",
            "Terminal Multiplexer",
            "Mux",
            false
        ));
        assert!(!should_show_sidebar_badge(
            "Mux",
            "Pawsh Mux (main)",
            "Terminal Multiplexer",
            "Mux",
            false
        ));
        assert!(!should_show_sidebar_badge(
            "Mosh",
            "edge-roam",
            "Mosh Hosts",
            "Mosh",
            false
        ));
    }

    #[test]
    fn sidebar_subtitles_strip_redundant_container_hashes_and_default_mosh_ports() {
        let same_name = make_entry(
            "containers",
            "docker",
            "firstfractal-dashboard",
            "firstfractal-dashboard · cc5bbb123456",
            Some("Docker"),
        );
        assert_eq!(
            format_sidebar_entry_subtitle(&same_name).as_deref(),
            Some("cc5bbb12")
        );

        let image_tag = make_entry(
            "containers",
            "docker",
            "video-studio-postgres-1",
            "postgres:18-alpine · 9971e8eb1234",
            Some("Docker"),
        );
        assert_eq!(
            format_sidebar_entry_subtitle(&image_tag).as_deref(),
            Some("postgres:18-alpine")
        );

        let remote_container = make_entry(
            "containers",
            "docker",
            "gateway @ prod-eu",
            "prod-eu · envoy:1.30 · abcdef123456",
            Some("Docker · prod-eu"),
        );
        assert_eq!(
            format_sidebar_entry_subtitle(&remote_container).as_deref(),
            Some("prod-eu · envoy:1.30")
        );

        let mosh_default = make_entry(
            "mosh",
            "mosh",
            "edge-roam",
            "ops@198.51.100.24 · UDP 60000:61000",
            Some("Mosh"),
        );
        assert_eq!(
            format_sidebar_entry_subtitle(&mosh_default).as_deref(),
            Some("ops@198.51.100.24")
        );

        let mosh_custom = make_entry(
            "mosh",
            "mosh",
            "custom-roam",
            "ops@198.51.100.24 · UDP 60001:60010",
            Some("Mosh"),
        );
        assert_eq!(
            format_sidebar_entry_subtitle(&mosh_custom).as_deref(),
            Some("ops@198.51.100.24 · UDP 60001:60010")
        );
    }

    #[test]
    fn sidebar_peer_visibility_hides_disabled_sftp_tunnels_and_split_chrome() {
        use pawsh_core::{I18nRegistry, Locale, PluginId, ThemeTone, WindowId};
        use pawsh_plugin_api::{
            CommandRegistry, PluginCapabilities, PluginCategory, PluginDescriptor, PluginManifest,
            PluginState, ServiceRegistry,
        };
        use pawsh_ui::{ActiveSessionsDisplay, TerminalSettings};

        let make_desc = |id: &'static str, state: PluginState| PluginDescriptor {
            manifest: PluginManifest {
                id: PluginId::from(id),
                name: id,
                version: "1.0.0",
                description: id,
                author: "test",
                category: PluginCategory::Transport,
                capabilities: PluginCapabilities::empty(),
                optional_dependencies: &[],
                enabled_by_default: true,
            },
            state,
            enabled: state == PluginState::Active,
            fault_reason: None,
        };

        let theme = ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let i18n = I18nRegistry::with_core_bundles(Locale::En).snapshot();
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();

        let eval = |descs: &[PluginDescriptor]| {
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: ActiveSessionsDisplay::default(),
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: gpui_kit::size(px(1024.0), px(720.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: descs,
                services: &services,
            };
            SidebarPeerVisibility::from_view(&view)
        };

        // Issue #7 exact scenario: SFTP enabled, SSH Tunnels disabled -> hide Tunnels, keep SFTP.
        let issue7 = eval(&[
            make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Active),
            make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Inactive),
            make_desc(PEER_SPLIT_PANES_PLUGIN_ID, PluginState::Active),
        ]);
        assert!(issue7.show_sftp);
        assert!(!issue7.show_tunnels);
        assert!(issue7.show_split);
        assert!(issue7.has_footer_peer_actions());
        assert!(issue7.has_ssh_session_hover_actions(true, false));

        // Both SFTP and Tunnels disabled -> omit left footer peer group and empty pinned hover pill.
        let both_off = eval(&[
            make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Inactive),
            make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Inactive),
            make_desc(PEER_SPLIT_PANES_PLUGIN_ID, PluginState::Inactive),
        ]);
        assert!(!both_off.show_sftp);
        assert!(!both_off.show_tunnels);
        assert!(!both_off.show_split);
        assert!(!both_off.has_footer_peer_actions());
        assert!(!both_off.has_ssh_session_hover_actions(true, false));
        assert!(both_off.has_ssh_session_hover_actions(true, true));

        // Faulted peer plugin is treated as inactive (hidden).
        let faulted = eval(&[
            make_desc(PEER_SFTP_PLUGIN_ID, PluginState::Faulted),
            make_desc(PEER_TUNNELS_PLUGIN_ID, PluginState::Active),
        ]);
        assert!(!faulted.show_sftp);
        assert!(faulted.show_tunnels);
        assert!(faulted.has_footer_peer_actions());
    }

    #[test]
    fn sidebar_popover_geometry_tracks_compact_quake_and_ui_scale() {
        use pawsh_core::{I18nRegistry, Locale, ThemeTone, WindowId};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_ui::{ActiveSessionsDisplay, ChromeLayoutState, TerminalSettings, UiDensity};

        let i18n = I18nRegistry::with_core_bundles(Locale::En).snapshot();
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();

        let eval = |theme: &Arc<ResolvedTheme>,
                    chrome_layout: ChromeLayoutState,
                    viewport: gpui_kit::Size<gpui_kit::Pixels>| {
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: ActiveSessionsDisplay::default(),
                chrome_layout,
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: viewport,
                active_overlay: None,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                reduce_motion: false,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            compute_sidebar_popover_geometry(264.0, 252.0, 420.0, &view)
        };

        // 1. Comfortable default: titlebar 38 + header 40 + 2 = 80
        let comfy = ResolvedTheme::core_default();
        let g_comfy = eval(
            &comfy,
            ChromeLayoutState::default(),
            gpui_kit::size(px(1200.0), px(800.0)),
        );
        assert!((g_comfy.top.0 * BASE_UI_REM_PX - 80.0).abs() < 0.01);
        assert!((g_comfy.width_design - 252.0).abs() < 0.01);

        // 2. Compact chrome + Compact density: titlebar 30 + header 34 + 2 = 66 (no 8px+ detachment)
        let compact_theme = Arc::new(comfy.with_density(UiDensity::Compact));
        let compact_chrome = ChromeLayoutState {
            compact_bars: true,
            ..ChromeLayoutState::default()
        };
        let g_compact = eval(
            &compact_theme,
            compact_chrome,
            gpui_kit::size(px(1200.0), px(800.0)),
        );
        assert!((g_compact.top.0 * BASE_UI_REM_PX - 66.0).abs() < 0.01);

        // 3. Quake mode with hidden tab bar: titlebar 0 + header 40 + 2 = 42 (no 38px detachment)
        let quake_chrome = ChromeLayoutState {
            quake_active: true,
            show_tab_bar: false,
            ..ChromeLayoutState::default()
        };
        let g_quake = eval(&comfy, quake_chrome, gpui_kit::size(px(1200.0), px(800.0)));
        assert!((g_quake.top.0 * BASE_UI_REM_PX - 42.0).abs() < 0.01);

        // 4. 2.0x UI scale on 1200x800 clamps list_max_h cleanly inside scaled viewport
        let scaled_theme = Arc::new(comfy.with_ui_scale(2.0));
        let g_scaled = eval(
            &scaled_theme,
            ChromeLayoutState::default(),
            gpui_kit::size(px(1200.0), px(800.0)),
        );
        assert!(g_scaled.list_max_h.0 * BASE_UI_REM_PX < 300.0);
        assert!(f32::from(g_scaled.left) >= 8.0);
    }

    #[gpui_kit::test]
    fn quick_connect_row_dispatches_per_entry_edit_and_delete_or_fallback_manage(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{Render, px, size};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_ui::{ActiveSessionsDisplay, ChromeLayoutState, MotionPolicy, TerminalSettings};
        use std::cell::RefCell;

        struct QcRowHarness {
            dispatched: Rc<RefCell<Vec<String>>>,
        }

        impl Render for QcRowHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ResolvedTheme::core_default();
                let motion = MotionPolicy::instant();
                let i18n =
                    pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
                let term = TerminalSettings::default();
                let commands = CommandRegistry::new();
                let services = ServiceRegistry::new();
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: pawsh_core::ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term,
                    active_sessions_display: ActiveSessionsDisplay::default(),
                    chrome_layout: ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(320.0), px(200.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let dispatched = Rc::clone(&self.dispatched);
                let sink: HostActionSink = Rc::new(move |action, _, _| {
                    if let HostAction::InvokeCommand(cmd) = action {
                        dispatched.borrow_mut().push(cmd.as_str().to_string());
                    }
                });
                let meta = ConnectionProviderMeta {
                    provider_id: "rdp".to_string(),
                    display_name: "RDP".to_string(),
                    short_name: "RDP".to_string(),
                    icon_path: None,
                    transport_schemes: vec!["rdp".to_string()],
                    primary_create_command: Some(CommandId::new("pawsh.rdp.open_connect")),
                    refresh_command: None,
                    priority: 26,
                    show_when_empty_in_filter: true,
                };
                let mut entry_with_cmds =
                    make_entry("rdp", "rdp", "Prod Win", "rdp://win:3389", Some("RDP"));
                entry_with_cmds.edit_command = Some(CommandId::new("pawsh.rdp:edit:p1"));
                entry_with_cmds.delete_command = Some(CommandId::new("pawsh.rdp:delete:p1"));
                let entry_fallback =
                    make_entry("rdp", "rdp", "Fallback", "rdp://fb:3389", Some("RDP"));

                div()
                    .w(px(300.0))
                    .flex()
                    .flex_col()
                    .child(render_quick_connect_row(
                        &entry_with_cmds,
                        &meta,
                        "RDP",
                        "RDP",
                        true,
                        &view,
                        &theme,
                        motion,
                        &sink,
                    ))
                    .child(render_quick_connect_row(
                        &entry_fallback,
                        &meta,
                        "RDP",
                        "RDP",
                        true,
                        &view,
                        &theme,
                        motion,
                        &sink,
                    ))
            }
        }

        let dispatched = Rc::new(RefCell::new(Vec::new()));
        let win = cx.open_window(size(px(320.0), px(200.0)), {
            let dispatched = Rc::clone(&dispatched);
            move |_, _| QcRowHarness { dispatched }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert!(dispatched.borrow().is_empty());
    }
}
