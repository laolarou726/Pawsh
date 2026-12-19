//! Recursive binary split-pane layout container rendering any [`pawsh_core::LayoutNode`].
//!
//! - `SplitDirection::Horizontal` renders children side-by-side (`flex_row`) separated by a
//!   crisp `1px` vertical glass divider.
//! - `SplitDirection::Vertical` renders children stacked (`flex_col`) separated by a
//!   crisp `1px` horizontal glass divider.
//! - Uses `flex_basis(px(0.0))` + `flex_grow(ratio)` vs `flex_grow(1.0 - ratio)` for exact
//!   proportional split sizing independent of intrinsic child width/height.
//! - Renders a sleek `24px` compact pane header bar and subtle focus border/glow whenever a
//!   tab contains more than one pane (or is zoomed).

use crate::chrome::{
    ChromeAction, ChromeActionHandler, GlassTokens, PANE_HEADER_HEIGHT, status_dot_color,
};
use crate::state::SessionViewState;
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, BoxShadow, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, point, px, rgba,
};
use pawsh_core::{ConnectionState, LayoutNode, PaneId, SessionId, SplitDirection};
use std::collections::HashMap;

/// Per-session display metadata used by the conditional `24px` pane header bar.
#[derive(Clone, Debug)]
pub struct PaneMetadata {
    pub title: String,
    pub is_ssh: bool,
    pub connection_state: ConnectionState,
}

/// Helper to build a [`PaneMetadata`] map from `PawshState::sessions`.
pub fn pane_metadata_from_sessions(
    sessions: &HashMap<SessionId, SessionViewState>,
) -> HashMap<SessionId, PaneMetadata> {
    sessions
        .iter()
        .map(|(&id, s)| {
            (
                id,
                PaneMetadata {
                    title: if s.title.is_empty() {
                        s.target.display_label()
                    } else {
                        s.title.clone()
                    },
                    is_ssh: s.target.is_ssh(),
                    connection_state: s.connection_state.clone(),
                },
            )
        })
        .collect()
}

/// Inputs required to render a tab's recursive split layout.
pub struct SplitLayoutProps<'a> {
    pub layout: &'a LayoutNode,
    pub focused_pane: PaneId,
    /// Optional temporarily zoomed pane inside this tab.
    pub zoomed_pane: Option<PaneId>,
    /// Whether the OS window itself is active (dims focus glow when inactive).
    pub window_focused: bool,
    pub pane_meta: &'a HashMap<SessionId, PaneMetadata>,
}

