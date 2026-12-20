//! VSCode-style cursor-anchored IntelliSense completion popup renderer.

use crate::engine::{CompletionItem, CompletionKind};
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, IconName, PaneOverlayContext, ResolvedTheme,
    WorkspaceRenderView, overlay_shadow, render_icon, rgb_to_hsla,
};
use std::rc::Rc;

const POPUP_MAX_WIDTH: f32 = 396.0;
const POPUP_MIN_WIDTH: f32 = 180.0;
const ROW_HEIGHT: f32 = 26.0;
const MAX_LIST_HEIGHT: f32 = 260.0;
const FOOTER_HEIGHT: f32 = 24.0;
const VERTICAL_PADDING: f32 = 10.0;
const CURSOR_GAP: f32 = 4.0;
const EDGE_MARGIN: f32 = 8.0;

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
    let max_list_h = (pane_h - EDGE_MARGIN * 2.0 - FOOTER_HEIGHT - VERTICAL_PADDING)
        .clamp(ROW_HEIGHT * 2.0, MAX_LIST_HEIGHT);
    let list_h = ((item_count.max(1) as f32) * ROW_HEIGHT).min(max_list_h);
    let estimated_height = list_h + FOOTER_HEIGHT + VERTICAL_PADDING;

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
pub fn render_completion_popup(
    items: &[CompletionItem],
    selected: usize,
    show_descriptions: bool,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let anchor = compute_popup_anchor(
        ctx.pane_bounds,
        ctx.cursor_rect,
        ctx.line_height,
        items.len(),
    );
    let selected_idx = selected.min(items.len().saturating_sub(1));
    let max_list_h = (anchor.estimated_height - FOOTER_HEIGHT - VERTICAL_PADDING)
        .clamp(ROW_HEIGHT * 2.0, MAX_LIST_HEIGHT);
    let show_desc_col = show_descriptions && anchor.width >= 300.0;

    let mut rows = div()
        .id(("intellisense-rows", ctx.pane_id.as_u64()))
        .w_full()
        .max_h(px(max_list_h))
        .min_h(px(0.0))
        .overflow_y_scroll()
        .p(px(4.0))
        .flex()
        .flex_col()
        .gap(px(1.0));

    for (idx, item) in items.iter().enumerate() {
        let is_selected = idx == selected_idx;
        rows = rows.child(render_completion_row(
            idx,
            item,
            is_selected,
            show_desc_col,
            theme,
            &glass,
            view,
            sink,
        ));
    }

    // Subtle keybinding footer
    let nav_hint = view.t("intellisense.popup.hint.navigate");
    let accept_hint = view.t("intellisense.popup.hint.accept");
    let dismiss_hint = view.t("intellisense.popup.hint.dismiss");
    let counter = format!("{}/{}", selected_idx + 1, items.len());

    let footer = div()
        .h(px(FOOTER_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(px(8.0))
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
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("↑↓ {nav_hint}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("Tab/↵ {accept_hint}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(format!("Esc {dismiss_hint}")),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .child(counter),
        );

    div()
        .id(("intellisense-popup", ctx.pane_id.as_u64()))
        .absolute()
        .left(px(anchor.left))
        .top(px(anchor.top))
        .w(px(anchor.width))
        .rounded(px(8.0))
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(overlay_shadow(theme))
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
        .child(rows)
        .child(footer)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_completion_row(
    idx: usize,
    item: &CompletionItem,
    is_selected: bool,
    show_descriptions: bool,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let (icon, badge_fg, badge_bg) = kind_visual_tokens(item.kind, theme);
    let badge_text = view.t(item.kind.badge_i18n_key()).into_owned();
    let row_bg = if is_selected {
        glass.accent_tint
    } else {
        gpui::transparent_black()
    };
    let hover_bg = if is_selected {
        glass.accent_tint
    } else {
        glass.control_hover_bg
    };

    // Build label with contiguous bold/accent matched runs (strictly single-line)
    let mut label_el = div()
        .flex_1()
        .min_w(px(0.0))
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
            span = span
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent);
        } else {
            span = span.text_color(theme.text);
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
        // Kind icon + tiny semantic pill
        .child(
            div()
                .h(px(17.0))
                .px(px(4.5))
                .rounded(px(4.0))
                .bg(badge_bg)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(render_icon(icon, ICON_SM - 3.0, badge_fg).flex_shrink_0())
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(badge_fg)
                        .child(badge_text),
                ),
        )
        .child(label_el);

    if let Some(detail) = item.detail.as_deref()
        && !detail.is_empty()
    {
        left_group = left_group.child(
            div()
                .px(px(4.0))
                .py(px(0.5))
                .rounded(px(3.0))
                .bg(glass.pill_bg)
                .max_w(px(84.0))
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .flex_shrink_0()
                .child(detail.to_string()),
        );
    }

    let click_sink = Rc::clone(sink);
    let mut row = div()
        .id(("intellisense-item", idx))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .px(px(6.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .bg(row_bg)
        .hover(move |s| s.bg(hover_bg))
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

    if show_descriptions && !item.description.is_empty() {
        row = row.child(
            div()
                .min_w(px(0.0))
                .max_w(px(140.0))
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(item.description.clone()),
        );
    }

    row.into_any_element()
}

fn kind_visual_tokens(kind: CompletionKind, theme: &ResolvedTheme) -> (IconName, Hsla, Hsla) {
    let alpha = if theme.palette.is_light { 0.14 } else { 0.16 };
    match kind {
        CompletionKind::Command => (
            IconName::Terminal,
            theme.accent,
            rgb_to_hsla(theme.palette.colors.accent, alpha),
        ),
        CompletionKind::Subcommand => {
            let sub_rgb = if theme.palette.is_light {
                theme
                    .palette
                    .ansi
                    .cyan
                    .lerp(theme.palette.colors.text, 0.35)
            } else {
                theme.palette.ansi.cyan
            };
            (
                IconName::ChevronRight,
                rgb_to_hsla(sub_rgb, 1.0),
                rgb_to_hsla(sub_rgb, alpha),
            )
        }
        CompletionKind::Flag => (
            IconName::Sliders,
            theme.warning,
            rgb_to_hsla(theme.palette.colors.warning, alpha),
        ),
        CompletionKind::History => (IconName::RotateCcw, theme.text_muted, theme.pill_bg),
        CompletionKind::Path => (
            IconName::Folder,
            theme.success,
            rgb_to_hsla(theme.palette.colors.success, alpha),
        ),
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
}
