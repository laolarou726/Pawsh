//! VSCode-style cursor-anchored IntelliSense completion popup renderer.

use crate::engine::{CompletionItem, CompletionKind};
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui::{
    AnimationExt, AnyElement, Bounds, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, ScrollHandle, StatefulInteractiveElement, Styled, div, point, px,
    transparent_black,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::Badge;
use pawsh_ui::motion::{
    MotionChannel, MotionPolicy, MotionTokens, PopoverEdge, PrepaintMotionElement, SmoothScrollExt,
    SpringPreset, lerp_hsla, with_motion_value,
};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, ControlSize, GlassTokens, HostActionSink, IconName,
    PaneOverlayContext, ResolvedTheme, Tone, WhenExt, WorkspaceRenderView,
};
use std::rc::Rc;

const POPUP_MAX_WIDTH: f32 = 396.0;
const POPUP_MIN_WIDTH: f32 = 180.0;
const POPUP_ENTER_TRAVEL_PX: f32 = 6.0;
const ROW_HEIGHT: f32 = 26.0;
const ROW_GAP: f32 = 1.0;
const LIST_PAD_Y: f32 = 8.0;
const BORDER_Y: f32 = 2.0;
const MAX_LIST_HEIGHT: f32 = 260.0;
const DOCS_STRIP_HEIGHT: f32 = 24.0;
const FOOTER_HEIGHT: f32 = 24.0;
const CURSOR_GAP: f32 = 4.0;
const EDGE_MARGIN: f32 = 8.0;

/// Maps `anchor.flipped_above` to the matching [`PopoverEdge`] so the popup slides downward from
/// the cursor when anchored below (`Top`) and upward from the cursor when flipped above (`Bottom`).
#[inline]
#[must_use]
pub const fn popup_popover_edge(flipped_above: bool) -> PopoverEdge {
    if flipped_above {
        PopoverEdge::Bottom
    } else {
        PopoverEdge::Top
    }
}

/// Returns `true` when the cursor-anchored completion popup should animate its entrance
/// (`Ultra` / `Balanced`); returns `false` (instant zero-frame reveal) on `LowEnd` / `Minimal` /
/// `Off` or OS reduced motion.
#[inline]
#[must_use]
pub fn popup_should_animate(policy: &MotionPolicy, reduce_motion: bool) -> bool {
    !reduce_motion
        && policy.should_animate_overlay()
        && policy.should_animate_control()
        && !policy.popover_duration.is_zero()
}

/// Computed pane-local anchor coordinates for the completion popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupAnchor {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub estimated_height: f32,
    pub flipped_above: bool,
}

/// Computes pane-local `(left, top, width, height)` directly below `cursor_rect`, automatically
/// flipping cleanly above the cursor near the bottom edge of `pane_bounds` and clamping width &
/// height cleanly inside `pane_bounds`.
pub fn compute_popup_anchor(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    item_count: usize,
) -> PopupAnchor {
    compute_popup_anchor_with_docs(pane_bounds, cursor_rect, line_height, item_count, false)
}

