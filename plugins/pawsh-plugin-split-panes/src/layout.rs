//! Recursive binary split-pane layout renderer, 1px resizable dividers, focused pane accent
//! ring, conditional 24px pane header bar, titlebar split buttons, and tab pane-count badge.
//!
//! Uses zero-allocation GPUI tuple `ElementId`s (`(&'static str, u64)`) throughout so hot
//! layout trees avoid per-frame `format!()` string allocations.

use crate::i18n::{SplitPanesCmdKey, SplitPanesKey};
use crate::{
    CMD_BREAK_TO_TAB, CMD_EQUALIZE, CMD_FOCUS_DOWN, CMD_FOCUS_LEFT, CMD_FOCUS_RIGHT, CMD_FOCUS_UP,
    CMD_RESIZE_DOWN, CMD_RESIZE_LEFT, CMD_RESIZE_RIGHT, CMD_RESIZE_UP, CMD_ROTATE_CCW,
    CMD_ROTATE_CW, CMD_SPLIT_DOWN, CMD_SPLIT_RIGHT, CMD_SWAP_DOWN, CMD_SWAP_LEFT, CMD_SWAP_NEXT,
    CMD_SWAP_RIGHT, CMD_SWAP_UP,
};
use gpui_kit::{
    AnyElement, AppContext, Bounds, BoxShadow, Context, Empty, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, point, px, rgba,
};
use pawsh_core::{
    ConnectionState, ExtractedPane, LOCAL_TRANSPORT_ID, LayoutNode, PaneId, SessionId,
    SessionTarget, SpatialDirection, SplitDirection, TabId,
};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, PaneSlotRect, TabDragPayload, TabDragVisualMode,
    WorkspaceHub,
};
use pawsh_ui::components::{
    Badge, ButtonVariant, ControlSize, Icon, IconButton, IconSource, StatusDot, Tone,
};
use pawsh_ui::motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset, lerp_f32,
    lerp_hsla, with_hover_motion, with_motion_value,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ActiveSessionSummary, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, ResolvedTheme,
    TabSummary, WorkspaceRenderView, status_dot_color, status_label_shared,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Active drag state for a 1px split divider inside a specific tab and binary tree path.
#[derive(Clone, Debug)]
struct SplitDividerDrag {
    tab_id: TabId,
    path: Vec<bool>,
    direction: SplitDirection,
}

/// Invisible drag ghost so GPUI 0.3 `on_drag` / `on_drag_move` tracks live divider resizing
/// cleanly without drawing a floating preview card.
struct EmptyDragPreview;

impl Render for EmptyDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Floating translucent ghost preview displayed under the cursor while dragging a split pane header
/// to re-dock into another split zone, break out to a tab, or move across windows.
struct PaneDragPreview {
    label: SharedString,
    accent: Hsla,
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    detach_label: SharedString,
    dock_label: SharedString,
}

impl Render for PaneDragPreview {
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
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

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
                    .bg(self.accent.alpha(0.24))
                    .border_1()
                    .border_color(self.accent.alpha(0.45))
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

/// Computes a clamped split ratio in [`LayoutNode::MIN_RATIO`]..=[`LayoutNode::MAX_RATIO`] from
/// a pointer position relative to its enclosing split container bounds.
pub fn compute_drag_ratio(
    direction: SplitDirection,
    cursor_pos: Point<Pixels>,
    container_bounds: Bounds<Pixels>,
) -> Option<f32> {
    let (offset, extent) = match direction {
        SplitDirection::Horizontal => (
            f32::from(cursor_pos.x - container_bounds.origin.x),
            f32::from(container_bounds.size.width),
        ),
        SplitDirection::Vertical => (
            f32::from(cursor_pos.y - container_bounds.origin.y),
            f32::from(container_bounds.size.height),
        ),
    };
    if !extent.is_finite() || extent <= 1.0 {
        return None;
    }
    Some((offset / extent).clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO))
}

/// Returns the formatted badge text for a tab when it contains more than one split pane.
#[inline]
pub fn tab_pane_badge_text(pane_count: usize) -> Option<String> {
    (pane_count > 1).then(|| pane_count.to_string())
}

/// Renders the quiet Split Right & Split Down titlebar buttons for `TitlebarSlot::Right`.
pub fn render_titlebar_split_buttons(
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    render_titlebar_split_buttons_filtered(view, true, true, sink)
}

