//! GPU-painted GPUI 0.3 [`Element`] rendering the terminal scrollback minimap overview,
//! interactive viewport thumb indicator, click/drag scrubbing, and search match markers.

use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Style, Window, fill, outline, point, px,
    relative, size,
};
use parking_lot::Mutex;
use pawsh_core::{
    MinimapRun, MinimapSnapshot, PromptMark, PromptMarkStatus, SearchMatchSnapshot, SessionId,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{HostActionSink, ResolvedTheme, rgb_to_hsla};
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const TRACK_PAD_Y: f32 = 6.0;
const MIN_SLIDER_HEIGHT: f32 = 18.0;
const MAX_RUNS_PER_ROW: usize = 6;

/// Per-session cache of deduplicated 2 px Y-bucketed search tick offsets (relative to `track_top`)
/// keyed by `(snapshot_ptr, search_generation, total_lines, abs_top_line, track_h_bits)`.
///
/// Mirrors `TerminalCanvasCache::ensure_search_tick_offsets`, eliminating the `O(matches)`
/// per-paint scan over up to 100k search matches when painting the minimap rail.
#[derive(Debug, Default)]
pub struct MinimapSearchTickCache {
    snapshot: Option<Arc<SearchMatchSnapshot>>,
    search_generation: u64,
    total_lines: usize,
    abs_top_line: u64,
    track_h_bits: u32,
    offsets: Vec<f32>,
    rebuilds: u64,
}

impl MinimapSearchTickCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensures deduplicated 2 px Y-bucketed marker offsets (relative to `track_top`) are
    /// up-to-date for `(search, total_lines, abs_top_line, track_h)` and returns them.
    pub fn ensure_offsets(
        &mut self,
        search: &Arc<SearchMatchSnapshot>,
        total_lines: usize,
        abs_top_line: u64,
        track_h: f32,
    ) -> &[f32] {
        let track_h_bits = track_h.to_bits();
        let hit = self.snapshot.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(cached, search)
                && self.search_generation == search.generation
                && self.total_lines == total_lines
                && self.abs_top_line == abs_top_line
                && self.track_h_bits == track_h_bits
        });
        if !hit {
            self.offsets.clear();
            if total_lines > 0 && !search.matches.is_empty() {
                let denom = total_lines as f32;
                let span_h = (track_h - 2.0).max(0.0);
                let max_abs_line =
                    abs_top_line.saturating_add(total_lines.saturating_sub(1) as u64);
                let mut last_bucket_y: i32 = i32::MIN;
                for m in search.matches.iter() {
                    let raw_end = m.effective_end_abs_line();
                    if raw_end < abs_top_line || m.abs_line > max_abs_line {
                        continue;
                    }
                    let start_line = m.abs_line.max(abs_top_line);
                    let end_line = raw_end.min(max_abs_line);
                    for line in start_line..=end_line {
                        let rel = line.saturating_sub(abs_top_line) as f32;
                        let frac = (rel / denom).clamp(0.0, 1.0);
                        let rel_y = frac * span_h;
                        let bucket_f = (rel_y * 0.5).floor();
                        let y_bucket = if bucket_f.is_finite() {
                            let clamped = f64::from(bucket_f).clamp(0.0, f64::from(i32::MAX));
                            #[expect(
                                clippy::cast_possible_truncation,
                                reason = "minimap search-tick vertical bucket index is finite and clamped into i32 bounds via exact f64 bounds"
                            )]
                            {
                                clamped as i32
                            }
                        } else {
                            i32::MAX
                        };
                        if y_bucket == last_bucket_y {
                            continue;
                        }
                        last_bucket_y = y_bucket;
                        self.offsets.push(rel_y);
                    }
                }
            }
            self.snapshot = Some(Arc::clone(search));
            self.search_generation = search.generation;
            self.total_lines = total_lines;
            self.abs_top_line = abs_top_line;
            self.track_h_bits = track_h_bits;
            self.rebuilds = self.rebuilds.saturating_add(1);
        }
        &self.offsets
    }

    /// Drops any retained [`SearchMatchSnapshot`] reference and clears cached offsets.
    pub fn clear(&mut self) {
        if self.snapshot.is_some() {
            self.snapshot = None;
            self.offsets.clear();
        }
    }

    /// Total number of cache rebuilds executed (diagnostic / test verification).
    #[inline]
    #[must_use]
    pub const fn rebuilds(&self) -> u64 {
        self.rebuilds
    }
}