/// Variant of [`compute_popup_anchor`] accounting for the optional 1-line selected-item docs strip.
pub fn compute_popup_anchor_with_docs(
    pane_bounds: Bounds<Pixels>,
    cursor_rect: Bounds<Pixels>,
    line_height: f32,
    item_count: usize,
    has_docs_strip: bool,
) -> PopupAnchor {
    let raw_pane_w = f32::from(pane_bounds.size.width).max(1.0);
    let pane_w = raw_pane_w.max(POPUP_MIN_WIDTH + EDGE_MARGIN * 2.0);
    let pane_h = f32::from(pane_bounds.size.height).max(96.0);

    let rel_x = f32::from(cursor_rect.origin.x - pane_bounds.origin.x);
    let rel_y = f32::from(cursor_rect.origin.y - pane_bounds.origin.y);
    let cursor_h = f32::from(cursor_rect.size.height)
        .max(line_height)
        .max(16.0);

    let width = (raw_pane_w - EDGE_MARGIN * 2.0)
        .clamp(POPUP_MIN_WIDTH, POPUP_MAX_WIDTH)
        .min(raw_pane_w.max(POPUP_MIN_WIDTH));
    let chrome_h = FOOTER_HEIGHT
        + BORDER_Y
        + if has_docs_strip {
            DOCS_STRIP_HEIGHT
        } else {
            0.0
        };
    let min_list_h = ROW_HEIGHT * 2.0 + ROW_GAP + LIST_PAD_Y;
    let max_list_h = (pane_h - EDGE_MARGIN * 2.0 - chrome_h).clamp(min_list_h, MAX_LIST_HEIGHT);
    let n = item_count.max(1) as f32;
    let natural_list_h = n * ROW_HEIGHT + (n - 1.0) * ROW_GAP + LIST_PAD_Y;
    let list_h = natural_list_h.min(max_list_h);
    let estimated_height = list_h + chrome_h;

    let below_top = rel_y + cursor_h + CURSOR_GAP;
    let above_top = rel_y - estimated_height - CURSOR_GAP;
    let max_top = (pane_h - estimated_height - EDGE_MARGIN).max(EDGE_MARGIN);

    let (top, flipped_above) = if below_top + estimated_height <= pane_h - EDGE_MARGIN {
        (below_top.clamp(EDGE_MARGIN, max_top), false)
    } else if above_top >= EDGE_MARGIN || rel_y > pane_h * 0.5 {
        (above_top.clamp(EDGE_MARGIN, max_top), true)
    } else {
        (below_top.clamp(EDGE_MARGIN, max_top), false)
    };

    let max_left = (pane_w - width - EDGE_MARGIN).max(EDGE_MARGIN);
    let left = if raw_pane_w < width + EDGE_MARGIN * 2.0 {
        ((raw_pane_w - width) * 0.5).max(0.0)
    } else {
        rel_x.clamp(EDGE_MARGIN, max_left)
    };

    PopupAnchor {
        left,
        top,
        width,
        estimated_height,
        flipped_above,
    }
}

/// Groups a label into contiguous `(text_slice, is_matched)` runs so the UI renders matched
/// characters with accent bold styling without allocating one element per character.
pub fn split_highlight_runs<'a>(label: &'a str, match_indices: &[usize]) -> Vec<(&'a str, bool)> {
    if label.is_empty() {
        return Vec::new();
    }
    if match_indices.is_empty() {
        return vec![(label, false)];
    }

    let mut runs = Vec::with_capacity(match_indices.len().min(8) * 2 + 1);
    let mut mi = 0usize;
    let mut run_start_byte = 0usize;
    let mut current_matched: Option<bool> = None;

    for (char_idx, (byte_idx, _)) in label.char_indices().enumerate() {
        while mi < match_indices.len() && match_indices[mi] < char_idx {
            mi += 1;
        }
        let is_matched = mi < match_indices.len() && match_indices[mi] == char_idx;
        match current_matched {
            None => {
                run_start_byte = byte_idx;
                current_matched = Some(is_matched);
            }
            Some(prev) if prev != is_matched => {
                runs.push((&label[run_start_byte..byte_idx], prev));
                run_start_byte = byte_idx;
                current_matched = Some(is_matched);
            }
            Some(_) => {}
        }
    }

    if let Some(prev) = current_matched
        && run_start_byte < label.len()
    {
        runs.push((&label[run_start_byte..], prev));
    }

    runs
}