/// Filtered variant of [`render_titlebar_split_buttons`] toggling each button independently.
pub fn render_titlebar_split_buttons_filtered(
    view: &WorkspaceRenderView<'_>,
    show_right: bool,
    show_down: bool,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !show_right && !show_down {
        return Vec::new();
    }
    let policy = view.effective_motion();
    let btn_box = view.chrome_metrics().titlebar_btn_box;
    let mut out = Vec::with_capacity(usize::from(show_right) + usize::from(show_down));

    if show_right {
        let split_right_sink = sink.clone();
        let right_shortcut = view
            .commands
            .get(&CommandId::from(CMD_SPLIT_RIGHT))
            .and_then(CommandSpec::shortcut_hint);
        out.push(titlebar_icon_button(
            "titlebar-split-right",
            IconName::SplitHorizontal,
            btn_box,
            view.msg(SplitPanesCmdKey::SplitRightTitle),
            right_shortcut,
            &view.theme.components,
            policy,
            move |window, cx| {
                split_right_sink(
                    HostAction::SplitActive {
                        direction: SplitDirection::Horizontal,
                        target: None,
                    },
                    window,
                    cx,
                );
            },
        ));
    }

    if show_down {
        let split_down_sink = sink.clone();
        let down_shortcut = view
            .commands
            .get(&CommandId::from(CMD_SPLIT_DOWN))
            .and_then(CommandSpec::shortcut_hint);
        out.push(titlebar_icon_button(
            "titlebar-split-down",
            IconName::SplitVertical,
            btn_box,
            view.msg(SplitPanesCmdKey::SplitDownTitle),
            down_shortcut,
            &view.theme.components,
            policy,
            move |window, cx| {
                split_down_sink(
                    HostAction::SplitActive {
                        direction: SplitDirection::Vertical,
                        target: None,
                    },
                    window,
                    cx,
                );
            },
        ));
    }

    out
}

#[allow(
    clippy::too_many_arguments,
    reason = "titlebar icon button helper binds id, icon, chrome box size, tooltip, shortcut, theme, motion, and click callback"
)]
fn titlebar_icon_button(
    id: &'static str,
    icon: IconName,
    box_size: f32,
    tooltip: SharedString,
    shortcut: Option<&str>,
    components: &pawsh_ui::ComponentTheme,
    policy: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let mut btn = IconButton::new(id, icon, components)
        .variant(ButtonVariant::Ghost)
        .box_size(box_size)
        .icon_size(ICON_TOOLBAR)
        .radius(components.radius_sm)
        .motion(policy)
        .on_click(on_click);

    btn = if let Some(hint) = shortcut {
        btn.tooltip_with_shortcut(tooltip, hint.to_string())
    } else {
        btn.tooltip(tooltip)
    };

    // Stop mouse-down propagation so clicking never triggers titlebar window drag.
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(btn)
        .into_any_element()
}

/// Renders the compact pane-count badge pill inside a tab pill when `tab.pane_count > 1`.
pub fn render_tab_pane_badge(
    tab: &TabSummary,
    view: &WorkspaceRenderView<'_>,
) -> Option<AnyElement> {
    let label = tab_pane_badge_text(tab.pane_count)?;

    Some(
        div()
            .id(("tab-pane-badge", tab.id.as_u64()))
            .flex_shrink_0()
            .child(
                Badge::new(label, &view.theme.components)
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
            )
            .into_any_element(),
    )
}