/// Deduplicated OSC 133 prompt tick positioned relative to the minimap track top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimapPromptTick {
    pub rel_y: f32,
    pub status: PromptMarkStatus,
}

/// Per-session cache of deduplicated 2 px Y-bucketed OSC 133 prompt ticks keyed by
/// `(marks_ptr, total_lines, abs_top_line, track_h_bits, tick_h_bits)`.
///
/// Preserves highest visual severity (`Failed > Running > Success > Neutral`) when multiple
/// prompts collapse into the same 2 px vertical pixel bucket.
#[derive(Debug, Default)]
pub struct MinimapPromptTickCache {
    marks: Option<Arc<[PromptMark]>>,
    total_lines: usize,
    abs_top_line: u64,
    track_h_bits: u32,
    tick_h_bits: u32,
    ticks: Vec<MinimapPromptTick>,
    rebuilds: u64,
}

impl MinimapPromptTickCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensures deduplicated 2 px Y-bucketed prompt mark ticks are up-to-date for
    /// `(marks, total_lines, abs_top_line, track_h, tick_h)` and returns them.
    pub fn ensure_ticks(
        &mut self,
        marks: &Arc<[PromptMark]>,
        total_lines: usize,
        abs_top_line: u64,
        track_h: f32,
        tick_h: f32,
    ) -> &[MinimapPromptTick] {
        let track_h_bits = track_h.to_bits();
        let tick_h_bits = tick_h.to_bits();
        let hit = self.marks.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(cached, marks)
                && self.total_lines == total_lines
                && self.abs_top_line == abs_top_line
                && self.track_h_bits == track_h_bits
                && self.tick_h_bits == tick_h_bits
        });
        if !hit {
            self.ticks.clear();
            if total_lines > 0 && !marks.is_empty() {
                let denom = total_lines as f32;
                let span_h = (track_h - tick_h).max(0.0);
                let end_abs_excl = abs_top_line.saturating_add(total_lines as u64);
                let mut last_bucket_y: i32 = i32::MIN;
                for mark in marks.iter() {
                    if mark.abs_line < abs_top_line || mark.abs_line >= end_abs_excl {
                        continue;
                    }
                    let rel = mark.abs_line.saturating_sub(abs_top_line) as f32;
                    let frac = (rel / denom).clamp(0.0, 1.0);
                    let rel_y = frac * span_h;
                    let bucket_f = (rel_y * 0.5).floor();
                    let y_bucket = if bucket_f.is_finite() {
                        let clamped = f64::from(bucket_f).clamp(0.0, f64::from(i32::MAX));
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "minimap prompt-tick vertical bucket index is finite and clamped into i32 bounds via exact f64 bounds"
                        )]
                        {
                            clamped as i32
                        }
                    } else {
                        i32::MAX
                    };
                    if y_bucket == last_bucket_y {
                        if let Some(prev) = self.ticks.last_mut()
                            && mark.status.priority() > prev.status.priority()
                        {
                            prev.status = mark.status;
                        }
                        continue;
                    }
                    last_bucket_y = y_bucket;
                    self.ticks.push(MinimapPromptTick {
                        rel_y,
                        status: mark.status,
                    });
                }
            }
            self.marks = Some(Arc::clone(marks));
            self.total_lines = total_lines;
            self.abs_top_line = abs_top_line;
            self.track_h_bits = track_h_bits;
            self.tick_h_bits = tick_h_bits;
            self.rebuilds = self.rebuilds.saturating_add(1);
        }
        &self.ticks
    }

    /// Drops any retained prompt mark slice reference and clears cached ticks.
    pub fn clear(&mut self) {
        if self.marks.is_some() {
            self.marks = None;
            self.ticks.clear();
        }
    }

    /// Total number of cache rebuilds executed (diagnostic / test verification).
    #[inline]
    #[must_use]
    pub const fn rebuilds(&self) -> u64 {
        self.rebuilds
    }
}