/// Renders the VSCode-like completion popup anchored to the active terminal cursor.
#[allow(clippy::too_many_arguments)]
pub fn render_completion_popup(
    items: &[CompletionItem],
    selected: usize,
    open_epoch: u64,
    show_descriptions: bool,
    enter_accepts: bool,
    scroll_handle: &ScrollHandle,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let glass = GlassTokens::from_theme(theme);
    let selected_idx = selected.min(items.len().saturating_sub(1));
    let selected_desc = items
        .get(selected_idx)
        .filter(|item| show_descriptions && !item.description.is_empty())
        .map(|item| item.description.clone());
    let has_docs_strip = selected_desc.is_some();
    let anchor = compute_popup_anchor_with_docs(
        ctx.pane_bounds,
        ctx.cursor_rect,
        ctx.line_height,
        items.len(),
        has_docs_strip,
    );
    let chrome_h = FOOTER_HEIGHT
        + BORDER_Y
        + if has_docs_strip {
            DOCS_STRIP_HEIGHT
        } else {
            0.0
        };
    let min_list_h = ROW_HEIGHT * 2.0 + ROW_GAP + LIST_PAD_Y;
    let max_list_h = (anchor.estimated_height - chrome_h).clamp(min_list_h, MAX_LIST_HEIGHT);
    let show_desc_col = show_descriptions && anchor.width >= 310.0;
    let desc_max_w = if anchor.width < 360.0 { 116.0 } else { 148.0 };

    let mut rows = div()
        .id(("intellisense-rows", ctx.pane_id.as_u64()))
        .w_full()
        .max_h(px(max_list_h))
        .min_h(px(0.0))
        .overflow_y_scroll()
        .p(px(4.0))
        .flex()
        .flex_col()
        .gap(px(ROW_GAP));

    for (idx, item) in items.iter().enumerate() {
        let is_selected = idx == selected_idx;
        rows = rows.child(render_completion_row(
            idx,
            item,
            is_selected,
            show_desc_col,
            desc_max_w,
            theme,
            view,
            sink,
        ));
    }

    // Subtle keybinding footer (progressively hides lower-priority hints on narrow split panes)
    let nav_hint = view.t("intellisense.popup.hint.navigate");
    let accept_hint = view.t("intellisense.popup.hint.accept");
    let dismiss_hint = view.t("intellisense.popup.hint.dismiss");
    let counter = format!("{}/{}", selected_idx + 1, items.len());

    let mut hints_row = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0));

    if anchor.width >= 230.0 {
        hints_row = hints_row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("↑↓ {nav_hint}")),
        );
    }
    hints_row = hints_row.child(div().flex_shrink_0().whitespace_nowrap().child(
        if enter_accepts {
            format!("Tab/↵ {accept_hint}")
        } else {
            format!("Tab {accept_hint}")
        },
    ));
    if anchor.width >= 290.0 {
        hints_row = hints_row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("Esc {dismiss_hint}")),
        );
    }

    let footer = div()
        .h(px(FOOTER_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
        .bg(ct.control_bg)
        .border_t_1()
        .border_color(glass.divider)
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .text_size(px(10.5))
        .text_color(theme.text_muted)
        .child(hints_row)
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .child(counter),
        );

    let mut surface = div()
        .id(("intellisense-popup-surface", ctx.pane_id.as_u64()))
        .relative()
        .w_full()
        .rounded(px(ct.radius_md))
        .when(!ct.acrylic_blur, |d| d.bg(ct.popover_bg))
        .border_1()
        .border_color(ct.border_overlay)
        .shadow(ct.popover_shadow(&motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingPopover, ct.popover_bg, ct)
                .radius(ct.radius_md),
        )
        .when(!ct.acrylic_blur, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(ct.specular_rim),
            )
        })
        .child(rows.smooth_scroll_with(scroll_handle));

    if let Some(doc_text) = selected_desc {
        surface = surface.child(
            div()
                .h(px(DOCS_STRIP_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .px(px(10.0))
                .bg(ct.control_bg)
                .border_t_1()
                .border_color(glass.divider)
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(doc_text),
                ),
        );
    }

    let surface = surface.child(footer);

    let animated_surface: AnyElement = if popup_should_animate(&motion, view.reduce_motion) {
        let edge = popup_popover_edge(anchor.flipped_above);
        let travel = if motion.page_slide_motion {
            POPUP_ENTER_TRAVEL_PX
        } else {
            0.0
        };
        let (dx, dy) = edge.enter_offset(travel);
        let anim = motion.build_animation(motion.popover_duration, motion.panel_easing);
        PrepaintMotionElement::new(surface, point(px(0.0), px(0.0)), false)
            .with_animation(
                ("intellisense-popup-enter", open_epoch),
                anim,
                move |el, t| {
                    let inv = 1.0 - t;
                    el.with_offset(point(px(dx * inv), px(dy * inv)))
                        .map_element(|inner| inner.opacity(t.clamp(0.0, 1.0)))
                },
            )
            .into_any_element()
    } else {
        surface.into_any_element()
    };

    div()
        .id(("intellisense-popup", ctx.pane_id.as_u64()))
        .absolute()
        .left(px(anchor.left))
        .top(px(anchor.top))
        .w(px(anchor.width))
        .child(animated_surface)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_completion_row(
    idx: usize,
    item: &CompletionItem,
    is_selected: bool,
    show_descriptions: bool,
    desc_max_w: f32,
    theme: &ResolvedTheme,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = theme.components;
    let motion = view.effective_motion();
    let (icon, badge_tone) = kind_visual_tokens(item.kind);
    let badge_text = view.t(item.kind.badge_i18n_key()).into_owned();

    // Build label with contiguous bold/accent matched runs (strictly single-line, protected min-width)
    let mut label_el = div()
        .flex_1()
        .min_w(px(80.0))
        .flex()
        .flex_row()
        .items_center()
        .overflow_hidden()
        .text_size(px(12.0));

    let runs = split_highlight_runs(&item.label, &item.match_indices);
    for (slice, matched) in runs {
        let mut span = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .child(slice.to_string());
        if matched {
            span = span.font_weight(FontWeight::SEMIBOLD).text_color(ct.accent);
        } else {
            span = span.text_color(ct.text);
        }
        label_el = label_el.child(span);
    }

    let mut left_group = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .overflow_hidden()
        .child(
            Badge::new(badge_text, &ct)
                .tone(badge_tone)
                .icon(icon)
                .size(ControlSize::Xs),
        )
        .child(label_el);

    if let Some(detail) = item.detail.as_deref()
        && !detail.is_empty()
    {
        left_group = left_group.child(
            Badge::new(detail.to_string(), &ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs)
                .max_width(88.0),
        );
    }

    let description =
        (show_descriptions && !item.description.is_empty()).then(|| item.description.clone());
    let click_sink = Rc::clone(sink);
    let allow_detent = !motion.effective_reduced_motion();
    let target = if is_selected { 1.0 } else { 0.0 };

    with_motion_value(
        ("intellisense-item", idx),
        div(),
        target,
        &motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.micro,
        move |root, t| {
            let clamped = t.clamp(0.0, 1.0);
            let row_bg = lerp_hsla(transparent_black(), ct.accent_subtle, clamped);
            let hover_bg = if is_selected {
                ct.accent_subtle_hover()
            } else {
                ct.control_hover
            };
            let active_bg = if is_selected {
                ct.accent_subtle_pressed()
            } else {
                ct.control_active
            };

            let mut row = root
                .id("intellisense-item-body")
                .h(px(ROW_HEIGHT))
                .w_full()
                .flex_shrink_0()
                .px(px(6.0))
                .rounded(px(ct.radius_sm))
                .overflow_hidden()
                .bg(row_bg)
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    click_sink(
                        HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::AcceptIndex(idx)),
                        window,
                        cx,
                    );
                })
                .child(left_group);

            if let Some(desc) = description {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .max_w(px(desc_max_w))
                        .text_size(px(10.5))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(desc),
                );
            }

            div().w_full().child(row)
        },
    )
    .channel(MotionChannel::Control)
    .into_any_element()
}