/// Recursively renders `layout`, invoking `render_leaf(pane_id, session_id, is_focused)` for
/// every visible leaf pane.
pub fn render_split_workspace_layout(
    layout: &LayoutNode,
    focused_pane: PaneId,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
) -> AnyElement {
    let total_panes = layout.pane_count();
    let workspace_hub: Option<Arc<dyn WorkspaceHub>> = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let pane_slots: Rc<RefCell<Vec<PaneSlotRect>>> =
        Rc::new(RefCell::new(Vec::with_capacity(total_panes)));

    // Zoomed single-pane mode: display only the zoomed pane with an unzoom banner/control
    // (no outer multi-pane focus ring when zoomed to full viewport).
    let tree_el = if let Some(zoom_id) = view.zoomed_pane
        && let Some(session_id) = layout.session_for_pane(zoom_id)
    {
        render_leaf_pane(
            zoom_id,
            session_id,
            focused_pane,
            true,
            false,
            true,
            &pane_slots,
            view,
            sink,
            render_leaf,
        )
    } else {
        let multi_pane = total_panes > 1;
        let mut path = Vec::new();
        render_node(
            layout,
            focused_pane,
            multi_pane,
            multi_pane,
            &pane_slots,
            view,
            sink,
            render_leaf,
            1,
            &mut path,
        )
    };

    let Some(hub) = workspace_hub else {
        return tree_el;
    };
    let target_window_id = view.window_id;
    let flush_slots = Rc::clone(&pane_slots);
    div()
        .size_full()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .relative()
        .child(tree_el)
        .child(
            canvas(
                move |_, _, _| {
                    let measured = std::mem::take(&mut *flush_slots.borrow_mut());
                    hub.update_window_pane_slots(target_window_id, measured);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .w(px(0.0))
            .h(px(0.0)),
        )
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive layout tree renderer threads focus, header flags, slot recorder, view, sink, leaf callback, key, and path"
)]
fn render_node(
    node: &LayoutNode,
    focused_pane: PaneId,
    show_header: bool,
    multi_pane: bool,
    pane_slots: &Rc<RefCell<Vec<PaneSlotRect>>>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    tree_key: u64,
    path: &mut Vec<bool>,
) -> AnyElement {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => render_leaf_pane(
            *pane_id,
            *session_id,
            focused_pane,
            show_header,
            multi_pane,
            false,
            pane_slots,
            view,
            sink,
            render_leaf,
        ),
        LayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => {
            let r = ratio.clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO);
            let first_grow = r;
            let second_grow = (1.0 - r).max(0.05);

            path.push(false);
            let first_el = render_node(
                first,
                focused_pane,
                show_header,
                multi_pane,
                pane_slots,
                view,
                sink,
                render_leaf,
                tree_key.wrapping_mul(2),
                path,
            );
            path.pop();

            path.push(true);
            let second_el = render_node(
                second,
                focused_pane,
                show_header,
                multi_pane,
                pane_slots,
                view,
                sink,
                render_leaf,
                tree_key.wrapping_mul(2).wrapping_add(1),
                path,
            );
            path.pop();

            let tab_id = view.active_tab;
            let split_path = path.clone();
            let divider_hairline = view.theme.components.border_divider;
            let divider_hover = view.theme.focus_ring;

            let drag_payload = SplitDividerDrag {
                tab_id,
                path: split_path.clone(),
                direction: *direction,
            };
            let reset_sink = sink.clone();
            let reset_path = split_path.clone();

            let move_sink = sink.clone();
            let move_path = split_path;
            let is_horizontal = matches!(direction, SplitDirection::Horizontal);

            let wrap_child = |grow: f32, child: AnyElement| {
                let d = div()
                    .flex_grow(grow)
                    .flex_basis(px(0.0))
                    .overflow_hidden()
                    .child(child);
                if is_horizontal {
                    d.min_w(px(0.0)).h_full()
                } else {
                    d.min_h(px(0.0)).w_full()
                }
            };

            let divider = with_hover_motion(
                ("split-divider-hover", tree_key),
                true,
                view.motion,
                move |hover_t| {
                    let thickness = lerp_f32(1.0, 2.0, hover_t);
                    let line_bg = lerp_hsla(divider_hairline, divider_hover, hover_t);
                    let line = if is_horizontal {
                        div().w(px(thickness)).h_full().bg(line_bg)
                    } else {
                        div().h(px(thickness)).w_full().bg(line_bg)
                    };
                    let strip = div()
                        .id(("split-divider", tree_key))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .items_stretch()
                        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                reset_sink(
                                    HostAction::SetSplitRatio {
                                        tab_id,
                                        path: reset_path.clone(),
                                        ratio: 0.5,
                                    },
                                    window,
                                    cx,
                                );
                            }
                        })
                        .on_drag(drag_payload, |_, _, _, cx| cx.new(|_| EmptyDragPreview))
                        .child(line);
                    if is_horizontal {
                        strip.w(px(6.0)).h_full().flex_row().cursor_col_resize()
                    } else {
                        strip.h(px(6.0)).w_full().flex_col().cursor_row_resize()
                    }
                },
            );

            let container = div()
                .id(("split-container", tree_key))
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex()
                .items_stretch()
                .on_drag_move::<SplitDividerDrag>(move |ev, window, cx| {
                    let drag = ev.drag(cx);
                    if drag.tab_id != tab_id || drag.path != move_path {
                        return;
                    }
                    if let Some(next_ratio) =
                        compute_drag_ratio(drag.direction, ev.event.position, ev.bounds)
                    {
                        move_sink(
                            HostAction::SetSplitRatio {
                                tab_id,
                                path: drag.path.clone(),
                                ratio: next_ratio,
                            },
                            window,
                            cx,
                        );
                    }
                })
                .child(wrap_child(first_grow, first_el))
                .child(divider)
                .child(wrap_child(second_grow, second_el));

            if is_horizontal {
                container.flex_row().into_any_element()
            } else {
                container.flex_col().into_any_element()
            }
        }
    }
}

struct LeafDisplayMeta<'a> {
    title: SharedString,
    icon_path: Option<&'a str>,
    is_remote: bool,
    connection_state: ConnectionState,
}