/// Resolves the prompt mark tick color for `status` respecting High-Contrast themes and opacity.
#[inline]
#[must_use]
pub fn resolve_minimap_prompt_tick_color(
    status: PromptMarkStatus,
    theme: &ResolvedTheme,
    opacity: f32,
) -> Hsla {
    let alpha = opacity.clamp(0.25, 1.0);
    if theme.palette.high_contrast {
        return match status {
            PromptMarkStatus::Failed => theme.danger,
            PromptMarkStatus::Running => theme.accent,
            PromptMarkStatus::Success => theme.success,
            PromptMarkStatus::Neutral => theme.text,
        };
    }
    let (mut color, base_alpha) = match status {
        PromptMarkStatus::Failed => (theme.danger, 0.94),
        PromptMarkStatus::Running => (theme.accent, 0.92),
        PromptMarkStatus::Success => (theme.success, 0.80),
        PromptMarkStatus::Neutral => (theme.accent, 0.56),
    };
    color.a = (base_alpha * alpha).clamp(0.20, 1.0);
    color
}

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
    search_tick_cache: Arc<Mutex<MinimapSearchTickCache>>,
    show_prompt_markers: bool,
    prompt_tick_cache: Arc<Mutex<MinimapPromptTickCache>>,
    theme: Arc<ResolvedTheme>,
    bold_as_bright: bool,
    dragging: Arc<AtomicBool>,
    sink: HostActionSink,
}

