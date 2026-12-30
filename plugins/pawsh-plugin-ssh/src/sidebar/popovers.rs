//! Sidebar popovers (New Connection menu & Type Filter).

use super::collect_connection_create_actions;
use super::collect_sidebar_providers;
use super::default_ssh_provider_meta;
use super::resolve_provider_label;
use super::transport_fallback_icon;
use crate::OVERLAY_NEW_CONNECTION_MENU;
use crate::OVERLAY_TYPE_FILTER_MENU;
use crate::i18n::SshKey;
use crate::state::SshUiMessage;
use crate::state::SshUiState;
use crate::ui_plugin::ACTIONS;
use gpui_kit::AnyElement;
use gpui_kit::FontWeight;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::StatefulInteractiveElement;
use gpui_kit::Styled;
use gpui_kit::div;
use pawsh_plugin_api::ConnectionProviderMeta;
use pawsh_plugin_api::HostAction;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ui::BASE_UI_REM_PX;
use pawsh_ui::HostActionSink;
use pawsh_ui::IconName;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::Badge;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::Divider;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::IconSource;
use pawsh_ui::components::ListRow;
use pawsh_ui::components::Popover;
use pawsh_ui::motion::PopoverEdge;
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::render_icon;
use pawsh_ui::ui_rem;
use std::rc::Rc;

pub(super) struct SidebarPopoverGeometry {
    pub(super) left: gpui_kit::Pixels,
    pub(super) top: gpui_kit::Rems,
    pub(super) width_design: f32,
    pub(super) max_height_design: f32,
    pub(super) list_max_h: gpui_kit::Rems,
}

pub(super) fn compute_sidebar_popover_geometry(
    sidebar_width: f32,
    preferred_w: f32,
    max_h: f32,
    view: &WorkspaceRenderView<'_>,
) -> SidebarPopoverGeometry {
    let metrics = view.viewport_metrics();
    let (top_bar_h, bottom_bar_h) = if view.chrome_layout.titlebar_at_bottom() {
        (
            view.chrome_layout.status_bar_height(),
            view.chrome_layout.titlebar_height(),
        )
    } else {
        (
            view.chrome_layout.titlebar_height(),
            view.chrome_layout.status_bar_height(),
        )
    };
    let header_h = view.density().sidebar_header_h;
    let top_design = top_bar_h + header_h + 2.0;

    let width_rems = metrics.clamp_width_rems(preferred_w, 180.0, preferred_w, 16.0);
    let width_design = width_rems.0 * BASE_UI_REM_PX;
    let anchor_x_design = (sidebar_width - width_design - 8.0).max(8.0);
    let rect = metrics.clamp_anchored_rect(
        gpui_kit::point(
            metrics.scale.to_px(anchor_x_design),
            metrics.scale.to_px(top_design),
        ),
        gpui_kit::size(width_design, 140.0),
        top_bar_h,
        bottom_bar_h,
        8.0,
    );
    let max_h_rems = metrics.clamp_height_rems(max_h, 0.0, max_h, top_design + bottom_bar_h, 8.0);
    let max_height_design = (max_h_rems.0 * BASE_UI_REM_PX).max(80.0);
    let list_max_h_design = (max_height_design - 44.0).max(36.0);

    SidebarPopoverGeometry {
        left: rect.left,
        top: ui_rem(top_design),
        width_design: rect.width_design(),
        max_height_design,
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
        .max_height(geom.max_height_design)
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
        .max_height(geom.max_height_design)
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