fn resolve_leaf_meta<'a>(
    session_id: SessionId,
    view: &'a WorkspaceRenderView<'a>,
) -> LeafDisplayMeta<'a> {
    if let Some(s) = view
        .all_sessions
        .iter()
        .find(|s| s.session_id == session_id)
    {
        return LeafDisplayMeta {
            title: if s.title.is_empty() {
                if s.subtitle.is_empty() {
                    view.msg(SplitPanesKey::Terminal)
                } else {
                    SharedString::new(s.subtitle.as_str())
                }
            } else {
                SharedString::new(s.title.as_str())
            },
            icon_path: s.icon_path.as_deref(),
            is_remote: s.transport_id != LOCAL_TRANSPORT_ID,
            connection_state: s.connection_state.clone(),
        };
    }

    if let Some(active) = view.active_session
        && active.id == session_id
    {
        let title = if !active.title.is_empty() {
            SharedString::new(active.title.as_str())
        } else if !active.target.label.is_empty() {
            SharedString::new(active.target.label.as_str())
        } else {
            view.msg(SplitPanesKey::Terminal)
        };
        return LeafDisplayMeta {
            title,
            icon_path: active.target.icon_path.as_deref(),
            is_remote: !active.target.is_local(),
            connection_state: active.connection_state.clone(),
        };
    }

    LeafDisplayMeta {
        title: view.msg(SplitPanesKey::Terminal),
        icon_path: None,
        is_remote: false,
        connection_state: ConnectionState::Connected,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "leaf pane renderer threads pane/session ids, focus/zoom flags, slot recorder, view, sink, and leaf callback"
)]
fn render_leaf_pane(
    pane_id: PaneId,
    session_id: SessionId,
    focused_pane: PaneId,
    show_header: bool,
    multi_pane: bool,
    is_zoomed: bool,
    pane_slots: &Rc<RefCell<Vec<PaneSlotRect>>>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
) -> AnyElement {
    let theme = view.theme;
    let is_focused = pane_id == focused_pane;
    let pane_key = pane_id.as_u64();

    // Only allocate a group label when an unfocused header needs group-hover reveal.
    let hover_group = if show_header && !is_focused && !is_zoomed {
        Some(SharedString::from(format!("pane-g-{pane_key:x}")))
    } else {
        None
    };

    let focus_sink = sink.clone();
    let mut container = div()
        .id(("pane-leaf", pane_key))
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .relative()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            if !is_focused {
                focus_sink(HostAction::FocusPane(pane_id), window, cx);
            }
        });

    if let Some(group_name) = &hover_group {
        container = container.group(group_name.clone());
    }

    // Subtle 1px focus accent ring (+ optional inset glow) in multi-pane layouts
    if multi_pane && !is_zoomed {
        if is_focused && view.window_focused {
            container = container.border_1().border_color(theme.focus_ring);
            if theme.surface_style.focus_glow && theme.focus_glow.a > 0.0 {
                container = container.shadow(vec![BoxShadow {
                    color: theme.focus_glow,
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(8.0),
                    spread_radius: px(0.0),
                    inset: true,
                }]);
            }
        } else {
            container = container.border_1().border_color(rgba(0x00000000));
        }
    }

    // Conditional compact pane header bar (>1 pane or zoomed)
    if show_header {
        let meta = resolve_leaf_meta(session_id, view);
        container = container.child(render_pane_header(
            pane_id,
            &meta,
            is_focused,
            multi_pane,
            is_zoomed,
            hover_group,
            view,
            theme,
            sink,
        ));
    }

    // Leaf terminal canvas slot
    let content_el = render_leaf(pane_id, session_id, is_focused);
    let mut content_wrapper = div()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .w_full()
        .overflow_hidden()
        .relative()
        .child(content_el);

    // Subtle non-interactive dimming veil on unfocused panes (preserves acrylic backdrop parity)
    if multi_pane && !is_focused && theme.surface_style.dim_unfocused_panes {
        content_wrapper =
            content_wrapper.child(div().absolute().inset_0().bg(theme.unfocused_pane_veil));
    }

    let slot_sink = Rc::clone(pane_slots);
    let slot_probe = canvas(
        move |bounds, _, _| {
            slot_sink.borrow_mut().push(PaneSlotRect {
                pane_id,
                left: f32::from(bounds.origin.x),
                top: f32::from(bounds.origin.y),
                right: f32::from(bounds.origin.x + bounds.size.width),
                bottom: f32::from(bounds.origin.y + bounds.size.height),
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0();

    container
        .child(content_wrapper)
        .child(slot_probe)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "pane header renderer threads pane id, display metadata, focus/zoom flags, hover group, view, theme, and sink"
)]
fn render_pane_header(
    pane_id: PaneId,
    meta: &LeafDisplayMeta<'_>,
    is_focused: bool,
    multi_pane: bool,
    is_zoomed: bool,
    hover_group: Option<SharedString>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let pane_key = pane_id.as_u64();
    let policy = view.effective_motion();
    let components = theme.components;
    let chrome = view.chrome_metrics();
    let micro_box = chrome.pane_micro_btn_box;
    let dot_color = status_dot_color(&meta.connection_state, theme);
    let is_connecting = matches!(
        meta.connection_state,
        ConnectionState::Connecting
            | ConnectionState::Authenticating
            | ConnectionState::Reconnecting { .. }
    );
    let focused_bg = theme.pane_header_bg;
    let unfocused_bg = theme.titlebar_bg;
    let focused_fg = theme.text;
    let unfocused_fg = theme.tab_inactive_text;
    let divider_color = components.border_divider;

    let focus_hdr = sink.clone();
    let split_r = sink.clone();
    let split_d = sink.clone();
    let break_act = sink.clone();
    let zoom_act = sink.clone();
    let close_act = sink.clone();

    let icon_color = if meta.is_remote {
        theme.accent
    } else {
        theme.text_muted
    };
    let leading_icon_source = if let Some(path) = meta.icon_path {
        IconSource::from(path.to_string())
    } else if meta.is_remote {
        IconSource::from(IconName::Server)
    } else {
        IconSource::from(IconName::Terminal)
    };
    let title_text = meta.title.clone();
    let conn_badge = (!meta.connection_state.is_connected()).then(|| {
        let tone = match meta.connection_state {
            ConnectionState::Connecting
            | ConnectionState::Authenticating
            | ConnectionState::Reconnecting { .. } => Tone::Warning,
            ConnectionState::Failed { .. } | ConnectionState::Disconnected { reason: Some(_) } => {
                Tone::Danger
            }
            ConnectionState::Connected | ConnectionState::Disconnected { reason: None } => {
                Tone::Neutral
            }
        };
        (status_label_shared(&meta.connection_state, view.i18n), tone)
    });
    let zoomed_label = is_zoomed.then(|| view.msg(SplitPanesKey::Zoomed));

    let mut controls = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .flex_shrink_0()
        .child(pane_micro_btn(
            ("pane-sr", pane_key),
            IconName::SplitHorizontal,
            micro_box,
            false,
            false,
            view.msg(SplitPanesCmdKey::SplitRightTitle),
            &components,
            policy,
            move |window, cx| {
                split_r(
                    HostAction::SplitPane {
                        pane_id,
                        direction: SplitDirection::Horizontal,
                        target: SessionTarget::local_default(),
                    },
                    window,
                    cx,
                );
            },
        ))
        .child(pane_micro_btn(
            ("pane-sd", pane_key),
            IconName::SplitVertical,
            micro_box,
            false,
            false,
            view.msg(SplitPanesCmdKey::SplitDownTitle),
            &components,
            policy,
            move |window, cx| {
                split_d(
                    HostAction::SplitPane {
                        pane_id,
                        direction: SplitDirection::Vertical,
                        target: SessionTarget::local_default(),
                    },
                    window,
                    cx,
                );
            },
        ));

    if multi_pane && !is_zoomed {
        controls = controls.child(pane_micro_btn(
            ("pane-br", pane_key),
            IconName::ExternalLink,
            micro_box,
            false,
            false,
            view.msg(SplitPanesCmdKey::BreakToTabTitle),
            &components,
            policy,
            move |window, cx| {
                break_act(HostAction::FocusPane(pane_id), window, cx);
                break_act(HostAction::invoke_command(CMD_BREAK_TO_TAB), window, cx);
            },
        ));
    }

    controls = controls
        .child(pane_micro_btn(
            ("pane-zm", pane_key),
            if is_zoomed {
                IconName::Minimize2
            } else {
                IconName::Maximize
            },
            micro_box,
            is_zoomed,
            false,
            view.msg(SplitPanesCmdKey::SplitToggleZoomTitle),
            &components,
            policy,
            move |window, cx| {
                zoom_act(HostAction::TogglePaneZoom(pane_id), window, cx);
            },
        ))
        .child(pane_micro_btn(
            ("pane-cl", pane_key),
            IconName::Close,
            micro_box,
            false,
            true,
            view.msg(SplitPanesCmdKey::SplitClosePaneTitle),
            &components,
            policy,
            move |window, cx| {
                close_act(HostAction::ClosePane(pane_id), window, cx);
            },
        ));

    if let Some(group_name) = hover_group {
        controls = controls
            .opacity(0.45)
            .group_hover(group_name, |s| s.opacity(1.0));
    }

    let focus_target = if is_focused { 1.0 } else { 0.0 };
    let header_h = chrome.pane_header_h;
    let can_drag_pane = multi_pane && !is_zoomed;
    let pane_drag_payload = can_drag_pane.then(|| TabDragPayload::Pane {
        source_window_id: view.window_id,
        tab_id: view.active_tab,
        pane_id,
        title: title_text.to_string(),
        color: None,
    });
    let preview_hub = can_drag_pane
        .then(|| {
            view.services
                .get::<Arc<dyn WorkspaceHub>>()
                .map(|outer| Arc::clone(&*outer))
        })
        .flatten();
    let preview_accent = theme.accent;
    let preview_bg = components.popover_bg;
    let preview_fg = components.text;
    let preview_border = preview_accent.alpha(0.65);
    let detach_label = SharedString::from(view.i18n.t("core.drag.badge_new_window"));
    let dock_label = SharedString::from(view.i18n.t("core.drag.badge_move_to_window"));
    let header_body = with_motion_value(
        ("pane-hdr-focus", pane_key),
        div(),
        focus_target,
        &policy,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.fast,
        move |root, t| {
            let clamped = t.clamp(0.0, 1.0);
            let header_bg = lerp_hsla(unfocused_bg, focused_bg, clamped);
            let title_fg = lerp_hsla(unfocused_fg, focused_fg, clamped);

            let mut left = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .min_w(ui_rem(0.0))
                .flex_1()
                .overflow_hidden()
                .child(
                    StatusDot::new(dot_color)
                        .size(6.0)
                        .pulsing(("pane-dot", pane_key), is_connecting)
                        .motion(policy),
                )
                .child(Icon::new(leading_icon_source, ICON_SM, icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(title_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(title_text),
                );

            if let Some((status_text, status_tone)) = conn_badge {
                left = left.child(
                    Badge::new(status_text, &components)
                        .tone(status_tone)
                        .size(ControlSize::Xs)
                        .max_width(130.0),
                );
            }

            if let Some(label) = zoomed_label {
                left = left.child(
                    Badge::new(label, &components)
                        .tone(Tone::Accent)
                        .size(ControlSize::Xs),
                );
            }

            let mut hdr = root
                .id(("pane-hdr", pane_key))
                .h(ui_rem(header_h))
                .w_full()
                .flex_shrink_0()
                .overflow_hidden()
                .px(ui_rem(8.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .bg(header_bg)
                .border_b_1()
                .border_color(divider_color)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    cx.stop_propagation();
                    if ev.click_count >= 2 {
                        focus_hdr(HostAction::TogglePaneZoom(pane_id), window, cx);
                    } else {
                        focus_hdr(HostAction::FocusPane(pane_id), window, cx);
                    }
                });

            if let Some(drag_payload) = pane_drag_payload {
                hdr = hdr.on_drag(drag_payload, move |payload, _, _, cx| {
                    cx.new(|_| PaneDragPreview {
                        label: SharedString::from(payload.display_label().to_string()),
                        accent: preview_accent,
                        bg: preview_bg,
                        fg: preview_fg,
                        border: preview_border,
                        workspace_hub: preview_hub.clone(),
                        detach_label: detach_label.clone(),
                        dock_label: dock_label.clone(),
                    })
                });
            }

            div()
                .w_full()
                .flex_shrink_0()
                .child(hdr.child(left).child(controls))
        },
    )
    .channel(MotionChannel::Control);

    div()
        .w_full()
        .flex_shrink_0()
        .child(header_body)
        .motion_enter(
            ("pane-hdr-enter", pane_key),
            &policy,
            TransitionPreset::Slide { dx: 0.0, dy: -6.0 },
        )
}

#[allow(
    clippy::too_many_arguments,
    reason = "micro action button helper takes element id, icon, chrome box size, state flags, tooltip, theme, motion, and click handler"
)]
fn pane_micro_btn(
    id: (&'static str, u64),
    icon: IconName,
    box_size: f32,
    active: bool,
    danger_hover: bool,
    tooltip: SharedString,
    components: &pawsh_ui::ComponentTheme,
    policy: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    let icon_size = (box_size - 5.0).clamp(11.0, 13.0);
    // Stop mouse-down and click propagation so pane micro actions never fire FocusPane on the
    // header or enclosing leaf container.
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            IconButton::new(id, icon, components)
                .variant(ButtonVariant::Ghost)
                .danger_hover(danger_hover)
                .box_size(box_size)
                .icon_size(icon_size)
                .radius(components.radius_xs)
                .active(active)
                .tooltip(tooltip)
                .motion(policy)
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    on_click(window, cx);
                }),
        )
        .into_any_element()
}

