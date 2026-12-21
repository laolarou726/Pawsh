//! Recursive binary split-pane layout renderer, 1px resizable dividers, focused pane accent
//! ring, conditional 24px pane header bar, titlebar split buttons, and tab pane-count badge.
//!
//! Uses zero-allocation GPUI tuple `ElementId`s (`(&'static str, u64)`) throughout so hot
//! layout trees avoid per-frame `format!()` string allocations.

use crate::{CMD_SPLIT_DOWN, CMD_SPLIT_RIGHT};
use gpui::{
    AnyElement, AppContext, Bounds, BoxShadow, Context, Empty, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, point, px, rgba,
};
use pawsh_core::{
    ConnectionState, LOCAL_TRANSPORT_ID, LayoutNode, PaneId, SessionId, SessionTarget,
    SplitDirection, TabId,
};
use pawsh_plugin_api::{CommandId, CommandSpec, HostAction};
use pawsh_ui::components::{
    Badge, ButtonVariant, ControlSize, Icon, IconButton, IconSource, StatusDot, Tone,
};
use pawsh_ui::motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset, lerp_f32,
    lerp_hsla, with_hover_motion, with_motion_value,
};
use pawsh_ui::{
    ActiveSessionSummary, GlassTokens, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName,
    PANE_HEADER_HEIGHT, ResolvedTheme, TabSummary, WorkspaceRenderView, status_dot_color,
};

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
    let policy = view.effective_motion();
    let split_right_sink = sink.clone();
    let split_down_sink = sink.clone();

    let right_shortcut = view
        .commands
        .get(&CommandId::from(CMD_SPLIT_RIGHT))
        .and_then(CommandSpec::shortcut_hint);
    let down_shortcut = view
        .commands
        .get(&CommandId::from(CMD_SPLIT_DOWN))
        .and_then(CommandSpec::shortcut_hint);

    vec![
        titlebar_icon_button(
            "titlebar-split-right",
            IconName::SplitHorizontal,
            view.t("cmd.split.right.title").into_owned(),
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
        ),
        titlebar_icon_button(
            "titlebar-split-down",
            IconName::SplitVertical,
            view.t("cmd.split.down.title").into_owned(),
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
        ),
    ]
}

fn titlebar_icon_button(
    id: &'static str,
    icon: IconName,
    tooltip: String,
    shortcut: Option<&str>,
    components: &pawsh_ui::ComponentTheme,
    policy: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let mut btn = IconButton::new(id, icon, components)
        .variant(ButtonVariant::Ghost)
        .box_size(26.0)
        .icon_size(ICON_TOOLBAR)
        .radius(6.0)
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
    let glass = GlassTokens::from_theme(view.theme);
    let total_panes = layout.pane_count();

    // Zoomed single-pane mode: display only the zoomed pane with an unzoom banner/control
    // (no outer multi-pane focus ring when zoomed to full viewport).
    if let Some(zoom_id) = view.zoomed_pane
        && let Some(session_id) = layout.session_for_pane(zoom_id)
    {
        return render_leaf_pane(
            zoom_id,
            session_id,
            focused_pane,
            true,
            false,
            true,
            view,
            &glass,
            sink,
            render_leaf,
        );
    }

    let multi_pane = total_panes > 1;
    let mut path = Vec::new();
    render_node(
        layout,
        focused_pane,
        multi_pane,
        multi_pane,
        view,
        &glass,
        sink,
        render_leaf,
        1,
        &mut path,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_node(
    node: &LayoutNode,
    focused_pane: PaneId,
    show_header: bool,
    multi_pane: bool,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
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
            view,
            glass,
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
                view,
                glass,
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
                view,
                glass,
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

            match direction {
                SplitDirection::Horizontal => div()
                    .id(("split-container", tree_key))
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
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
                    .child(
                        div()
                            .flex_grow(first_grow)
                            .flex_basis(px(0.0))
                            .min_w(px(0.0))
                            .h_full()
                            .overflow_hidden()
                            .child(first_el),
                    )
                    .child(with_hover_motion(
                        ("split-divider-hover", tree_key),
                        true,
                        view.motion,
                        move |hover_t| {
                            let line_w = lerp_f32(1.0, 2.0, hover_t);
                            let line_bg = lerp_hsla(divider_hairline, divider_hover, hover_t);
                            div()
                                .id(("split-divider", tree_key))
                                .w(px(6.0))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .flex_row()
                                .justify_center()
                                .items_stretch()
                                .cursor_col_resize()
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
                                .child(div().w(px(line_w)).h_full().bg(line_bg))
                        },
                    ))
                    .child(
                        div()
                            .flex_grow(second_grow)
                            .flex_basis(px(0.0))
                            .min_w(px(0.0))
                            .h_full()
                            .overflow_hidden()
                            .child(second_el),
                    )
                    .into_any_element(),

                SplitDirection::Vertical => div()
                    .id(("split-container", tree_key))
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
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
                    .child(
                        div()
                            .flex_grow(first_grow)
                            .flex_basis(px(0.0))
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_hidden()
                            .child(first_el),
                    )
                    .child(with_hover_motion(
                        ("split-divider-hover", tree_key),
                        true,
                        view.motion,
                        move |hover_t| {
                            let line_h = lerp_f32(1.0, 2.0, hover_t);
                            let line_bg = lerp_hsla(divider_hairline, divider_hover, hover_t);
                            div()
                                .id(("split-divider", tree_key))
                                .h(px(6.0))
                                .w_full()
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .items_stretch()
                                .cursor_row_resize()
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
                                .child(div().h(px(line_h)).w_full().bg(line_bg))
                        },
                    ))
                    .child(
                        div()
                            .flex_grow(second_grow)
                            .flex_basis(px(0.0))
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_hidden()
                            .child(second_el),
                    )
                    .into_any_element(),
            }
        }
    }
}

