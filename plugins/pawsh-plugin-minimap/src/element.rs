//! GPU-painted GPUI 0.3 [`Element`] rendering the terminal scrollback minimap overview,
//! interactive viewport thumb indicator, click/drag scrubbing, and search match markers.

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Style, Window, fill, outline, point, px,
    relative, size,
};
use pawsh_core::{MinimapSnapshot, SearchMatchSnapshot, SessionId};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{HostActionSink, ResolvedTheme, rgb_to_hsla};
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const TRACK_PAD_Y: f32 = 6.0;
const MIN_SLIDER_HEIGHT: f32 = 18.0;
const MAX_RUNS_PER_ROW: usize = 6;

/// Custom GPU-quad GPUI [`Element`] painting a terminal scrollback minimap rail.
pub struct MinimapElement {
    id: ElementId,
    session_id: SessionId,
    width_px: f32,
    opacity: f32,
    reserve_space: bool,
    display_offset: usize,
    scroll_pos_lines: f32,
    history_size: usize,
    screen_rows: usize,
    minimap: Arc<MinimapSnapshot>,
    search_matches: Option<Arc<SearchMatchSnapshot>>,
    theme: Arc<ResolvedTheme>,
    dragging: Arc<AtomicBool>,
    sink: HostActionSink,
}

impl MinimapElement {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: SessionId,
        width_px: f32,
        opacity: f32,
        reserve_space: bool,
        display_offset: usize,
        scroll_pos_lines: f32,
        history_size: usize,
        screen_rows: usize,
        minimap: Arc<MinimapSnapshot>,
        search_matches: Option<Arc<SearchMatchSnapshot>>,
        theme: Arc<ResolvedTheme>,
        dragging: Arc<AtomicBool>,
        sink: HostActionSink,
    ) -> Self {
        Self {
            id: ElementId::from(("pawsh-minimap-canvas", session_id.as_u64())),
            session_id,
            width_px,
            opacity: opacity.clamp(0.25, 1.0),
            reserve_space,
            display_offset,
            scroll_pos_lines,
            history_size,
            screen_rows: screen_rows.max(1),
            minimap,
            search_matches,
            theme,
            dragging,
            sink,
        }
    }
}

#[doc(hidden)]
pub struct MinimapPrepaint {
    hitbox: Hitbox,
}