/// Computes the next or previous pane inside `active_tab` from `all_sessions`.
pub fn cycle_pane_in_tab(
    active_tab: TabId,
    active_pane: Option<PaneId>,
    all_sessions: &[ActiveSessionSummary],
    forward: bool,
) -> Option<PaneId> {
    let panes: Vec<PaneId> = all_sessions
        .iter()
        .filter(|s| s.tab_id == active_tab)
        .map(|s| s.pane_id)
        .collect();
    if panes.len() <= 1 {
        return None;
    }
    let current = active_pane?;
    let idx = panes.iter().position(|&p| p == current)?;
    let next_idx = if forward {
        (idx + 1) % panes.len()
    } else {
        (idx + panes.len() - 1) % panes.len()
    };
    Some(panes[next_idx])
}

/// Default keyboard resize step (5% of parent split container extent).
pub const DEFAULT_RESIZE_STEP: f32 = 0.05;

/// Single split ratio mutation produced by a keyboard resize or equalize operation.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitRatioUpdate {
    pub path: Vec<bool>,
    pub ratio: f32,
}

/// Typed outcome of applying a Wave 1 `LayoutNode`-backed split-pane command.
#[derive(Clone, Debug, PartialEq)]
pub enum SplitLayoutOutcome {
    /// Spatial directional focus moved to `target`.
    Focused(PaneId),
    /// One or more split dividers changed ratio (from resize or equalize).
    RatiosUpdated(Vec<SplitRatioUpdate>),
    /// Active pane swapped positions with `partner`.
    Swapped { active: PaneId, partner: PaneId },
    /// Active pane was extracted from a multi-pane tree to become a standalone tab.
    BrokenToTab {
        extracted: ExtractedPane,
        remaining: LayoutNode,
    },
    /// All panes in the split tree were rotated clockwise or counter-clockwise.
    Rotated { clockwise: bool },
}

