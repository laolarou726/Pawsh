//! Two-tier GPUI 0.3 `Element` terminal grid canvas (`TerminalCanvas`).
//!
//! - **Tier 1 (`AsciiDirect`)**: Paints printable ASCII rows directly via
//!   `window.paint_glyph` + `window.paint_underline` + `window.paint_strikethrough` using
//!   `ResolvedFontBundle::ascii_atlas` with **0 text shaping calls** and **0.0px vertical
//!   offset delta** vs GPUI `ShapedLine::paint`.
//! - **Tier 2 (`Shaped`)**: Paints cached `ShapedLine` segments for CJK, emoji, Nerd Font
//!   icons, combining/ZWJ clusters, and non-ASCII text.
//! - **Separate Cursor & Scrollbar Layers**: Cursor blink NEVER invalidates cached rows,
//!   and ASCII characters under a solid Block cursor use direct `paint_glyph` (0 shaping).
//! - **Inline Bounds & Resize Tracking**: Updates `bounds_cell` and invokes `on_resize`
//!   directly inside `prepaint`, eliminating any separate `bounds_tracker` element.

use crate::terminal_pane::effects::{
    CursorTrailSample, ShaderEffectsSpec, paint_cursor_trail_overlay, paint_viewport_shader_overlay,
};
use crate::terminal_pane::font_plan::{
    ASCII_ATLAS_END, ASCII_ATLAS_START, AsciiGlyphEntry, ResolvedFontBundle,
};
use crate::terminal_pane::ghost_text::{
    clip_ghost_suffix_to_cols, ghost_char_cells, resolve_ghost_text_color,
};
use crate::terminal_pane::graphics::{
    ImageRectF32, InlineGraphicsTextureCache, PreparedInlineImage, paint_inline_images,
    prepare_inline_images,
};
use crate::terminal_pane::prep::{
    CachedRowVisual, DecorationKind, FramePrepStats, RowTextShaper, SegmentStride,
    TerminalCanvasCache,
};
use crate::terminal_pane::prompt_ticks::{paint_scrollbar_prompt_ticks, prompt_tick_dimensions};
use crate::terminal_pane::vector_glyphs::{VectorPrimitive, paint_vector_glyph_row};
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Corners, DispatchPhase, Element, ElementId, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseUpEvent, PaintQuad,
    Pixels, Point, ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign, TextRun,
    UnderlineStyle, Window, fill, outline, point, px, relative, size,
};
use pawsh_core::{
    CellFlags, CursorShape, RowHighlighter, SearchMatchSnapshot, TerminalModeFlags, TerminalRow,
    TerminalSize, TerminalSnapshot, VisibleImagePlacement, empty_visible_images,
};
use pawsh_ui::ResolvedTheme;
use std::cell::{Cell, RefCell};
use std::panic::Location;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Optional opt-in telemetry gated on `PAWSH_PERF_LOG=1` (single cached boolean check).
#[inline]
fn perf_log_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("PAWSH_PERF_LOG").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    })
}

/// Text shaper delegating Tier 2 segments to GPUI's live `WindowTextSystem`.
struct GpuiWindowShaper<'a> {
    window: &'a Window,
    font_size: Pixels,
    cell_width: Pixels,
}

impl RowTextShaper<ShapedLine> for GpuiWindowShaper<'_> {
    #[inline]
    fn shape_segment(&mut self, text: &str, runs: &[TextRun], stride: SegmentStride) -> ShapedLine {
        let force_width = match stride {
            SegmentStride::Narrow => Some(self.cell_width),
            SegmentStride::Wide => Some(self.cell_width * 2.0),
            SegmentStride::Natural => None,
        };
        self.window.text_system().shape_line(
            SharedString::from(text.to_string()),
            self.font_size,
            runs,
            force_width,
        )
    }
}

/// Cursor glyph rendered over a solid Block cursor (Tier 1 direct glyph or Tier 2 shaped).
enum CursorGlyphPaint {
    Direct {
        origin: Point<Pixels>,
        entry: AsciiGlyphEntry,
        color: Hsla,
    },
    Shaped {
        origin: Point<Pixels>,
        line: Box<ShapedLine>,
    },
}

/// Window-level callback invoked when a mouse-up occurs anywhere while a selection drag is active.
pub type SelectionEndCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// High-performance two-tier GPUI [`Element`] rendering a [`TerminalSnapshot`].
pub struct TerminalCanvas {
    id: ElementId,
    snapshot: Arc<TerminalSnapshot>,
    theme: Arc<ResolvedTheme>,
    font_bundle: Arc<ResolvedFontBundle>,
    cursor_style: CursorShape,
    cursor_blink: bool,
    bold_as_bright: bool,
    minimum_contrast: f32,
    experimental_bidi: bool,
    focused: bool,
    cursor_opacity: f32,
    cache: Rc<RefCell<TerminalCanvasCache<ShapedLine>>>,
    bounds_cell: Rc<Cell<Bounds<Pixels>>>,
    cursor_rect_cell: Option<Rc<Cell<Bounds<Pixels>>>>,
    highlighter: Option<Arc<dyn RowHighlighter>>,
    on_resize: Option<Rc<dyn Fn(TerminalSize)>>,
    watermark: Option<(SharedString, Hsla)>,
    watermark_scale: f32,
    content_right_inset: f32,
    hide_scrollbar: bool,
    scrollbar_right_inset: f32,
    scrollbar_opacity: f32,
    scrollbar_width: f32,
    scrollbar_emphasized: bool,
    scroll_offset_y: f32,
    scroll_pos_lines: Option<f32>,
    overscan_top_row: Option<Arc<TerminalRow>>,
    search_matches: Option<Arc<SearchMatchSnapshot>>,
    hovered_link: Option<(usize, usize, usize, bool)>,
    vi_cursor: Option<(usize, usize)>,
    skip_base_bg: bool,
    shader: Option<ShaderEffectsSpec>,
    cursor_trail: Vec<CursorTrailSample>,
    visible_images: Arc<[VisibleImagePlacement]>,
    graphics_cache: Option<Rc<RefCell<InlineGraphicsTextureCache>>>,
    ghost_text: Option<SharedString>,
    on_selection_end: Option<SelectionEndCallback>,
}