impl MinimapElement {
    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI custom element constructor receives session, layout, scroll, snapshot, theme, and interaction state"
    )]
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
        bold_as_bright: bool,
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
            search_tick_cache: Arc::new(Mutex::new(MinimapSearchTickCache::new())),
            show_prompt_markers: true,
            prompt_tick_cache: Arc::new(Mutex::new(MinimapPromptTickCache::new())),
            theme,
            bold_as_bright,
            dragging,
            sink,
        }
    }

    /// Attaches a persistent per-session [`MinimapSearchTickCache`] so deduplicated 2 px search
    /// tick offsets are computed once per `(search_generation, total_lines, abs_top_line, track_h)`
    /// rather than rescanning every match on every paint.
    #[must_use]
    pub fn with_search_tick_cache(mut self, cache: Arc<Mutex<MinimapSearchTickCache>>) -> Self {
        self.search_tick_cache = cache;
        self
    }

    /// Toggles OSC 133 prompt mark tick painting on this minimap rail.
    #[must_use]
    pub const fn with_prompt_markers(mut self, show: bool) -> Self {
        self.show_prompt_markers = show;
        self
    }

    /// Attaches a persistent per-session [`MinimapPromptTickCache`] so deduplicated 2 px
    /// prompt tick offsets are computed once per `(marks_ptr, total_lines, abs_top_line, track_h)`.
    #[must_use]
    pub fn with_prompt_tick_cache(mut self, cache: Arc<Mutex<MinimapPromptTickCache>>) -> Self {
        self.prompt_tick_cache = cache;
        self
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
        let raw_dragging = self.dragging.load(Ordering::Acquire);

        // Register pointer scrubbing handlers (click jump + continuous drag + window-level mouse up).
        let session_id = self.session_id;
        let history_size = self.history_size;
        let screen_rows = self.screen_rows;

        if history_size == 0 && raw_dragging {
            // Scrollback was cleared or alt-screen entered mid-drag: clear stuck drag latch.
            self.dragging.store(false, Ordering::Release);
        }
        let is_dragging = history_size > 0 && raw_dragging;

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

        let viewport_total_lines = self.history_size.saturating_add(self.screen_rows).max(1);
        let minimap_total_lines = self
            .minimap
            .total_lines
            .max(self.minimap.screen_rows)
            .max(1);
        let (slider_y, slider_h) = compute_viewport_slider(
            track_top,
            track_h,
            self.scroll_pos_lines.max(0.0),
            self.display_offset,
            self.history_size,
            self.screen_rows,
            viewport_total_lines,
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
            let slider_border = rgb_to_hsla(self.theme.palette.colors.accent, border_alpha * alpha);
            window.paint_quad(outline(slider_bounds, slider_border, BorderStyle::Solid));

            // 3) Batched GPU quads for strided text density & theme-resolved console font colors
            let buckets = &self.minimap.buckets;
            if !buckets.is_empty() {
                let bucket_count = buckets.len() as f32;
                let row_step = track_h / bucket_count;
                let bar_h = row_step.clamp(1.0, 2.0);
                let mut fallback_bar_color = self.theme.term_fg;
                fallback_bar_color.a = (0.46 * alpha).clamp(0.08, 1.0);

                let mut fallback_runs = [(0u8, 0u8); MAX_RUNS_PER_ROW];

                for (idx, bucket) in buckets.iter().enumerate() {
                    if !bucket.has_content {
                        continue;
                    }
                    let row_y = track_top + idx as f32 * row_step;
                    let colored_runs = bucket.runs();
                    if !colored_runs.is_empty() {
                        let max_right = inner_x + inner_w;
                        for (run_idx, &run) in colored_runs.iter().enumerate() {
                            if run.end_bin <= run.start_bin {
                                continue;
                            }
                            let x0 = inner_x + (f32::from(run.start_bin) / 64.0) * inner_w;
                            let x1 = inner_x + (f32::from(run.end_bin) / 64.0) * inner_w;
                            let touches_next = colored_runs
                                .get(run_idx + 1)
                                .is_some_and(|next| next.start_bin == run.end_bin);
                            let min_w = if touches_next { 1.0 } else { 1.5 };
                            let w = (x1 - x0).max(min_w).min((max_right - x0).max(1.0));
                            let color = resolve_minimap_run_color(
                                run,
                                &self.theme,
                                self.bold_as_bright,
                                alpha,
                            );
                            window.paint_quad(fill(
                                Bounds::new(point(px(x0), px(row_y)), size(px(w), px(bar_h))),
                                color,
                            ));
                        }
                    } else if bucket.occupancy_mask != 0 {
                        let color = bucket.dominant_color.map_or(fallback_bar_color, |rgb| {
                            rgb_to_hsla(rgb, (0.88 * alpha).clamp(0.08, 1.0))
                        });
                        let run_count =
                            extract_mask_runs(bucket.occupancy_mask, &mut fallback_runs);
                        for &(start_bit, end_bit) in &fallback_runs[..run_count] {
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
            }

            // 3.5) OSC 133 prompt mark ticks mapped vertically along the minimap rail
            if self.show_prompt_markers && !self.minimap.prompt_marks.is_empty() {
                let rem_scale = (f32::from(window.rem_size()) / 16.0).clamp(0.75, 2.0);
                let tick_h = (2.0 * rem_scale).round().clamp(2.0, 4.0);
                let notch_w = (3.5 * rem_scale).clamp(3.0, 5.0);
                let base_abs = self.minimap.abs_top_history_line;
                let rule_alpha = if self.theme.palette.high_contrast {
                    0.45
                } else {
                    0.18 * alpha
                };
                let rule_x = bounds_x + notch_w + 2.0;
                let rule_w = (bounds_w - notch_w - 4.0).max(0.0);

                let mut prompt_cache = self.prompt_tick_cache.lock();
                let ticks = prompt_cache.ensure_ticks(
                    &self.minimap.prompt_marks,
                    minimap_total_lines,
                    base_abs,
                    track_h,
                    tick_h,
                );
                for tick in ticks {
                    let y = track_top + tick.rel_y;
                    let color = resolve_minimap_prompt_tick_color(tick.status, &self.theme, alpha);
                    let mut notch = fill(
                        Bounds::new(
                            point(px(bounds_x + 1.5), px(y)),
                            size(px(notch_w), px(tick_h)),
                        ),
                        color,
                    );
                    notch.corner_radii = Corners::all(px(1.0));
                    window.paint_quad(notch);

                    if rule_w >= 4.0 {
                        let mut hairline_color = color;
                        hairline_color.a = (hairline_color.a * rule_alpha).clamp(0.06, 0.75);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(rule_x), px(y + (tick_h - 1.0) * 0.5)),
                                size(px(rule_w), px(1.0)),
                            ),
                            hairline_color,
                        ));
                    }
                }
            } else {
                self.prompt_tick_cache.lock().clear();
            }

            // 4) Search match markers mapped vertically across scrollback (cached 2px Y-buckets)
            if let Some(search) = &self.search_matches
                && !search.matches.is_empty()
            {
                let base_abs = self.minimap.abs_top_history_line;
                let denom = minimap_total_lines.max(1) as f32;
                let max_abs_line =
                    base_abs.saturating_add(minimap_total_lines.saturating_sub(1) as u64);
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

                {
                    let mut tick_cache = self.search_tick_cache.lock();
                    let offsets =
                        tick_cache.ensure_offsets(search, minimap_total_lines, base_abs, track_h);
                    let marker_w = (bounds_w - 6.0).max(4.0);
                    for &rel_y in offsets {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(bounds_x + 3.0), px(track_top + rel_y)),
                                size(px(marker_w), px(2.0)),
                            ),
                            marker_color,
                        ));
                    }
                }

                // Paint active match marker prominently on top when still within retained scrollback.
                if let Some(active) = search.active_match()
                    && active.effective_end_abs_line() >= base_abs
                    && active.abs_line <= max_abs_line
                {
                    let rel = active.abs_line.max(base_abs).saturating_sub(base_abs) as f32;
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
            } else {
                self.search_tick_cache.lock().clear();
            }
        });
    }
}