/// Finds the spatially adjacent pane in `direction` from `active_pane`.
#[inline]
pub fn focus_pane_in_direction(
    layout: &LayoutNode,
    active_pane: PaneId,
    direction: SpatialDirection,
) -> Option<PaneId> {
    layout.neighbor_in_direction(active_pane, direction)
}

/// Shifts the relevant split divider for `active_pane` in `direction` by `delta` and returns
/// all changed `(path, ratio)` updates.
pub fn resize_pane_in_direction(
    layout: &mut LayoutNode,
    active_pane: PaneId,
    direction: SpatialDirection,
    delta: f32,
) -> Vec<SplitRatioUpdate> {
    layout
        .resize_pane_with_path(active_pane, direction, delta)
        .map_or_default(|(path, ratio)| vec![SplitRatioUpdate { path, ratio }])
}

/// Grows (`delta > 0.0`) or shrinks (`delta < 0.0`) `active_pane` along `axis` and returns
/// all changed `(path, ratio)` updates.
pub fn resize_pane_along_axis(
    layout: &mut LayoutNode,
    active_pane: PaneId,
    axis: SplitDirection,
    delta: f32,
) -> Vec<SplitRatioUpdate> {
    layout
        .resize_pane_axis_with_path(active_pane, axis, delta)
        .map_or_default(|(path, ratio)| vec![SplitRatioUpdate { path, ratio }])
}