impl TerminalCanvas {
    #[allow(
        clippy::too_many_arguments,
        reason = "GPUI terminal canvas constructor threads snapshot, theme, font bundle, cursor settings, and caches"
    )]
    pub fn new(
        id: impl Into<ElementId>,
        snapshot: Arc<TerminalSnapshot>,
        theme: Arc<ResolvedTheme>,
        font_bundle: Arc<ResolvedFontBundle>,
        cursor_style: CursorShape,
        cursor_blink: bool,
        bold_as_bright: bool,
        cache: Rc<RefCell<TerminalCanvasCache<ShapedLine>>>,
        bounds_cell: Rc<Cell<Bounds<Pixels>>>,
    ) -> Self {
        Self {
            id: id.into(),
            snapshot,
            theme,
            font_bundle,
            cursor_style,
            cursor_blink,
            bold_as_bright,
            minimum_contrast: pawsh_core::MINIMUM_CONTRAST_DISABLED,
            experimental_bidi: false,
            focused: true,
            cursor_opacity: 1.0,
            cache,
            bounds_cell,
            cursor_rect_cell: None,
            highlighter: None,
            on_resize: None,
            watermark: None,
            watermark_scale: 1.0,
            content_right_inset: 0.0,
            hide_scrollbar: false,
            scrollbar_right_inset: 0.0,
            scrollbar_opacity: 1.0,
            scrollbar_width: 5.0,
            scrollbar_emphasized: false,
            scroll_offset_y: 0.0,
            scroll_pos_lines: None,
            overscan_top_row: None,
            search_matches: None,
            hovered_link: None,
            vi_cursor: None,
            skip_base_bg: false,
            shader: None,
            cursor_trail: Vec::new(),
            visible_images: empty_visible_images(),
            graphics_cache: None,
            ghost_text: None,
            on_selection_end: None,
        }
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn minimum_contrast(mut self, minimum_contrast: f32) -> Self {
        self.minimum_contrast = minimum_contrast;
        self
    }

    pub fn experimental_bidi(mut self, enabled: bool) -> Self {
        self.experimental_bidi = enabled;
        self
    }

    pub fn cursor_opacity(mut self, opacity: f32) -> Self {
        self.cursor_opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn cursor_rect_cell(mut self, cell: Rc<Cell<Bounds<Pixels>>>) -> Self {
        self.cursor_rect_cell = Some(cell);
        self
    }

    pub fn highlighter(mut self, highlighter: Option<Arc<dyn RowHighlighter>>) -> Self {
        self.highlighter = highlighter;
        self
    }

    pub fn on_resize(mut self, callback: impl Fn(TerminalSize) + 'static) -> Self {
        self.on_resize = Some(Rc::new(callback));
        self
    }

    pub fn watermark(mut self, watermark: Option<(SharedString, Hsla)>) -> Self {
        self.watermark = watermark;
        self
    }

    pub const fn watermark_scale(mut self, scale: f32) -> Self {
        self.watermark_scale = scale.clamp(0.5, 2.0);
        self
    }

    pub const fn content_right_inset(mut self, inset_px: f32) -> Self {
        self.content_right_inset = inset_px.max(0.0);
        self
    }

    pub const fn hide_scrollbar(mut self, hide: bool) -> Self {
        self.hide_scrollbar = hide;
        self
    }

    pub fn search_matches(mut self, matches: Option<Arc<SearchMatchSnapshot>>) -> Self {
        self.search_matches = matches;
        self
    }

    /// Sets the active hovered clickable link span `(row, start_col, end_col, modifier_active)`.
    pub const fn hovered_link(mut self, link: Option<(usize, usize, usize, bool)>) -> Self {
        self.hovered_link = link;
        self
    }

    /// Sets the active Vi / Copy Mode viewport cursor `(col, row)` rendered even while scrolled back.
    pub const fn vi_cursor(mut self, cursor: Option<(usize, usize)>) -> Self {
        self.vi_cursor = cursor;
        self
    }

    pub const fn scrollbar_right_inset(mut self, inset_px: f32) -> Self {
        self.scrollbar_right_inset = inset_px.max(0.0);
        self
    }

    pub const fn scrollbar_opacity(mut self, opacity: f32) -> Self {
        self.scrollbar_opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub const fn scrollbar_width(mut self, width_px: f32) -> Self {
        self.scrollbar_width = width_px.clamp(3.0, 9.0);
        self
    }

    pub const fn scrollbar_emphasized(mut self, emphasized: bool) -> Self {
        self.scrollbar_emphasized = emphasized;
        self
    }

    pub const fn scroll_offset_y(mut self, offset_px: f32) -> Self {
        self.scroll_offset_y = offset_px.max(0.0);
        self
    }

    pub const fn scroll_pos_lines(mut self, pos_lines: f32) -> Self {
        self.scroll_pos_lines = Some(pos_lines);
        self
    }

    pub fn overscan_top_row(mut self, row: Option<Arc<TerminalRow>>) -> Self {
        self.overscan_top_row = row;
        self
    }

    /// Skips painting the opaque `term_bg` base fill when a custom wallpaper layer is mounted
    /// behind the canvas so default-background cells remain transparent over the wallpaper.
    pub const fn skip_base_bg(mut self, skip: bool) -> Self {
        self.skip_base_bg = skip;
        self
    }

    /// Configures an optional visual shader overlay (`SubtleCrt`, `SoftBloom`, `CursorTrail`).
    pub const fn shader(mut self, shader: Option<ShaderEffectsSpec>) -> Self {
        self.shader = shader;
        self
    }

    /// Provides frame-ready fading cursor trail samples when `CursorTrail` is active.
    pub fn cursor_trail(mut self, samples: Vec<CursorTrailSample>) -> Self {
        self.cursor_trail = samples;
        self
    }

    /// Attaches viewport-visible inline image placements (Kitty, Sixel, iTerm2) for compositing.
    pub fn visible_images(mut self, images: Arc<[VisibleImagePlacement]>) -> Self {
        self.visible_images = images;
        self
    }

    /// Attaches the pane's bounded LRU GPU [`RenderImage`] texture cache for inline graphics.
    pub fn graphics_cache(mut self, cache: Rc<RefCell<InlineGraphicsTextureCache>>) -> Self {
        self.graphics_cache = Some(cache);
        self
    }

    /// Attaches an optional fish-style inline ghost text suffix painted dimmed after the cursor.
    pub fn ghost_text(mut self, text: Option<SharedString>) -> Self {
        self.ghost_text = text;
        self
    }

    pub fn on_selection_end(mut self, callback: Option<SelectionEndCallback>) -> Self {
        self.on_selection_end = callback;
        self
    }
}

struct WatermarkPaint {
    origin: Point<Pixels>,
    line_height: Pixels,
    line: Arc<ShapedLine>,
}

struct GhostTextPaint {
    origin: Point<Pixels>,
    line: Box<ShapedLine>,
}

#[doc(hidden)]
pub struct TerminalCanvasPrepaint {
    grid_left: f32,
    grid_top: f32,
    effective_grid_top: f32,
    overscan_top_visual: Option<Arc<CachedRowVisual<ShapedLine>>>,
    inline_images: Vec<PreparedInlineImage>,
    watermark: Option<WatermarkPaint>,
    ghost_text: Option<GhostTextPaint>,
    cursor_quad: Option<PaintQuad>,
    cursor_glyph: Option<CursorGlyphPaint>,
    scrollbar_quad: Option<PaintQuad>,
    #[allow(
        dead_code,
        reason = "retained for prepaint performance telemetry and profiling inspection"
    )]
    prep_stats: FramePrepStats,
}