/// Recursively renders `props.layout`, invoking `render_pane_content(pane_id, session_id, is_focused)`
/// for every leaf pane so `main.rs` plugs `TerminalCanvas` straight into each leaf.
pub fn render_split_layout(
    props: &SplitLayoutProps<'_>,
    theme: &ResolvedTheme,
    on_action: &ChromeActionHandler,
    render_pane_content: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
) -> AnyElement {
    let glass = GlassTokens::from_theme(theme);
    let total_panes = props.layout.pane_count();

    // If a pane is zoomed and still exists in the layout, render it full-bleed with a Zoomed header.
    if let Some(zoom_id) = props.zoomed_pane
        && let Some(session_id) = props.layout.session_for_pane(zoom_id)
    {
        return render_leaf_pane(
            zoom_id,
            session_id,
            true,
            true,
            true,
            props,
            theme,
            &glass,
            on_action,
            render_pane_content,
        );
    }

    let show_header = total_panes > 1;
    render_node(
        props.layout,
        show_header,
        total_panes > 1,
        props,
        theme,
        &glass,
        on_action,
        render_pane_content,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_node(
    node: &LayoutNode,
    show_header: bool,
    multi_pane: bool,
    props: &SplitLayoutProps<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
    render_pane_content: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    depth_key: usize,
) -> AnyElement {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => render_leaf_pane(
            *pane_id,
            *session_id,
            show_header,
            multi_pane,
            false,
            props,
            theme,
            glass,
            on_action,
            render_pane_content,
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

            let first_el = render_node(
                first,
                show_header,
                multi_pane,
                props,
                theme,
                glass,
                on_action,
                render_pane_content,
                depth_key * 2 + 1,
            );
            let second_el = render_node(
                second,
                show_header,
                multi_pane,
                props,
                theme,
                glass,
                on_action,
                render_pane_content,
                depth_key * 2 + 2,
            );

            let divider_hover = rgb_to_hsla(theme.theme.colors.accent, 0.90);
            let divider_id = SharedString::from(format!("split-divider-{depth_key}"));

            match direction {
                SplitDirection::Horizontal => div()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .flex_grow(first_grow)
                            .flex_basis(px(0.0))
                            .min_w(px(0.0))
                            .h_full()
                            .overflow_hidden()
                            .child(first_el),
                    )
                    .child(
                        div()
                            .id(divider_id)
                            .w(px(1.0))
                            .h_full()
                            .flex_shrink_0()
                            .bg(glass.hairline)
                            .cursor_col_resize()
                            .hover(move |s| s.bg(divider_hover)),
                    )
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
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_grow(first_grow)
                            .flex_basis(px(0.0))
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_hidden()
                            .child(first_el),
                    )
                    .child(
                        div()
                            .id(divider_id)
                            .h(px(1.0))
                            .w_full()
                            .flex_shrink_0()
                            .bg(glass.hairline)
                            .cursor_row_resize()
                            .hover(move |s| s.bg(divider_hover)),
                    )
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

#[allow(clippy::too_many_arguments)]
fn render_leaf_pane(
    pane_id: PaneId,
    session_id: SessionId,
    show_header: bool,
    multi_pane: bool,
    is_zoomed: bool,
    props: &SplitLayoutProps<'_>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
    render_pane_content: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
) -> AnyElement {
    let is_focused = pane_id == props.focused_pane;
    let pane_el_id = SharedString::from(format!("pane-leaf-{pane_id}"));
    let pane_group = SharedString::from(format!("pane-group-{pane_id}"));

    let focus_action = on_action.clone();
    let mut container = div()
        .id(pane_el_id)
        .group(pane_group.clone())
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .relative()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            if !is_focused {
                focus_action(ChromeAction::FocusPane(pane_id), window, cx);
            }
        });

    // Multi-pane focus border & ambient glow per design-spec §1.3 & §2.4
    if multi_pane {
        if is_focused && props.window_focused {
            container = container.border_1().border_color(theme.focus_ring);

            if theme.acrylic.focus_glow {
                container = container.shadow(vec![BoxShadow {
                    color: theme.focus_glow,
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(10.0),
                    spread_radius: px(0.0),
                    inset: true,
                }]);
            }
        } else {
            container = container.border_1().border_color(rgba(0x00000000));
        }
    }

    // Sleek 24px compact pane header bar (shown when tab has >1 pane or is zoomed)
    if show_header {
        let meta = props.pane_meta.get(&session_id);
        let title = meta
            .map(|m| m.title.clone())
            .unwrap_or_else(|| "Terminal".to_string());
        let is_ssh = meta.map(|m| m.is_ssh).unwrap_or(false);
        let conn_state = meta
            .map(|m| m.connection_state.clone())
            .unwrap_or(ConnectionState::Connected);

        container = container.child(render_pane_header(
            pane_id,
            &title,
            is_ssh,
            &conn_state,
            is_focused,
            is_zoomed,
            pane_group,
            theme,
            glass,
            on_action,
        ));
    }

    // Leaf terminal content slot
    let content_el = render_pane_content(pane_id, session_id, is_focused);
    let mut content_wrapper = div()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_hidden()
        .relative()
        .child(content_el);

    // Subtle non-blocking dimming tint on unfocused panes when configured
    if multi_pane && !is_focused && theme.acrylic.dim_unfocused_panes {
        content_wrapper = content_wrapper.opacity(0.88);
    }

    container = container.child(content_wrapper);
    container.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_pane_header(
    pane_id: PaneId,
    title: &str,
    is_ssh: bool,
    conn_state: &ConnectionState,
    is_focused: bool,
    is_zoomed: bool,
    pane_group: SharedString,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
) -> AnyElement {
    let dot_color = status_dot_color(conn_state, theme);
    let header_bg = if is_focused {
        glass.z3_elevated
    } else {
        glass.z2_chrome
    };
    let hover_bg = glass.z3_hover;
    let hover_fg = theme.text;
    let danger_bg = glass.danger_tint;
    let danger_fg = theme.danger;

    let focus_hdr = on_action.clone();
    let split_r = on_action.clone();
    let split_d = on_action.clone();
    let zoom_act = on_action.clone();
    let close_act = on_action.clone();

    let hdr_id = SharedString::from(format!("pane-hdr-{pane_id}"));
    let sr_id = SharedString::from(format!("pane-sr-{pane_id}"));
    let sd_id = SharedString::from(format!("pane-sd-{pane_id}"));
    let zm_id = SharedString::from(format!("pane-zm-{pane_id}"));
    let cl_id = SharedString::from(format!("pane-cl-{pane_id}"));

    let mut left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .flex_1()
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_ssh {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(if is_ssh { "◈" } else { ">_" }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.text
                } else {
                    theme.text_muted
                })
                .truncate()
                .child(title.to_string()),
        );

    if is_zoomed {
        left = left.child(
            div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.accent_tint)
                .border_1()
                .border_color(glass.accent_border)
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .child("Zoomed"),
        );
    }

    let mut controls = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink_0()
        .child(pane_micro_btn(
            sr_id,
            "◫",
            theme.text_muted,
            hover_bg,
            hover_fg,
            move |window, cx| {
                split_r(
                    ChromeAction::SplitPane(pane_id, SplitDirection::Horizontal),
                    window,
                    cx,
                );
            },
        ))
        .child(pane_micro_btn(
            sd_id,
            "⬓",
            theme.text_muted,
            hover_bg,
            hover_fg,
            move |window, cx| {
                split_d(
                    ChromeAction::SplitPane(pane_id, SplitDirection::Vertical),
                    window,
                    cx,
                );
            },
        ))
        .child(pane_micro_btn(
            zm_id,
            if is_zoomed { "⤡" } else { "⤢" },
            if is_zoomed {
                theme.accent
            } else {
                theme.text_muted
            },
            hover_bg,
            hover_fg,
            move |window, cx| {
                zoom_act(ChromeAction::ToggleZoomPane(pane_id), window, cx);
            },
        ))
        .child(pane_micro_btn(
            cl_id,
            "×",
            theme.text_muted,
            danger_bg,
            danger_fg,
            move |window, cx| {
                close_act(ChromeAction::ClosePane(pane_id), window, cx);
            },
        ));

    if !is_focused && !is_zoomed {
        controls = controls
            .opacity(0.45)
            .group_hover(pane_group, |s| s.opacity(1.0));
    }

    div()
        .id(hdr_id)
        .h(px(PANE_HEADER_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .bg(header_bg)
        .border_b_1()
        .border_color(glass.hairline)
        .cursor_pointer()
        .on_click(move |_ev, window, cx| {
            focus_hdr(ChromeAction::FocusPane(pane_id), window, cx);
        })
        .child(left)
        .child(controls)
        .into_any_element()
}

fn pane_micro_btn(
    id: SharedString,
    glyph: &'static str,
    fg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    hover_fg: gpui::Hsla,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .w(px(18.0))
        .h(px(18.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .child(glyph)
        .into_any_element()
}