/// Recursively equalizes all split ratios in `layout` and returns every modified `(path, ratio)`.
pub fn equalize_panes(layout: &mut LayoutNode) -> Vec<SplitRatioUpdate> {
    layout
        .equalize_with_changes()
        .into_iter()
        .map(|(path, ratio)| SplitRatioUpdate { path, ratio })
        .collect()
}

/// Swaps `active_pane` with the next pane in cyclical DFS order, returning the partner pane ID.
pub fn swap_pane_next(layout: &mut LayoutNode, active_pane: PaneId) -> Option<PaneId> {
    let next = layout.next_pane(active_pane)?;
    if next == active_pane {
        return None;
    }
    layout.swap_panes(active_pane, next).then_some(next)
}

/// Swaps `active_pane` with its spatially adjacent neighbor in `direction`, returning the partner pane ID.
pub fn swap_pane_in_direction(
    layout: &mut LayoutNode,
    active_pane: PaneId,
    direction: SpatialDirection,
) -> Option<PaneId> {
    let neighbor = layout.neighbor_in_direction(active_pane, direction)?;
    if neighbor == active_pane {
        return None;
    }
    layout.swap_panes(active_pane, neighbor).then_some(neighbor)
}

/// Extracts `active_pane` out of a multi-pane layout tree for break-pane-to-tab operations.
///
/// Returns `Err(layout)` unchanged when `active_pane` is absent or is the sole pane in the tab
/// (a single-pane tab already lives in its own tab).
pub fn break_pane_to_tab(
    layout: LayoutNode,
    active_pane: PaneId,
) -> Result<(ExtractedPane, LayoutNode), LayoutNode> {
    if layout.pane_count() <= 1 {
        return Err(layout);
    }
    match layout.extract_pane(active_pane) {
        Ok((extracted, Some(remaining))) => Ok((extracted, remaining)),
        Ok((extracted, None)) => Err(LayoutNode::leaf(extracted.pane_id, extracted.session_id)),
        Err(unchanged) => Err(unchanged),
    }
}

/// Rotates all split panes in `layout` clockwise, returning `true` when 2+ panes rotated.
#[inline]
pub fn rotate_panes_clockwise(layout: &mut LayoutNode) -> bool {
    layout.rotate_clockwise()
}