impl Element for TerminalCanvas {
    type RequestLayoutState = ();
    type PrepaintState = TerminalCanvasPrepaint;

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
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        style.min_size.width = px(0.0).into();
        style.min_size.height = px(0.0).into();
        style.flex_grow = 1.0;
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
        let t_start = perf_log_enabled().then(Instant::now);

        self.bounds_cell.set(bounds);

        let metrics = self.font_bundle.metrics;
        let padding = self.theme.surface_style.terminal_padding;
        let bounds_w: f32 = bounds.size.width.into();
        let bounds_h: f32 = bounds.size.height.into();

        // Notify owning pane if viewport bounds imply a different terminal grid size.
        let effective_w = (bounds_w - self.content_right_inset).max(0.0);
        let measured_size = metrics.grid_size_for_bounds(effective_w, bounds_h, padding);
        if let Some(on_resize) = &self.on_resize
            && (measured_size.cols != self.snapshot.size.cols
                || measured_size.rows != self.snapshot.size.rows
                || measured_size.cell_width_px != self.snapshot.size.cell_width_px
                || measured_size.cell_height_px != self.snapshot.size.cell_height_px)
        {
            on_resize(measured_size);
        }

        let origin_x: f32 = bounds.origin.x.into();
        let origin_y: f32 = bounds.origin.y.into();
        let grid_left = origin_x + padding;
        let grid_top = origin_y + padding;
        let effective_grid_top = grid_top + self.scroll_offset_y;