struct LeafDisplayMeta<'a> {
    title: std::borrow::Cow<'a, str>,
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
                    view.t("split_panes.terminal")
                } else {
                    std::borrow::Cow::Borrowed(s.subtitle.as_str())
                }
            } else {
                std::borrow::Cow::Borrowed(s.title.as_str())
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
            std::borrow::Cow::Borrowed(active.title.as_str())
        } else if !active.target.label.is_empty() {
            std::borrow::Cow::Borrowed(active.target.label.as_str())
        } else {
            view.t("split_panes.terminal")
        };
        return LeafDisplayMeta {
            title,
            icon_path: active.target.icon_path.as_deref(),
            is_remote: !active.target.is_local(),
            connection_state: active.connection_state.clone(),
        };
    }

    LeafDisplayMeta {
        title: view.t("split_panes.terminal"),
        icon_path: None,
        is_remote: false,
        connection_state: ConnectionState::Connected,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_leaf_pane(
    pane_id: PaneId,
    session_id: SessionId,
    focused_pane: PaneId,
    show_header: bool,
    multi_pane: bool,
    is_zoomed: bool,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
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

    // Conditional compact 24px pane header bar (>1 pane or zoomed)
    if show_header {
        let meta = resolve_leaf_meta(session_id, view);
        container = container.child(render_pane_header(
            pane_id,
            &meta,
            is_focused,
            is_zoomed,
            hover_group,
            view,
            theme,
            glass,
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

    container.child(content_wrapper).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_pane_header(
    pane_id: PaneId,
    meta: &LeafDisplayMeta<'_>,
    is_focused: bool,
    is_zoomed: bool,
    hover_group: Option<SharedString>,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let pane_key = pane_id.as_u64();
    let policy = view.effective_motion();
    let components = theme.components;
    let dot_color = status_dot_color(&meta.connection_state, theme);
    let is_connecting = matches!(
        meta.connection_state,
        ConnectionState::Connecting
            | ConnectionState::Authenticating
            | ConnectionState::Reconnecting { .. }
    );
    let focused_bg = glass.pane_header_bg;
    let unfocused_bg = glass.titlebar_bg;
    let focused_fg = theme.text;
    let unfocused_fg = glass.tab_inactive_text;
    let divider_color = components.border_divider;

    let focus_hdr = sink.clone();
    let split_r = sink.clone();
    let split_d = sink.clone();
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
    let title_text = meta.title.to_string();
    let zoomed_label = is_zoomed.then(|| view.t("split_panes.zoomed").into_owned());

    let mut controls = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .child(pane_micro_btn(
            ("pane-sr", pane_key),
            IconName::SplitHorizontal,
            false,
            false,
            view.t("cmd.split.right.title").into_owned(),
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
            false,
            false,
            view.t("cmd.split.down.title").into_owned(),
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
        ))
        .child(pane_micro_btn(
            ("pane-zm", pane_key),
            if is_zoomed {
                IconName::Minimize
            } else {
                IconName::Maximize
            },
            is_zoomed,
            false,
            view.t("cmd.split.toggle_zoom.title").into_owned(),
            &components,
            policy,
            move |window, cx| {
                zoom_act(HostAction::TogglePaneZoom(pane_id), window, cx);
            },
        ))
        .child(pane_micro_btn(
            ("pane-cl", pane_key),
            IconName::Close,
            false,
            true,
            view.t("cmd.split.close_pane.title").into_owned(),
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
                .gap(px(6.0))
                .min_w(px(0.0))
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
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(title_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(title_text),
                );

            if let Some(label) = zoomed_label {
                left = left.child(
                    Badge::new(label, &components)
                        .tone(Tone::Accent)
                        .size(ControlSize::Xs),
                );
            }

            div().w_full().flex_shrink_0().child(
                root.id(("pane-hdr", pane_key))
                    .h(px(PANE_HEADER_HEIGHT))
                    .w_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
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
                    })
                    .child(left)
                    .child(controls),
            )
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

#[allow(clippy::too_many_arguments)]
fn pane_micro_btn(
    id: (&'static str, u64),
    icon: IconName,
    active: bool,
    danger_hover: bool,
    tooltip: String,
    components: &pawsh_ui::ComponentTheme,
    policy: MotionPolicy,
    on_click: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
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
                .box_size(19.0)
                .icon_size(13.0)
                .radius(4.0)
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