/// Rotates all split panes in `layout` counter-clockwise, returning `true` when 2+ panes rotated.
#[inline]
pub fn rotate_panes_counter_clockwise(layout: &mut LayoutNode) -> bool {
    layout.rotate_counter_clockwise()
}

/// Applies any `pawsh.split_panes.*` spatial/layout command directly to `layout` using Wave 1
/// [`LayoutNode`] operations.
pub fn apply_layout_command(
    layout: &mut LayoutNode,
    active_pane: PaneId,
    command_id: &CommandId,
) -> Option<SplitLayoutOutcome> {
    match command_id.as_str() {
        CMD_FOCUS_UP => focus_pane_in_direction(layout, active_pane, SpatialDirection::Up)
            .map(SplitLayoutOutcome::Focused),
        CMD_FOCUS_DOWN => focus_pane_in_direction(layout, active_pane, SpatialDirection::Down)
            .map(SplitLayoutOutcome::Focused),
        CMD_FOCUS_LEFT => focus_pane_in_direction(layout, active_pane, SpatialDirection::Left)
            .map(SplitLayoutOutcome::Focused),
        CMD_FOCUS_RIGHT => focus_pane_in_direction(layout, active_pane, SpatialDirection::Right)
            .map(SplitLayoutOutcome::Focused),
        CMD_RESIZE_UP => {
            let updates = resize_pane_in_direction(
                layout,
                active_pane,
                SpatialDirection::Up,
                DEFAULT_RESIZE_STEP,
            );
            (!updates.is_empty()).then_some(SplitLayoutOutcome::RatiosUpdated(updates))
        }
        CMD_RESIZE_DOWN => {
            let updates = resize_pane_in_direction(
                layout,
                active_pane,
                SpatialDirection::Down,
                DEFAULT_RESIZE_STEP,
            );
            (!updates.is_empty()).then_some(SplitLayoutOutcome::RatiosUpdated(updates))
        }
        CMD_RESIZE_LEFT => {
            let updates = resize_pane_in_direction(
                layout,
                active_pane,
                SpatialDirection::Left,
                DEFAULT_RESIZE_STEP,
            );
            (!updates.is_empty()).then_some(SplitLayoutOutcome::RatiosUpdated(updates))
        }
        CMD_RESIZE_RIGHT => {
            let updates = resize_pane_in_direction(
                layout,
                active_pane,
                SpatialDirection::Right,
                DEFAULT_RESIZE_STEP,
            );
            (!updates.is_empty()).then_some(SplitLayoutOutcome::RatiosUpdated(updates))
        }
        CMD_EQUALIZE => {
            let updates = equalize_panes(layout);
            (!updates.is_empty()).then_some(SplitLayoutOutcome::RatiosUpdated(updates))
        }
        CMD_SWAP_NEXT => {
            swap_pane_next(layout, active_pane).map(|partner| SplitLayoutOutcome::Swapped {
                active: active_pane,
                partner,
            })
        }
        CMD_SWAP_UP => {
            swap_pane_in_direction(layout, active_pane, SpatialDirection::Up).map(|partner| {
                SplitLayoutOutcome::Swapped {
                    active: active_pane,
                    partner,
                }
            })
        }
        CMD_SWAP_DOWN => {
            swap_pane_in_direction(layout, active_pane, SpatialDirection::Down).map(|partner| {
                SplitLayoutOutcome::Swapped {
                    active: active_pane,
                    partner,
                }
            })
        }
        CMD_SWAP_LEFT => {
            swap_pane_in_direction(layout, active_pane, SpatialDirection::Left).map(|partner| {
                SplitLayoutOutcome::Swapped {
                    active: active_pane,
                    partner,
                }
            })
        }
        CMD_SWAP_RIGHT => {
            swap_pane_in_direction(layout, active_pane, SpatialDirection::Right).map(|partner| {
                SplitLayoutOutcome::Swapped {
                    active: active_pane,
                    partner,
                }
            })
        }
        CMD_BREAK_TO_TAB => {
            let snapshot = layout.clone();
            match break_pane_to_tab(snapshot, active_pane) {
                Ok((extracted, remaining)) => {
                    *layout = remaining.clone();
                    Some(SplitLayoutOutcome::BrokenToTab {
                        extracted,
                        remaining,
                    })
                }
                Err(_) => None,
            }
        }
        CMD_ROTATE_CW => rotate_panes_clockwise(layout)
            .then_some(SplitLayoutOutcome::Rotated { clockwise: true }),
        CMD_ROTATE_CCW => rotate_panes_counter_clockwise(layout)
            .then_some(SplitLayoutOutcome::Rotated { clockwise: false }),
        _ => None,
    }
}