impl Element for MinimapElement {
    type RequestLayoutState = ();
    type PrepaintState = MinimapPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(self.width_px).into();
        style.size.height = relative(1.0).into();
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        MinimapPrepaint { hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let bounds_x: f32 = bounds.origin.x.into();
        let bounds_y: f32 = bounds.origin.y.into();
        let bounds_w: f32 = bounds.size.width.into();
        let bounds_h: f32 = bounds.size.height.into();
        if bounds_w < 16.0 || bounds_h < 24.0 {
            return;
        }

        let is_hovered = prepaint.hitbox.is_hovered(window);
        let is_dragging = self.dragging.load(Ordering::Acquire);

        // Register pointer scrubbing handlers (click jump + continuous drag + window-level mouse up).
        let session_id = self.session_id;
        let history_size = self.history_size;
        let screen_rows = self.screen_rows;

        if history_size > 0 {
            let hitbox = prepaint.hitbox.clone();
            let drag_down = Arc::clone(&self.dragging);
            let sink_down = Rc::clone(&self.sink);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    cx.stop_propagation();
                    drag_down.store(true, Ordering::Release);
                    let offset =
                        y_to_display_offset(event.position.y, bounds, history_size, screen_rows);
                    sink_down(
                        HostAction::SetSessionScrollOffset {
                            session_id,
                            display_offset: offset,
                        },
                        window,
                        cx,
                    );
                }
            });

            let drag_move = Arc::clone(&self.dragging);
            let sink_move = Rc::clone(&self.sink);
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && drag_move.load(Ordering::Acquire) {
                    if event.pressed_button == Some(MouseButton::Left) {
                        let offset = y_to_display_offset(
                            event.position.y,
                            bounds,
                            history_size,
                            screen_rows,
                        );
                        sink_move(
                            HostAction::SetSessionScrollOffset {
                                session_id,
                                display_offset: offset,
                            },
                            window,
                            cx,
                        );
                    } else {
                        drag_move.store(false, Ordering::Release);
                    }
                }
            });

            let drag_up = Arc::clone(&self.dragging);
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, _cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    drag_up.store(false, Ordering::Release);
                }
            });
        }

        let track_top = bounds_y + TRACK_PAD_Y;
        let track_h = (bounds_h - TRACK_PAD_Y * 2.0).max(16.0);
        let inner_x = bounds_x + 6.0;
        let inner_w = (bounds_w - 11.0).max(8.0);

        let total_lines = self.minimap.total_lines.max(self.screen_rows).max(1);
        let (slider_y, slider_h) = compute_viewport_slider(
            track_top,
            track_h,
            self.scroll_pos_lines.max(0.0),
            self.display_offset,
            self.history_size,
            self.screen_rows,
            total_lines,
        );

        let alpha = self.opacity;
        let rail_bg_alpha = if self.reserve_space {
            (0.45 * alpha).clamp(0.10, 0.85)
        } else {
            (0.68 * alpha).clamp(0.18, 0.88)
        };
        let rail_bg = rgb_to_hsla(self.theme.palette.colors.surface, rail_bg_alpha);
        let mut divider_col = self.theme.divider_hairline;
        divider_col.a *= alpha;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // 1) Minimap backdrop rail & left hairline border
            window.paint_quad(fill(bounds, rail_bg));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(bounds_x), px(bounds_y)),
                    size(px(1.0), px(bounds_h)),
                ),
                divider_col,
            ));

            // 2) Visible viewport indicator band (behind miniature bars for crisp readability)
            let slider_bounds = Bounds::new(
                point(px(bounds_x + 2.0), px(slider_y)),
                size(px((bounds_w - 4.0).max(4.0)), px(slider_h)),
            );
            let slider_alpha = if is_dragging {
                0.24
            } else if is_hovered {
                0.18
            } else {
                0.12
            };
            let slider_fill = rgb_to_hsla(self.theme.palette.colors.accent, slider_alpha * alpha);
            let mut slider_quad = fill(slider_bounds, slider_fill);
            slider_quad.corner_radii = Corners::all(px(3.0));
            window.paint_quad(slider_quad);

            let border_alpha = if is_dragging {
                0.65
            } else if is_hovered {
                0.42
            } else {
                0.22
            };
            let slider_border =
                rgb_to_hsla(self.theme.palette.colors.accent, border_alpha * alpha);
            window.paint_quad(outline(slider_bounds, slider_border, BorderStyle::Solid));

            // 3) Batched GPU quads for strided text density & dominant syntax colors
            let buckets = &self.minimap.buckets;
            if !buckets.is_empty() {
                let bucket_count = buckets.len() as f32;
                let row_step = track_h / bucket_count;
                let bar_h = row_step.clamp(1.0, 2.0);
                let mut default_bar_color = self.theme.text_muted;
                default_bar_color.a = 0.42 * alpha;

                let mut runs = [(0u8, 0u8); MAX_RUNS_PER_ROW];

                for (idx, bucket) in buckets.iter().enumerate() {
                    if !bucket.has_content || bucket.occupancy_mask == 0 {
                        continue;
                    }
                    let row_y = track_top + idx as f32 * row_step;
                    let color = bucket.dominant_color.map_or(default_bar_color, |rgb| {
                        rgb_to_hsla(rgb, 0.62 * alpha)
                    });
                    let run_count = extract_mask_runs(bucket.occupancy_mask, &mut runs);
                    for &(start_bit, end_bit) in &runs[..run_count] {
                        let x0 = inner_x + (f32::from(start_bit) / 64.0) * inner_w;
                        let x1 = inner_x + (f32::from(end_bit) / 64.0) * inner_w;
                        let w = (x1 - x0).max(1.5);
                        window.paint_quad(fill(
                            Bounds::new(point(px(x0), px(row_y)), size(px(w), px(bar_h))),
                            color,
                        ));
                    }
                }
            }

            // 4) Search match markers mapped vertically across scrollback (deduplicated by 2px bucket)
            if let Some(search) = &self.search_matches
                && !search.matches.is_empty()
            {
                let base_abs = self.minimap.abs_top_history_line;
                let denom = total_lines.max(1) as f32;
                let marker_color = Hsla {
                    h: 0.11,
                    s: 0.92,
                    l: if self.theme.palette.is_light {
                        0.48
                    } else {
                        0.58
                    },
                    a: 0.85 * alpha,
                };
                let active_marker_color = Hsla {
                    h: 0.08,
                    s: 0.98,
                    l: 0.54,
                    a: 0.98,
                };

                let mut last_bucket_y: i32 = i32::MIN;
                for m in search.matches.iter() {
                    let rel = m.abs_line.saturating_sub(base_abs) as f32;
                    let frac = (rel / denom).clamp(0.0, 1.0);
                    let y = track_top + frac * (track_h - 2.0).max(0.0);
                    let y_bucket = (y * 0.5).floor() as i32;
                    if y_bucket == last_bucket_y {
                        continue;
                    }
                    last_bucket_y = y_bucket;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(bounds_x + 3.0), px(y)),
                            size(px((bounds_w - 6.0).max(4.0)), px(2.0)),
                        ),
                        marker_color,
                    ));
                }

                // Paint active match marker prominently on top.
                if let Some(active) = search.active_match() {
                    let rel = active.abs_line.saturating_sub(base_abs) as f32;
                    let frac = (rel / denom).clamp(0.0, 1.0);
                    let y = track_top + frac * (track_h - 3.0).max(0.0);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(bounds_x + 2.0), px(y)),
                            size(px((bounds_w - 4.0).max(4.0)), px(3.0)),
                        ),
                        active_marker_color,
                    ));
                }
            }
        });
    }
}