fn kind_visual_tokens(kind: CompletionKind) -> (IconName, Tone) {
    match kind {
        CompletionKind::Command => (IconName::Terminal, Tone::Accent),
        CompletionKind::Subcommand => (IconName::ChevronRight, Tone::Accent),
        CompletionKind::Flag => (IconName::Sliders, Tone::Warning),
        CompletionKind::History => (IconName::RotateCcw, Tone::Neutral),
        CompletionKind::Path => (IconName::Folder, Tone::Success),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn anchor_places_below_cursor_and_flips_above_near_bottom_edge() {
        let pane = Bounds::new(point(px(100.0), px(50.0)), size(px(800.0), px(500.0)));

        // Near top-left -> anchors directly below cursor
        let cursor_top = Bounds::new(point(px(140.0), px(90.0)), size(px(9.0), px(18.0)));
        let a = compute_popup_anchor(pane, cursor_top, 18.0, 6);
        assert!(!a.flipped_above);
        assert_eq!(a.left, 40.0);
        assert!((a.top - (40.0 + 18.0 + CURSOR_GAP)).abs() < 0.01);

        // Near bottom-right -> flips cleanly above cursor AND clamps horizontally inside pane
        let cursor_bottom = Bounds::new(point(px(820.0), px(500.0)), size(px(9.0), px(18.0)));
        let b = compute_popup_anchor(pane, cursor_bottom, 18.0, 6);
        assert!(b.flipped_above);
        assert!(b.top < 450.0);
        assert!(b.left + b.width <= 800.0 - EDGE_MARGIN + 0.01);
    }

    #[test]
    fn anchor_clamps_width_and_height_inside_narrow_and_short_panes() {
        // Narrow & short split pane with 16 items must clamp width to pane_w - 16 and cap height
        let small_pane = Bounds::new(point(px(50.0), px(20.0)), size(px(260.0), px(210.0)));
        let cursor = Bounds::new(point(px(280.0), px(180.0)), size(px(8.0), px(18.0)));
        let a = compute_popup_anchor(small_pane, cursor, 18.0, 16);
        assert!(
            (a.width - 244.0).abs() < 0.01,
            "expected clamped width 244, got {}",
            a.width
        );
        assert!(a.left >= EDGE_MARGIN - 0.01);
        assert!(a.left + a.width <= 260.0 - EDGE_MARGIN + 0.01);
        assert!(a.top >= EDGE_MARGIN - 0.01);
        assert!(
            a.top + a.estimated_height <= 210.0 - EDGE_MARGIN + 0.01,
            "popup overflows short pane: top={} h={}",
            a.top,
            a.estimated_height
        );
    }

    #[test]
    fn split_highlight_runs_groups_contiguous_indices_utf8_safely() {
        let runs = split_highlight_runs("checkout", &[0, 1, 5, 6]);
        assert_eq!(
            runs,
            vec![("ch", true), ("eck", false), ("ou", true), ("t", false)]
        );
        assert_eq!(split_highlight_runs("git", &[]), vec![("git", false)]);
        assert_eq!(
            split_highlight_runs("中文路径", &[0, 2]),
            vec![("中", true), ("文", false), ("路", true), ("径", false)]
        );
    }

    #[test]
    fn popup_edge_and_motion_degradation_match_anchor_and_low_end_policy() {
        assert_eq!(popup_popover_edge(false), PopoverEdge::Top);
        assert_eq!(popup_popover_edge(true), PopoverEdge::Bottom);
        assert_eq!(
            popup_popover_edge(false).enter_offset(POPUP_ENTER_TRAVEL_PX),
            (0.0, -6.0)
        );
        assert_eq!(
            popup_popover_edge(true).enter_offset(POPUP_ENTER_TRAVEL_PX),
            (0.0, 6.0)
        );

        assert!(popup_should_animate(&MotionPolicy::ultra(), false));
        assert!(popup_should_animate(&MotionPolicy::balanced(), false));
        assert!(!popup_should_animate(&MotionPolicy::ultra(), true));
        assert!(!popup_should_animate(&MotionPolicy::low_end(), false));
        assert!(!popup_should_animate(&MotionPolicy::minimal(), false));
        assert!(!popup_should_animate(&MotionPolicy::instant(), false));
    }
}