/// Resolves a [`MinimapRun`]'s symbolic console color and style flags against the active
/// [`ResolvedTheme`] so theme switches and Color Studio edits update minimap colors in O(1).
#[inline]
pub fn resolve_minimap_run_color(
    run: MinimapRun,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
    opacity: f32,
) -> Hsla {
    let is_bg_only = run.is_bg_only();
    let is_bold = run.is_bold();
    let is_dim = run.is_dim();

    let mut color = theme.resolve_packed_color(
        run.color,
        !is_bg_only,
        is_bold && !is_bg_only,
        bold_as_bright && !is_bg_only,
    );
    let base_alpha = if is_bg_only {
        0.55
    } else if run.color.is_default_fg() {
        if is_bold { 0.65 } else { 0.46 }
    } else if is_bold {
        0.96
    } else {
        0.88
    };
    let dim_scale = if is_dim { 0.62 } else { 1.0 };
    color.a = (base_alpha * dim_scale * opacity).clamp(0.08, 1.0);
    color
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
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "frac_from_top is clamped to [0.0, 1.0] so the scaled display offset is non-negative and bounded by history_size"
    )]
    let offset = (((1.0 - frac_from_top) * history_size as f32).round() as usize).min(history_size);
    offset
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
        let start = u8::try_from(mask.trailing_zeros()).unwrap_or(64);
        let shifted = mask >> start;
        let run_len = u8::try_from((!shifted).trailing_zeros()).unwrap_or(64);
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

    #[test]
    fn resolve_minimap_run_color_adapts_to_theme_bold_dim_and_rgb() {
        use pawsh_core::{
            MINIMAP_RUN_BG_ONLY, MINIMAP_RUN_BOLD, MINIMAP_RUN_DIM, PackedColor, RgbColor,
        };

        let dark = ResolvedTheme::core_default();
        let light = ResolvedTheme::core_light_default();

        // DefaultFg uses theme.term_fg on both dark and light themes.
        let def_run = MinimapRun::new(0, 10, PackedColor::DEFAULT_FG, 0);
        let def_dark = resolve_minimap_run_color(def_run, &dark, true, 1.0);
        assert_eq!(
            (def_dark.h, def_dark.s, def_dark.l),
            (dark.term_fg.h, dark.term_fg.s, dark.term_fg.l)
        );
        assert!((def_dark.a - 0.46).abs() < 1e-4);

        let def_light = resolve_minimap_run_color(def_run, &light, true, 1.0);
        assert_eq!(
            (def_light.h, def_light.s, def_light.l),
            (light.term_fg.h, light.term_fg.s, light.term_fg.l)
        );

        let def_bold = resolve_minimap_run_color(
            MinimapRun::new(0, 10, PackedColor::DEFAULT_FG, MINIMAP_RUN_BOLD),
            &dark,
            true,
            1.0,
        );
        assert!(def_bold.a > def_dark.a);

        let def_dim = resolve_minimap_run_color(
            MinimapRun::new(0, 10, PackedColor::DEFAULT_FG, MINIMAP_RUN_DIM),
            &dark,
            true,
            1.0,
        );
        assert!(def_dim.a < def_dark.a);

        // ANSI Indexed(1) promotes to bright ansi[9] when BOLD + bold_as_bright == true.
        let red_normal = resolve_minimap_run_color(
            MinimapRun::new(0, 8, PackedColor::indexed(1), 0),
            &dark,
            true,
            1.0,
        );
        assert_eq!(
            (red_normal.h, red_normal.s, red_normal.l),
            (dark.ansi[1].h, dark.ansi[1].s, dark.ansi[1].l)
        );
        assert!((red_normal.a - 0.88).abs() < 1e-4);

        let red_bold_bright = resolve_minimap_run_color(
            MinimapRun::new(0, 8, PackedColor::indexed(1), MINIMAP_RUN_BOLD),
            &dark,
            true,
            1.0,
        );
        assert_eq!(
            (red_bold_bright.h, red_bold_bright.s, red_bold_bright.l),
            (dark.ansi[9].h, dark.ansi[9].s, dark.ansi[9].l)
        );
        assert!((red_bold_bright.a - 0.96).abs() < 1e-4);

        let red_bold_nobright = resolve_minimap_run_color(
            MinimapRun::new(0, 8, PackedColor::indexed(1), MINIMAP_RUN_BOLD),
            &dark,
            false,
            1.0,
        );
        assert_eq!(
            (
                red_bold_nobright.h,
                red_bold_nobright.s,
                red_bold_nobright.l
            ),
            (dark.ansi[1].h, dark.ansi[1].s, dark.ansi[1].l)
        );

        // 24-bit RGB with DIM and BG_ONLY alpha attenuation.
        let rgb = RgbColor::new(10, 200, 50);
        let expected_rgb = rgb_to_hsla(rgb, 1.0);
        let rgb_dim = resolve_minimap_run_color(
            MinimapRun::new(0, 8, PackedColor::rgb(rgb), MINIMAP_RUN_DIM),
            &dark,
            true,
            1.0,
        );
        assert_eq!(
            (rgb_dim.h, rgb_dim.s, rgb_dim.l),
            (expected_rgb.h, expected_rgb.s, expected_rgb.l)
        );
        assert!((rgb_dim.a - 0.88 * 0.62).abs() < 1e-4);

        let rgb_bg = resolve_minimap_run_color(
            MinimapRun::new(0, 8, PackedColor::rgb(rgb), MINIMAP_RUN_BG_ONLY),
            &dark,
            true,
            0.8,
        );
        assert!((rgb_bg.a - 0.55 * 0.8).abs() < 1e-4);
    }

    #[test]
    fn search_tick_cache_deduplicates_hits_and_invalidates_on_key_changes() {
        use pawsh_core::{SearchMatch, SearchQuery};

        let make_snap = |count: usize, generation: u64| {
            let matches: Vec<SearchMatch> = (0..count)
                .map(|i| SearchMatch::single_line(i as u64, 0, 8))
                .collect();
            Arc::new(SearchMatchSnapshot {
                query: SearchQuery::default(),
                matches: Arc::from(matches),
                active_index: Some(0),
                capped: false,
                generation,
                error: None,
            })
        };

        let mut cache = MinimapSearchTickCache::new();
        let snap1 = make_snap(100_000, 1);

        // Cold build deduplicates 100k matches into <= 360 2px buckets for a 720px track.
        let first_len = cache.ensure_offsets(&snap1, 100_000, 0, 720.0).len();
        assert_eq!(cache.rebuilds(), 1);
        assert!(
            first_len > 100 && first_len <= 360,
            "expected deduplicated 2px buckets in (100, 360], got {first_len}"
        );

        // Repeated paints with identical key hit cache (0 rebuilds).
        for _ in 0..10 {
            let offsets = cache.ensure_offsets(&snap1, 100_000, 0, 720.0);
            assert_eq!(offsets.len(), first_len);
        }
        assert_eq!(cache.rebuilds(), 1);

        // Changing track height invalidates cache.
        let half_len = cache.ensure_offsets(&snap1, 100_000, 0, 360.0).len();
        assert_eq!(cache.rebuilds(), 2);
        assert!(half_len < first_len);

        // Changing total_lines invalidates cache.
        let _ = cache.ensure_offsets(&snap1, 120_000, 0, 360.0);
        assert_eq!(cache.rebuilds(), 3);

        // Changing abs_top_line invalidates cache.
        let _ = cache.ensure_offsets(&snap1, 120_000, 500, 360.0);
        assert_eq!(cache.rebuilds(), 4);

        // New SearchMatchSnapshot / generation invalidates cache.
        let snap2 = make_snap(100_000, 2);
        let _ = cache.ensure_offsets(&snap2, 120_000, 500, 360.0);
        assert_eq!(cache.rebuilds(), 5);

        // Clearing releases retained snapshot so next call rebuilds cleanly.
        cache.clear();
        let _ = cache.ensure_offsets(&snap2, 120_000, 500, 360.0);
        assert_eq!(cache.rebuilds(), 6);
    }

    #[test]
    fn prompt_tick_cache_maps_coordinates_preserves_failure_priority_and_respects_high_contrast() {
        use pawsh_core::{SurfaceStyle, ThemePalette};

        let marks: Arc<[PromptMark]> = Arc::from(vec![
            // Evicted prompt (< abs_top_line = 10) must be skipped cleanly.
            PromptMark {
                abs_line: 4,
                status: PromptMarkStatus::Success,
            },
            // Exact top of retained scrollback -> rel_y == 0.0
            PromptMark {
                abs_line: 10,
                status: PromptMarkStatus::Success,
            },
            // Two prompts collapsing into the same 2px bucket around midpoint: Failed wins over Success!
            PromptMark {
                abs_line: 510,
                status: PromptMarkStatus::Success,
            },
            PromptMark {
                abs_line: 511,
                status: PromptMarkStatus::Failed,
            },
            // Running prompt near bottom.
            PromptMark {
                abs_line: 990,
                status: PromptMarkStatus::Running,
            },
        ]);

        let mut cache = MinimapPromptTickCache::new();
        {
            let ticks = cache.ensure_ticks(&marks, 1000, 10, 400.0, 2.0);
            assert_eq!(ticks.len(), 3);
            assert!((ticks[0].rel_y - 0.0).abs() < 0.01);
            assert_eq!(ticks[0].status, PromptMarkStatus::Success);
            assert!((ticks[1].rel_y - 199.0).abs() < 2.0);
            assert_eq!(
                ticks[1].status,
                PromptMarkStatus::Failed,
                "Failed status must win over Success when colliding in the same 2px bucket"
            );
            assert!(ticks[2].rel_y > 380.0);
            assert_eq!(ticks[2].status, PromptMarkStatus::Running);
        }
        assert_eq!(cache.rebuilds(), 1);

        // Cache hit on identical key performs 0 rebuilds.
        for _ in 0..5 {
            let cached = cache.ensure_ticks(&marks, 1000, 10, 400.0, 2.0);
            assert_eq!(cached.len(), 3);
        }
        assert_eq!(cache.rebuilds(), 1);

        // Invalidates when tick_h or track_h changes (e.g. UI scale 1.0x -> 1.5x).
        let _ = cache.ensure_ticks(&marks, 1000, 10, 400.0, 3.0);
        assert_eq!(cache.rebuilds(), 2);

        // High-Contrast themes use full opacity theme tokens directly.
        let hc_dark = ResolvedTheme::resolve(
            &ThemePalette::core_high_contrast_dark(),
            &SurfaceStyle::core_opaque(),
        );
        assert_eq!(
            resolve_minimap_prompt_tick_color(PromptMarkStatus::Failed, &hc_dark, 0.5),
            hc_dark.danger
        );
        assert_eq!(
            resolve_minimap_prompt_tick_color(PromptMarkStatus::Success, &hc_dark, 0.5),
            hc_dark.success
        );
        assert_eq!(
            resolve_minimap_prompt_tick_color(PromptMarkStatus::Neutral, &hc_dark, 0.5),
            hc_dark.text
        );
    }
}