/// Computes the vertical `(slider_y, slider_h)` of the visible viewport band inside the minimap.
#[inline]
pub fn compute_viewport_slider(
    track_top: f32,
    track_h: f32,
    scroll_pos_lines: f32,
    display_offset: usize,
    history_size: usize,
    screen_rows: usize,
    total_lines: usize,
) -> (f32, f32) {
    let total = total_lines.max(screen_rows).max(1) as f32;
    let slider_h = ((screen_rows.max(1) as f32 / total) * track_h)
        .clamp(MIN_SLIDER_HEIGHT.min(track_h), track_h);
    if history_size == 0 {
        return (track_top, track_h);
    }
    let pos = if scroll_pos_lines > 0.001 {
        scroll_pos_lines
    } else {
        display_offset as f32
    };
    let frac_from_top = 1.0 - (pos / history_size as f32).clamp(0.0, 1.0);
    let slider_y = track_top + frac_from_top * (track_h - slider_h).max(0.0);
    (slider_y, slider_h)
}

/// Maps a pointer window `y` coordinate inside the minimap rail into a target `display_offset`
/// (`history_size` at top -> `0` live bottom), centering the viewport slider under the pointer.
#[inline]
pub fn y_to_display_offset(
    window_y: Pixels,
    bounds: Bounds<Pixels>,
    history_size: usize,
    screen_rows: usize,
) -> usize {
    if history_size == 0 {
        return 0;
    }
    let bounds_y: f32 = bounds.origin.y.into();
    let bounds_h: f32 = bounds.size.height.into();
    let track_top = bounds_y + TRACK_PAD_Y;
    let track_h = (bounds_h - TRACK_PAD_Y * 2.0).max(16.0);
    let total = history_size.saturating_add(screen_rows.max(1)) as f32;
    let slider_h = ((screen_rows.max(1) as f32 / total) * track_h)
        .clamp(MIN_SLIDER_HEIGHT.min(track_h), track_h);
    let scrollable_h = (track_h - slider_h).max(1.0);

    let pointer_y: f32 = window_y.into();
    let desired_top = (pointer_y - track_top - slider_h * 0.5).clamp(0.0, scrollable_h);
    let frac_from_top = (desired_top / scrollable_h).clamp(0.0, 1.0);
    ((1.0 - frac_from_top) * history_size as f32).round() as usize
}

/// Extracts up to `out.len()` contiguous `(start_bit, end_bit)` horizontal runs from a 64-bit
/// column occupancy mask, bridging single-bit inter-word gaps for clean miniature code lines.
#[inline]
pub fn extract_mask_runs(raw_mask: u64, out: &mut [(u8, u8)]) -> usize {
    if raw_mask == 0 || out.is_empty() {
        return 0;
    }
    // Bridge isolated 1-bit gaps (e.g. single spaces between tokens) so lines render smoothly.
    let mut mask = raw_mask | ((raw_mask << 1) & (raw_mask >> 1));
    let mut count = 0usize;

    while mask != 0 && count < out.len() {
        let start = mask.trailing_zeros() as u8;
        let shifted = mask >> start;
        let run_len = (!shifted).trailing_zeros() as u8;
        let end = start.saturating_add(run_len).min(64);
        out[count] = (start, end);
        count += 1;

        if end >= 64 {
            break;
        }
        // Clear all bits below `end` to find the next contiguous run.
        mask &= !((1u64 << end) - 1);
    }

    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_mask_runs_coalesces_single_bit_gaps_and_splits_wide_gaps() {
        let mut runs = [(0u8, 0u8); 6];
        // Bits 0..3, gap at 3, bits 4..6 -> bridged into single run 0..6; wide gap then 20..24.
        let mask = 0b0000_0111u64 | (0b0011u64 << 4) | (0b1111u64 << 20);
        let n = extract_mask_runs(mask, &mut runs);
        assert_eq!(n, 2);
        assert_eq!(runs[0], (0, 6));
        assert_eq!(runs[1], (20, 24));

        // Full 64-bit line produces single (0, 64) run without shift overflow.
        let n_full = extract_mask_runs(u64::MAX, &mut runs);
        assert_eq!(n_full, 1);
        assert_eq!(runs[0], (0, 64));
    }

    #[test]
    fn y_to_display_offset_maps_top_middle_and_bottom_accurately() {
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(72.0), px(412.0)));
        // Top -> oldest history (1000)
        assert_eq!(y_to_display_offset(px(6.0), bounds, 1000, 40), 1000);
        // Bottom -> live bottom (0)
        assert_eq!(y_to_display_offset(px(406.0), bounds, 1000, 40), 0);
        // Exact center -> ~500
        let mid = y_to_display_offset(px(206.0), bounds, 1000, 40);
        assert!((495..=505).contains(&mid), "unexpected mid offset {mid}");
    }
}