        let max_visible_rows_f =
            (((bounds_h - padding).max(0.0)) / metrics.line_height.max(1.0)).ceil();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped viewport row count is finite, non-negative, and bounded by u16::MAX"
        )]
        let max_visible_rows = if max_visible_rows_f.is_finite() {
            (max_visible_rows_f.clamp(0.0, f32::from(u16::MAX)) as usize).saturating_add(1)
        } else {
            1
        };
        let visible_rows = (self.snapshot.size.rows as usize)
            .min(self.snapshot.rows.len())
            .min(max_visible_rows);

        let allow_tier1 = self.font_bundle.ascii_atlas_ready && !self.font_bundle.ligatures_enabled;

        let (mut prep_stats, overscan_top_visual, watermark) = {
            let mut shaper = GpuiWindowShaper {
                window,
                font_size: px(metrics.font_size),
                cell_width: px(metrics.cell_width),
            };
            let mut cache = self.cache.borrow_mut();
            cache.set_minimum_contrast(self.minimum_contrast);
            cache.set_experimental_bidi(self.experimental_bidi);
            let stats = cache.prepare_frame(
                &self.snapshot,
                visible_rows,
                &self.theme,
                &self.font_bundle.fonts,
                self.font_bundle.font_gen,
                self.bold_as_bright,
                allow_tier1,
                self.highlighter.as_deref(),
                &mut shaper,
            );
            let overscan_visual = if self.scroll_offset_y > 0.001
                && let Some(overscan) = &self.overscan_top_row
            {
                Some(cache.prepare_overscan_row(
                    overscan,
                    &self.snapshot,
                    &self.theme,
                    &self.font_bundle.fonts,
                    self.font_bundle.font_gen,
                    self.bold_as_bright,
                    allow_tier1,
                    self.highlighter.as_deref(),
                    &mut shaper,
                ))
            } else {
                None
            };

            // Cache deduplicated 2px scrollbar search ticks (eliminates per-frame O(100k) scans).
            let vis_rows = self.snapshot.size.rows.max(1) as usize;
            let total_lines = self.snapshot.history_size.saturating_add(vis_rows);
            let track_h = (bounds_h - 12.0).max(24.0);
            let abs_line_zero = self
                .snapshot
                .abs_top_line
                .saturating_add(self.snapshot.display_offset as u64);
            let oldest_abs = abs_line_zero.saturating_sub(self.snapshot.history_size as u64);

            if !self.hide_scrollbar
                && let Some(search_snap) = &self.search_matches
                && !search_snap.matches.is_empty()
            {
                let _ =
                    cache.ensure_search_tick_offsets(search_snap, total_lines, oldest_abs, track_h);
            } else {
                cache.clear_search_ticks();
            }

            // Cache deduplicated 2px scrollbar OSC 133 prompt ticks.
            if !self.hide_scrollbar
                && !self.snapshot.prompt_marks.is_empty()
                && (self.snapshot.history_size > 0 || self.snapshot.display_offset > 0)
            {
                let (_, tick_h) = prompt_tick_dimensions(f32::from(window.rem_size()));
                let _ = cache.ensure_prompt_ticks(
                    &self.snapshot.prompt_marks,
                    total_lines,
                    oldest_abs,
                    track_h,
                    tick_h,
                );
            } else {
                cache.clear_prompt_ticks();
            }

            // Cache shaped watermark line (eliminates per-frame `shape_line` & Font clones).
            let watermark = if let Some((text, color)) = self.watermark.as_ref()
                && !text.is_empty()
                && bounds_w >= 80.0
                && bounds_h >= 40.0
            {
                let char_count = text.chars().count().max(1) as f32;
                let max_by_width = (bounds_w * 0.72) / (char_count * 0.62);
                let max_by_height = bounds_h * 0.36;
                let wm_px = (bounds_w * 0.085 * self.watermark_scale)
                    .clamp(14.0, 96.0)
                    .min(max_by_width)
                    .min(max_by_height)
                    .max(12.0);
                let font_bundle = &self.font_bundle;
                let line =
                    cache.get_or_build_watermark(text, *color, font_bundle.font_gen, wm_px, || {
                        let mut wm_font = font_bundle.font_for(true, false).clone();
                        wm_font.weight = FontWeight::BOLD;
                        let run = TextRun {
                            len: text.len(),
                            font: wm_font,
                            color: *color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        window
                            .text_system()
                            .shape_line(text.clone(), px(wm_px), &[run], None)
                    });
                let line_h = px(wm_px * 1.15);
                let line_w = f32::from(line.width);
                let wm_x = origin_x + ((bounds_w - line_w) * 0.5).max(8.0);
                let wm_y = origin_y + ((bounds_h - f32::from(line_h)) * 0.5).max(4.0);
                Some(WatermarkPaint {
                    origin: point(px(wm_x), px(wm_y)),
                    line_height: line_h,
                    line,
                })
            } else {
                cache.clear_watermark();
                None
            };

            (stats, overscan_visual, watermark)
        };

        // Fast-path inline graphics prep (0 ns / 0 allocs when no inline images are visible).
        let inline_images = if !self.visible_images.is_empty()
            && let Some(gcache) = &self.graphics_cache
        {
            let grid_w = (bounds_w - padding * 2.0 - self.content_right_inset).max(0.0);
            let grid_h = (bounds_h - padding * 2.0).max(0.0);
            let viewport_clip = ImageRectF32::new(grid_left, grid_top, grid_w, grid_h);
            let mut cache_guard = gcache.borrow_mut();
            let list = prepare_inline_images(
                &self.visible_images,
                &mut cache_guard,
                grid_left,
                effective_grid_top,
                viewport_clip,
                metrics.cell_width,
                metrics.line_height,
            );
            prep_stats.inline_images = list.len();
            list
        } else {
            Vec::new()
        };

        // Record exact window-space cursor anchor bounds (independent of blink alpha so
        // cursor-anchored overlays like IntelliSense stay rock-steady across blink ticks).
        if let Some(cursor_cell) = &self.cursor_rect_cell {
            let cursor = self.snapshot.cursor;
            let cx_px = grid_left + cursor.col as f32 * metrics.cell_width;
            let cy_px = effective_grid_top + cursor.row as f32 * metrics.line_height;
            let next_rect = Bounds::new(
                point(px(cx_px), px(cy_px)),
                size(px(metrics.cell_width), px(metrics.line_height)),
            );
            let prev_rect = cursor_cell.replace(next_rect);
            if self.focused && next_rect != prev_rect {
                window.invalidate_character_coordinates();
            }
        }

        let (cursor_quad, mut cursor_glyph) = if let Some((vi_col, vi_row)) = self.vi_cursor {
            build_vi_cursor_visual(
                &self.snapshot,
                &self.theme,
                &self.font_bundle,
                vi_col,
                vi_row,
                grid_left,
                effective_grid_top,
                window,
            )
        } else {
            build_cursor_visual(
                &self.snapshot,
                &self.theme,
                &self.font_bundle,
                self.cursor_style,
                self.cursor_blink,
                grid_left,
                effective_grid_top,
                self.focused,
                self.cursor_opacity,
                window,
            )
        };

        // Optional fish-style dimmed ghost text suffix anchored at the cursor (0 work when None
        // or inside alt-screen / scrolled back / Vi mode).
        let ghost_text = if self.focused
            && self.snapshot.display_offset == 0
            && !self.snapshot.mode.contains(TerminalModeFlags::ALT_SCREEN)
            && self.vi_cursor.is_none()
            && self.snapshot.cursor.visible
            && let Some(raw_ghost) = &self.ghost_text
            && !raw_ghost.is_empty()
        {
            let cursor = self.snapshot.cursor;
            let cols = self.snapshot.size.cols as usize;
            let rows = self.snapshot.size.rows as usize;
            let clipped = clip_ghost_suffix_to_cols(raw_ghost.as_ref(), cursor.col, cols);
            if !clipped.is_empty() && cursor.row < rows {
                let (ghost_color, italic) = resolve_ghost_text_color(&self.theme);
                let ghost_font = self.font_bundle.font_for(false, italic).clone();
                let row_y = effective_grid_top + cursor.row as f32 * metrics.line_height;
                let block_covers_first = self.cursor_style == CursorShape::Block
                    && cursor_quad.is_some()
                    && cursor_glyph.is_none()
                    && (!self.cursor_blink || self.cursor_opacity > 0.55);

                let (render_col, render_slice) =
                    if block_covers_first && let Some(first_ch) = clipped.chars().next() {
                        let first_str = first_ch.to_string();
                        let first_run = TextRun {
                            len: first_str.len(),
                            font: ghost_font.clone(),
                            color: self.theme.cursor_text,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let first_line = window.text_system().shape_line(
                            SharedString::from(first_str),
                            px(metrics.font_size),
                            &[first_run],
                            Some(px(metrics.cell_width * ghost_char_cells(first_ch) as f32)),
                        );
                        let gx = grid_left + cursor.col as f32 * metrics.cell_width;
                        cursor_glyph = Some(CursorGlyphPaint::Shaped {
                            origin: point(px(gx), px(row_y)),
                            line: Box::new(first_line),
                        });
                        (
                            cursor.col + ghost_char_cells(first_ch),
                            &clipped[first_ch.len_utf8()..],
                        )
                    } else {
                        (cursor.col, clipped)
                    };

                if render_slice.is_empty() {
                    None
                } else {
                    let run = TextRun {
                        len: render_slice.len(),
                        font: ghost_font,
                        color: ghost_color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let force_w = render_slice.is_ascii().then_some(px(metrics.cell_width));
                    let shaped = window.text_system().shape_line(
                        SharedString::from(render_slice.to_string()),
                        px(metrics.font_size),
                        &[run],
                        force_w,
                    );
                    let gx = grid_left + render_col as f32 * metrics.cell_width;
                    Some(GhostTextPaint {
                        origin: point(px(gx), px(row_y)),
                        line: Box::new(shaped),
                    })
                }
            } else {
                None
            }
        } else {
            None
        };

        let scrollbar_quad = if self.hide_scrollbar {
            None
        } else {
            build_scrollbar_quad(
                &self.snapshot,
                &self.theme,
                bounds,
                self.scrollbar_right_inset,
                self.scrollbar_opacity,
                self.scrollbar_width,
                self.scrollbar_emphasized,
                self.scroll_pos_lines
                    .unwrap_or(self.snapshot.display_offset as f32),
            )
        };

        if let Some(start) = t_start {
            let elapsed_us = start.elapsed().as_micros();
            if elapsed_us > 500 || prep_stats.tier1_builds + prep_stats.tier2_builds > 0 {
                tracing::debug!(
                    elapsed_us,
                    rows = prep_stats.total_rows,
                    slot_hits = prep_stats.slot_hits,
                    lru_hits = prep_stats.lru_hits,
                    blank_skips = prep_stats.blank_skips,
                    tier1 = prep_stats.tier1_builds,
                    tier2 = prep_stats.tier2_builds,
                    shapes = prep_stats.shape_calls,
                    grapheme_hits = prep_stats.grapheme_hits,
                    "pawsh canvas prepaint"
                );
            }
        }

        TerminalCanvasPrepaint {
            grid_left,
            grid_top,
            effective_grid_top,
            overscan_top_visual,
            inline_images,
            watermark,
            ghost_text,
            cursor_quad,
            cursor_glyph,
            scrollbar_quad,
            prep_stats,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let metrics = self.font_bundle.metrics;
        let line_height_px = px(metrics.line_height);
        let font_size_px = px(metrics.font_size);
        let baseline_offset_y = self.font_bundle.baseline_offset_y;
        let underline_y_offset = self.font_bundle.underline_y_offset;
        let strikethrough_y_offset = self.font_bundle.strikethrough_y_offset;
        let grid_left = prepaint.grid_left;
        let grid_top = prepaint.grid_top;
        let effective_grid_top = prepaint.effective_grid_top;
        let padding = self.theme.surface_style.terminal_padding;
        let term_bg = self.theme.term_bg;
        let unfocused_veil = if !self.focused && self.theme.surface_style.dim_unfocused_panes {
            Some(self.theme.unfocused_pane_veil)
        } else {
            None
        };

        let cache = self.cache.borrow();
        let rows = cache.prepared_rows();
        let overscan_visual = prepaint.overscan_top_visual.as_deref();

        // Release any GPU sprite-atlas tiles evicted from the inline graphics LRU cache.
        if let Some(gcache) = &self.graphics_cache
            && gcache.borrow().has_evicted()
        {
            for evicted in gcache.borrow_mut().drain_evicted() {
                let _ = window.drop_image(evicted);
            }
        }
        let scroll_mask = (self.scroll_offset_y > 0.001).then(|| ContentMask {
            bounds: Bounds::new(
                point(bounds.origin.x, px(grid_top)),
                size(
                    bounds.size.width,
                    px((f32::from(bounds.size.height) - padding * 2.0).max(0.0)),
                ),
            ),
        });

        if let Some(on_end) = &self.on_selection_end {
            let cb = Rc::clone(on_end);
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    cb(window, cx);
                }
            });
        }

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // 0) Base terminal surface quad + optional background environment watermark (behind text!)
            if !self.skip_base_bg {
                window.paint_quad(fill(bounds, term_bg));
            }
            if let Some(wm) = prepaint.watermark.take() {
                let _ = wm
                    .line
                    .paint(wm.origin, wm.line_height, TextAlign::Left, None, window, cx);
            }

            window.with_content_mask(scroll_mask, |window| {
                // 1) Batched background quads across overscan + visible rows first
                if let Some(over) = overscan_visual {
                    paint_row_bg(
                        over,
                        grid_left,
                        effective_grid_top - metrics.line_height,
                        metrics.cell_width,
                        line_height_px,
                        window,
                    );
                }
                for (row_idx, visual) in rows.iter().enumerate() {
                    let row_y = effective_grid_top + row_idx as f32 * metrics.line_height;
                    paint_row_bg(
                        visual.as_ref(),
                        grid_left,
                        row_y,
                        metrics.cell_width,
                        line_height_px,
                        window,
                    );
                }

                // 1.5) Viewport search match highlights (zero Tier-2 text-shaping cache invalidation!)
                if let Some(search_snap) = &self.search_matches
                    && !search_snap.matches.is_empty()
                {
                    paint_search_highlights(
                        search_snap,
                        &self.snapshot,
                        rows.len(),
                        self.scroll_offset_y > 0.001 && overscan_visual.is_some(),
                        grid_left,
                        effective_grid_top,
                        metrics.cell_width,
                        metrics.line_height,
                        self.theme.palette.is_light,
                        window,
                    );
                }

                // 1.75) Inline terminal graphics behind text (`z_index < 0`; 0 ns when empty)
                if !prepaint.inline_images.is_empty() {
                    paint_inline_images(&prepaint.inline_images, true, window);
                }

                // 2) Glyphs + decorations (Tier 1 direct glyph painting & Tier 2 shaped segments)
                let mut vector_scratch = cache.borrow_vector_scratch();
                if let Some(over) = overscan_visual {
                    paint_row_foreground(
                        over,
                        grid_left,
                        effective_grid_top - metrics.line_height,
                        metrics.cell_width,
                        line_height_px,
                        font_size_px,
                        baseline_offset_y,
                        underline_y_offset,
                        strikethrough_y_offset,
                        &self.font_bundle,
                        &mut vector_scratch,
                        window,
                        cx,
                    );
                }
                for (row_idx, visual) in rows.iter().enumerate() {
                    let row_y = effective_grid_top + row_idx as f32 * metrics.line_height;
                    paint_row_foreground(
                        visual.as_ref(),
                        grid_left,
                        row_y,
                        metrics.cell_width,
                        line_height_px,
                        font_size_px,
                        baseline_offset_y,
                        underline_y_offset,
                        strikethrough_y_offset,
                        &self.font_bundle,
                        &mut vector_scratch,
                        window,
                        cx,
                    );
                }
                drop(vector_scratch);

                // 2.5) Hovered clickable hyperlink underline (zero row-cache invalidation!)
                if let Some((link_row, start_col, end_col, mod_active)) = self.hovered_link
                    && link_row < rows.len()
                    && start_col < end_col
                {
                    let lx = grid_left + start_col as f32 * metrics.cell_width;
                    let lw = px((end_col - start_col) as f32 * metrics.cell_width);
                    let ly = px(effective_grid_top + link_row as f32 * metrics.line_height)
                        + underline_y_offset;
                    let mut ul_color = self.theme.accent;
                    if !mod_active {
                        ul_color.a *= 0.58;
                    }
                    window.paint_underline(
                        point(px(lx), ly),
                        lw,
                        &UnderlineStyle {
                            thickness: px(if mod_active { 1.5 } else { 1.0 }),
                            color: Some(ul_color),
                            wavy: false,
                        },
                    );
                }

                // 2.75) Inline terminal graphics above cells (`z_index >= 0`; 0 ns when empty)
                if !prepaint.inline_images.is_empty() {
                    paint_inline_images(&prepaint.inline_images, false, window);
                }

                // 2.8) Fish-style inline dimmed ghost text suffix (0 ns when None; zero row-cache invalidation)
                if let Some(ghost) = prepaint.ghost_text.take() {
                    let _ = ghost.line.paint(
                        ghost.origin,
                        line_height_px,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }

                // 2.9) Optional decaying cursor trail layer (strictly behind live cursor; 0 ns when empty)
                if !self.cursor_trail.is_empty()
                    && let Some(shader) = self.shader
                    && shader.cursor_trail_opacity > 0.001
                {
                    paint_cursor_trail_overlay(
                        &self.cursor_trail,
                        shader.cursor_trail_opacity,
                        self.theme.cursor,
                        grid_left,
                        effective_grid_top,
                        metrics.cell_width,
                        metrics.line_height,
                        rows.len(),
                        self.snapshot.size.cols as usize,
                        window,
                    );
                }

                // 3) Separate cursor layer (never invalidates row caches)
                let active_cursor_bounds = prepaint.cursor_quad.as_ref().map(|q| q.bounds);
                if let Some(quad) = prepaint.cursor_quad.take() {
                    window.paint_quad(quad);
                }
                if let Some(glyph) = prepaint.cursor_glyph.take() {
                    match glyph {
                        CursorGlyphPaint::Direct {
                            origin,
                            entry,
                            color,
                        } => {
                            let _ = window.paint_glyph(
                                origin,
                                entry.font_id,
                                entry.glyph_id,
                                font_size_px,
                                color,
                            );
                        }
                        CursorGlyphPaint::Shaped { origin, line } => {
                            let _ = line.paint(
                                origin,
                                line_height_px,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }
                    }
                }

                // 3.5) Optional viewport shader overlay (SubtleCrt / SoftBloom; 0 ns when None)
                if let Some(shader) = &self.shader {
                    paint_viewport_shader_overlay(
                        shader,
                        bounds,
                        active_cursor_bounds,
                        self.theme.accent,
                        self.theme.cursor,
                        window,
                    );
                }
            });

            // 4) Thin overlay scrollback indicator + prompt/search ticks + optional unfocused dim veil
            if !self.hide_scrollbar
                && (self.snapshot.history_size > 0 || self.snapshot.display_offset > 0)
                && !cache.cached_prompt_ticks().is_empty()
            {
                paint_scrollbar_prompt_ticks(
                    cache.cached_prompt_ticks(),
                    &self.theme,
                    bounds,
                    self.scrollbar_right_inset,
                    self.scrollbar_opacity > 0.05 || self.scrollbar_emphasized,
                    window,
                );
            }
            if !self.hide_scrollbar
                && let Some(search_snap) = &self.search_matches
                && !search_snap.matches.is_empty()
            {
                paint_scrollbar_search_ticks(
                    search_snap,
                    cache.cached_search_tick_offsets(),
                    &self.snapshot,
                    bounds,
                    self.scrollbar_right_inset,
                    self.theme.palette.is_light,
                    window,
                );
            }
            if let Some(scrollbar) = prepaint.scrollbar_quad.take() {
                window.paint_quad(scrollbar);
            }
            if let Some(veil) = unfocused_veil {
                window.paint_quad(fill(bounds, veil));
            }
        });
    }
}

#[inline]
fn paint_row_bg(
    visual: &CachedRowVisual<ShapedLine>,
    grid_left: f32,
    row_y: f32,
    cell_width: f32,
    line_height_px: Pixels,
    window: &mut Window,
) {
    let bg_spans = match visual {
        CachedRowVisual::Blank => return,
        CachedRowVisual::AsciiDirect { bg_spans, .. }
        | CachedRowVisual::Shaped { bg_spans, .. } => bg_spans,
    };
    if bg_spans.is_empty() {
        return;
    }
    for span in bg_spans {
        let x = grid_left + f32::from(span.start_col) * cell_width;
        let w = f32::from(span.end_col - span.start_col) * cell_width;
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(row_y)), size(px(w), line_height_px)),
            span.color,
        ));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "hot-path row foreground painter threads precomputed font metrics, scratch buffer, and window"
)]
#[inline]
fn paint_row_foreground(
    visual: &CachedRowVisual<ShapedLine>,
    grid_left: f32,
    row_y: f32,
    cell_width: f32,
    line_height_px: Pixels,
    font_size_px: Pixels,
    baseline_offset_y: Pixels,
    underline_y_offset: Pixels,
    strikethrough_y_offset: Pixels,
    font_bundle: &ResolvedFontBundle,
    vector_scratch: &mut Vec<VectorPrimitive>,
    window: &mut Window,
    cx: &mut App,
) {
    match visual {
        CachedRowVisual::Blank => {}
        CachedRowVisual::AsciiDirect {
            glyphs,
            decorations,
            ..
        } => {
            let row_y_px = px(row_y);
            for draw in glyphs {
                if let Some(entry) = font_bundle.ascii_glyph(draw.style_idx, draw.byte) {
                    let gx = grid_left + f32::from(draw.col) * cell_width;
                    let _ = window.paint_glyph(
                        point(px(gx), row_y_px + baseline_offset_y + entry.y_offset),
                        entry.font_id,
                        entry.glyph_id,
                        font_size_px,
                        draw.fg,
                    );
                }
            }

            for dec in decorations {
                let dx = grid_left + f32::from(dec.start_col) * cell_width;
                let dw = px(f32::from(dec.end_col - dec.start_col) * cell_width);
                match dec.kind {
                    DecorationKind::Underline => {
                        window.paint_underline(
                            point(px(dx), row_y_px + underline_y_offset),
                            dw,
                            &UnderlineStyle {
                                thickness: px(1.0),
                                color: Some(dec.color),
                                wavy: false,
                            },
                        );
                    }
                    DecorationKind::DoubleUnderline => {
                        window.paint_underline(
                            point(px(dx), row_y_px + underline_y_offset),
                            dw,
                            &UnderlineStyle {
                                thickness: px(2.0),
                                color: Some(dec.color),
                                wavy: false,
                            },
                        );
                    }
                    DecorationKind::Undercurl => {
                        window.paint_underline(
                            point(px(dx), row_y_px + underline_y_offset),
                            dw,
                            &UnderlineStyle {
                                thickness: px(1.5),
                                color: Some(dec.color),
                                wavy: true,
                            },
                        );
                    }
                    DecorationKind::Strikeout => {
                        window.paint_strikethrough(
                            point(px(dx), row_y_px + strikethrough_y_offset),
                            dw,
                            &StrikethroughStyle {
                                thickness: px(1.0),
                                color: Some(dec.color),
                            },
                        );
                    }
                }
            }
        }
        CachedRowVisual::Shaped {
            segments,
            vector_glyphs,
            ..
        } => {
            for seg in segments {
                let sx = grid_left + f32::from(seg.start_col) * cell_width;
                let _ = seg.line.paint(
                    point(px(sx), px(row_y)),
                    line_height_px,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            if !vector_glyphs.is_empty() {
                let cell_h = f32::from(line_height_px);
                paint_vector_glyph_row(
                    vector_glyphs,
                    grid_left,
                    row_y,
                    cell_width,
                    cell_h,
                    underline_y_offset,
                    strikethrough_y_offset,
                    vector_scratch,
                    window,
                );
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Vi cursor builder threads snapshot, theme, font bundle, grid coordinates, and window"
)]
fn build_vi_cursor_visual(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
    font_bundle: &ResolvedFontBundle,
    col: usize,
    row: usize,
    grid_left: f32,
    grid_top: f32,
    window: &Window,
) -> (Option<PaintQuad>, Option<CursorGlyphPaint>) {
    let cols = snapshot.size.cols as usize;
    let rows = snapshot.size.rows as usize;
    if col >= cols || row >= rows {
        return (None, None);
    }
    let metrics = font_bundle.metrics;
    let cell = snapshot.cell_at(col, row);
    let cell_w = if cell.is_some_and(|c| c.flags.contains(CellFlags::WIDE_CHAR)) {
        metrics.cell_width * 2.0
    } else {
        metrics.cell_width
    };
    let x = grid_left + col as f32 * metrics.cell_width;
    let y = grid_top + row as f32 * metrics.line_height;
    let cell_rect = Bounds::new(
        point(px(x), px(y)),
        size(px(cell_w), px(metrics.line_height)),
    );

    let quad = fill(cell_rect, theme.accent);
    let glyph = cell.and_then(|c| {
        if c.ch == ' ' || c.ch == '\0' || c.flags.contains(CellFlags::HIDDEN) {
            return None;
        }
        let bold = c.flags.contains(CellFlags::BOLD);
        let italic = c.flags.contains(CellFlags::ITALIC);
        let style_idx = ResolvedFontBundle::style_index(bold, italic);
        let cp = c.ch as u32;
        if !c.flags.contains(CellFlags::HAS_ZEROWIDTH)
            && cp > u32::from(ASCII_ATLAS_START)
            && cp <= u32::from(ASCII_ATLAS_END)
            && let Ok(ascii_byte) = u8::try_from(cp)
            && let Some(entry) = font_bundle.ascii_glyph(style_idx, ascii_byte)
        {
            return Some(CursorGlyphPaint::Direct {
                origin: point(
                    px(x),
                    px(y) + font_bundle.baseline_offset_y + entry.y_offset,
                ),
                entry,
                color: theme.cursor_text,
            });
        }
        let mut text = c.ch.to_string();
        if c.flags.contains(CellFlags::HAS_ZEROWIDTH)
            && let Some(zw) = snapshot
                .row_extra(row, c.extra_idx)
                .and_then(|e| e.zerowidth.as_deref())
        {
            text.push_str(zw);
        }
        let run = TextRun {
            len: text.len(),
            font: font_bundle.font_for(bold, italic).clone(),
            color: theme.cursor_text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            SharedString::from(text),
            px(metrics.font_size),
            &[run],
            None,
        );
        Some(CursorGlyphPaint::Shaped {
            origin: point(px(x), px(y)),
            line: Box::new(line),
        })
    });
    (Some(quad), glyph)
}

#[allow(
    clippy::too_many_arguments,
    reason = "cursor builder threads snapshot, theme, font bundle, style, opacity, and window"
)]
fn build_cursor_visual(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
    font_bundle: &ResolvedFontBundle,
    cursor_style: CursorShape,
    cursor_blink: bool,
    grid_left: f32,
    grid_top: f32,
    focused: bool,
    cursor_alpha: f32,
    window: &Window,
) -> (Option<PaintQuad>, Option<CursorGlyphPaint>) {
    let cursor = snapshot.cursor;
    let cols = snapshot.size.cols as usize;
    let rows = snapshot.size.rows as usize;
    if !cursor.visible || snapshot.display_offset > 0 || cursor.col >= cols || cursor.row >= rows {
        return (None, None);
    }

    let shape = match cursor.shape {
        CursorShape::Hidden => return (None, None),
        CursorShape::HollowBlock => CursorShape::HollowBlock,
        _ => cursor_style,
    };

    let metrics = font_bundle.metrics;
    let cell = snapshot.cell_at(cursor.col, cursor.row);
    let cell_w = if cell.is_some_and(|c| c.flags.contains(CellFlags::WIDE_CHAR)) {
        metrics.cell_width * 2.0
    } else {
        metrics.cell_width
    };
    let x = grid_left + cursor.col as f32 * metrics.cell_width;
    let y = grid_top + cursor.row as f32 * metrics.line_height;
    let cell_rect = Bounds::new(
        point(px(x), px(y)),
        size(px(cell_w), px(metrics.line_height)),
    );

    if !focused || matches!(shape, CursorShape::HollowBlock) {
        return (
            Some(outline(cell_rect, theme.cursor, BorderStyle::Solid)),
            None,
        );
    }

    let effective_alpha = if cursor_blink {
        cursor_alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if effective_alpha <= 0.01 {
        return (None, None);
    }

    let mut cursor_color = theme.cursor;
    cursor_color.a *= effective_alpha;

    match shape {
        CursorShape::Block => {
            let quad = fill(cell_rect, cursor_color);
            let glyph = (effective_alpha > 0.55)
                .then_some(cell)
                .flatten()
                .and_then(|c| {
                    if c.ch == ' ' || c.ch == '\0' || c.flags.contains(CellFlags::HIDDEN) {
                        return None;
                    }
                    let bold = c.flags.contains(CellFlags::BOLD);
                    let italic = c.flags.contains(CellFlags::ITALIC);
                    let style_idx = ResolvedFontBundle::style_index(bold, italic);

                    // Fast Tier 1 ASCII direct glyph under solid Block cursor (0 shaping calls!)
                    let cp = c.ch as u32;
                    if !c.flags.contains(CellFlags::HAS_ZEROWIDTH)
                        && cp > u32::from(ASCII_ATLAS_START)
                        && cp <= u32::from(ASCII_ATLAS_END)
                        && let Ok(ascii_byte) = u8::try_from(cp)
                        && let Some(entry) = font_bundle.ascii_glyph(style_idx, ascii_byte)
                    {
                        return Some(CursorGlyphPaint::Direct {
                            origin: point(
                                px(x),
                                px(y) + font_bundle.baseline_offset_y + entry.y_offset,
                            ),
                            entry,
                            color: theme.cursor_text,
                        });
                    }

                    // Fallback Tier 2 shaping for wide/non-ASCII/combining glyph under cursor
                    let mut text = c.ch.to_string();
                    if c.flags.contains(CellFlags::HAS_ZEROWIDTH)
                        && let Some(zw) = snapshot
                            .row_extra(cursor.row, c.extra_idx)
                            .and_then(|e| e.zerowidth.as_deref())
                    {
                        text.push_str(zw);
                    }
                    let run = TextRun {
                        len: text.len(),
                        font: font_bundle.font_for(bold, italic).clone(),
                        color: theme.cursor_text,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window.text_system().shape_line(
                        SharedString::from(text),
                        px(metrics.font_size),
                        &[run],
                        None,
                    );
                    Some(CursorGlyphPaint::Shaped {
                        origin: point(px(x), px(y)),
                        line: Box::new(line),
                    })
                });
            (Some(quad), glyph)
        }
        CursorShape::Beam => {
            let beam_rect = Bounds::new(
                point(px(x), px(y + 1.0)),
                size(px(2.0), px((metrics.line_height - 2.0).max(2.0))),
            );
            (Some(fill(beam_rect, cursor_color)), None)
        }
        CursorShape::Underline => {
            let bar_rect = Bounds::new(
                point(px(x), px(y + metrics.line_height - 2.0)),
                size(px(cell_w), px(2.0)),
            );
            (Some(fill(bar_rect, cursor_color)), None)
        }
        CursorShape::HollowBlock => (
            Some(outline(cell_rect, cursor_color, BorderStyle::Solid)),
            None,
        ),
        CursorShape::Hidden => (None, None),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "scrollbar quad builder threads snapshot, theme, viewport bounds, and animation state"
)]
fn build_scrollbar_quad(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
    bounds: Bounds<Pixels>,
    right_inset_px: f32,
    opacity: f32,
    width_px: f32,
    emphasized: bool,
    scroll_pos_lines: f32,
) -> Option<PaintQuad> {
    if snapshot.history_size == 0 && snapshot.display_offset == 0 && scroll_pos_lines <= 0.001 {
        return None;
    }

    let alpha = opacity.clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return None;
    }

    let visible_rows = f32::from(snapshot.size.rows.max(1));
    let total_lines = visible_rows + snapshot.history_size as f32;
    let bounds_h: f32 = bounds.size.height.into();
    let track_pad = 6.0;
    let track_h = (bounds_h - track_pad * 2.0).max(24.0);

    let thumb_h = ((visible_rows / total_lines) * track_h).clamp(24.0, track_h);
    let max_offset = snapshot.history_size.max(1) as f32;
    let scroll_fraction = 1.0 - (scroll_pos_lines / max_offset).clamp(0.0, 1.0);
    let thumb_y =
        Into::<f32>::into(bounds.origin.y) + track_pad + scroll_fraction * (track_h - thumb_h);

    let thumb_w = width_px.clamp(3.0, 9.0);
    let thumb_x = Into::<f32>::into(bounds.origin.x) + Into::<f32>::into(bounds.size.width)
        - thumb_w
        - 3.0
        - right_inset_px;

    let emphasis_t = if emphasized || snapshot.display_offset > 0 || scroll_pos_lines > 0.001 {
        1.0
    } else {
        ((thumb_w - 4.0) / 3.0).clamp(0.0, 1.0)
    };
    let mut thumb_color = pawsh_motion::lerp_hsla(
        theme.scrollbar_thumb,
        theme.scrollbar_thumb_hover,
        emphasis_t,
    );
    thumb_color.a *= alpha;

    let mut quad = fill(
        Bounds::new(
            point(px(thumb_x), px(thumb_y)),
            size(px(thumb_w), px(thumb_h)),
        ),
        thumb_color,
    );
    quad.corner_radii = Corners::all(px(thumb_w * 0.5));
    Some(quad)
}

/// Paints visible search match highlight quads between cell backgrounds and foreground glyphs.
///
/// Runs in `O(log M + K)` where `K` is the count of matches currently inside the viewport,
/// never touching or invalidating `TerminalCanvasCache` shaped-line entries.
#[allow(
    clippy::too_many_arguments,
    reason = "search highlight painter threads match snapshot, grid metrics, theme polarity, and window"
)]
fn paint_search_highlights(
    search: &SearchMatchSnapshot,
    snapshot: &TerminalSnapshot,
    visible_rows: usize,
    include_overscan_top: bool,
    grid_left: f32,
    effective_grid_top: f32,
    cell_width: f32,
    line_height: f32,
    is_light: bool,
    window: &mut Window,
) {
    let abs_top = snapshot.abs_top_line;
    let min_abs = if include_overscan_top {
        abs_top.saturating_sub(1)
    } else {
        abs_top
    };
    let max_abs_excl = abs_top.saturating_add(visible_rows as u64);
    let max_cols = snapshot.size.cols;

    let start_idx = search
        .matches
        .partition_point(|m| m.effective_end_abs_line() < min_abs);
    if start_idx >= search.matches.len() {
        return;
    }

    let passive_fill = Hsla {
        h: 0.12,
        s: 0.90,
        l: if is_light { 0.56 } else { 0.52 },
        a: if is_light { 0.32 } else { 0.28 },
    };
    let active_fill = Hsla {
        h: 0.08,
        s: 0.96,
        l: if is_light { 0.52 } else { 0.54 },
        a: if is_light { 0.48 } else { 0.46 },
    };
    let active_border = Hsla {
        h: 0.08,
        s: 0.98,
        l: if is_light { 0.42 } else { 0.65 },
        a: 0.95,
    };

    for (rel_idx, m) in search.matches[start_idx..].iter().enumerate() {
        if m.abs_line >= max_abs_excl {
            break;
        }
        let match_end = m.effective_end_abs_line();
        let row_first = m.abs_line.max(min_abs);
        let row_last = match_end.min(max_abs_excl.saturating_sub(1));
        if row_first > row_last {
            continue;
        }
        let is_active = search.active_index == Some(start_idx + rel_idx);
        for row_abs in row_first..=row_last {
            let Some((col_start, col_end)) = m.col_range_on_line(row_abs, max_cols) else {
                continue;
            };
            let row_y = if row_abs < abs_top {
                effective_grid_top - line_height
            } else {
                effective_grid_top + (row_abs - abs_top) as f32 * line_height
            };
            let x = grid_left + f32::from(col_start) * cell_width;
            let w = f32::from(col_end - col_start) * cell_width;
            let rect = Bounds::new(point(px(x), px(row_y)), size(px(w), px(line_height)));

            let mut quad = fill(rect, if is_active { active_fill } else { passive_fill });
            quad.corner_radii = Corners::all(px(2.0));
            window.paint_quad(quad);

            if is_active {
                let mut border = outline(rect, active_border, BorderStyle::Solid);
                border.corner_radii = Corners::all(px(2.0));
                window.paint_quad(border);
            }
        }
    }
}

/// Paints deduplicated 2px amber tick marks along the standard scrollbar track when search is active.
///
/// Uses pre-bucketed relative tick offsets cached in [`TerminalCanvasCache`] during `prepaint`
/// so large search result sets (up to 100k matches) never scan every frame.
fn paint_scrollbar_search_ticks(
    search: &SearchMatchSnapshot,
    cached_offsets: &[f32],
    snapshot: &TerminalSnapshot,
    bounds: Bounds<Pixels>,
    right_inset_px: f32,
    is_light: bool,
    window: &mut Window,
) {
    let visible_rows = snapshot.size.rows.max(1) as usize;
    let total_lines = snapshot.history_size.saturating_add(visible_rows);
    if total_lines == 0 {
        return;
    }
    let bounds_h: f32 = bounds.size.height.into();
    let track_pad = 6.0;
    let track_h = (bounds_h - track_pad * 2.0).max(24.0);
    let track_top = f32::from(bounds.origin.y) + track_pad;
    let tick_w = 5.0;
    let tick_x =
        f32::from(bounds.origin.x) + f32::from(bounds.size.width) - tick_w - 3.0 - right_inset_px;

    let abs_line_zero = snapshot
        .abs_top_line
        .saturating_add(snapshot.display_offset as u64);
    let oldest_abs = abs_line_zero.saturating_sub(snapshot.history_size as u64);
    let denom = total_lines as f32;

    let tick_color = Hsla {
        h: 0.11,
        s: 0.92,
        l: if is_light { 0.48 } else { 0.58 },
        a: 0.78,
    };
    let active_color = Hsla {
        h: 0.08,
        s: 0.98,
        l: 0.54,
        a: 0.96,
    };

    for &rel_y in cached_offsets {
        let y = track_top + rel_y;
        window.paint_quad(fill(
            Bounds::new(point(px(tick_x), px(y)), size(px(tick_w), px(2.0))),
            tick_color,
        ));
    }

    if let Some(active) = search.active_match() {
        let rel = active.abs_line.saturating_sub(oldest_abs) as f32;
        let frac = (rel / denom).clamp(0.0, 1.0);
        let y = track_top + frac * (track_h - 3.0).max(0.0);
        window.paint_quad(fill(
            Bounds::new(
                point(px(tick_x - 1.0), px(y)),
                size(px(tick_w + 2.0), px(3.0)),
            ),
            active_color,
        ));
    }
}
