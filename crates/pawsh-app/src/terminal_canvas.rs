//! GPU-accelerated custom GPUI [`Element`] terminal grid canvas (`TerminalCanvas`),
//! dynamic monospace font metrics, batched background quad & text-run painting,
//! cursor rendering, thin overlay scrollbar, coordinate mapping, and keystroke translation.

use crate::theme_runtime::ResolvedTheme;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Element, ElementId, Font, FontFallbacks,
    FontFeatures, FontStyle, FontWeight, GlobalElementId, Hsla, InspectorElementId, IntoElement,
    Keystroke, LayoutId, PaintQuad, ParentElement, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, Style, Styled, TextAlign, TextRun, UnderlineStyle, Window, div, fill,
    outline, point, px, relative, size, transparent_black,
};
use pawsh_config::TerminalSettings;
use pawsh_core::{
    CellFlags, ColorSpec, CursorShape, KeyCode, Modifiers, SelectionPoint, TerminalCell,
    TerminalInputEvent, TerminalSelection, TerminalSize, TerminalSnapshot,
};
use std::panic::Location;
use std::rc::Rc;
use std::sync::Arc;

/// Measured monospace glyph cell dimensions in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_width: f32,
    pub line_height: f32,
    pub font_size: f32,
}

impl CellMetrics {
    /// Computes the number of `(cols, rows)` and integer cell pixel dimensions that fit
    /// inside a viewport of `(width_px, height_px)` after subtracting `padding` on all sides.
    pub fn grid_size_for_bounds(&self, width_px: f32, height_px: f32, padding: f32) -> TerminalSize {
        let usable_w = (width_px - padding * 2.0).max(self.cell_width);
        let usable_h = (height_px - padding * 2.0).max(self.line_height);
        let cols = (usable_w / self.cell_width.max(1.0)).floor().clamp(2.0, 1000.0) as u16;
        let rows = (usable_h / self.line_height.max(1.0)).floor().clamp(1.0, 500.0) as u16;
        TerminalSize::with_cell_px(
            cols,
            rows,
            self.cell_width.round().max(1.0) as u16,
            self.line_height.round().max(1.0) as u16,
        )
    }
}

/// Converts a canvas-local pointer position into clamped `(col, row)` grid coordinates.
pub fn pixel_to_cell(
    local_pos: Point<Pixels>,
    metrics: CellMetrics,
    padding: f32,
    cols: u16,
    rows: u16,
) -> (u16, u16) {
    let x: f32 = local_pos.x.into();
    let y: f32 = local_pos.y.into();
    let max_col = cols.saturating_sub(1);
    let max_row = rows.saturating_sub(1);

    let col = ((x - padding) / metrics.cell_width.max(1.0)).floor();
    let row = ((y - padding) / metrics.line_height.max(1.0)).floor();

    (
        col.clamp(0.0, max_col as f32) as u16,
        row.clamp(0.0, max_row as f32) as u16,
    )
}

/// Translates a GPUI [`Keystroke`] into a [`TerminalInputEvent`] suitable for
/// `pawsh_term::TerminalEngine::encode_input`.
///
/// Returns `None` for OS command shortcuts (`platform` / Cmd / Super) so application
/// hotkeys are not forwarded to the shell.
pub fn keystroke_to_terminal_input(keystroke: &Keystroke) -> Option<TerminalInputEvent> {
    let m = &keystroke.modifiers;

    // Never forward macOS Cmd / Windows Win / Linux Super shortcuts into the terminal PTY.
    if m.platform {
        return None;
    }

    let mut mods = Modifiers::empty();
    if m.shift {
        mods |= Modifiers::SHIFT;
    }
    if m.control {
        mods |= Modifiers::CTRL;
    }
    if m.alt {
        mods |= Modifiers::ALT;
    }

    let key = keystroke.key.as_str();
    let special = match key {
        "enter" => Some(KeyCode::Enter),
        "backspace" => Some(KeyCode::Backspace),
        "tab" => Some(KeyCode::Tab),
        "escape" => Some(KeyCode::Escape),
        "up" => Some(KeyCode::Up),
        "down" => Some(KeyCode::Down),
        "left" => Some(KeyCode::Left),
        "right" => Some(KeyCode::Right),
        "home" => Some(KeyCode::Home),
        "end" => Some(KeyCode::End),
        "pageup" => Some(KeyCode::PageUp),
        "pagedown" => Some(KeyCode::PageDown),
        "insert" => Some(KeyCode::Insert),
        "delete" => Some(KeyCode::Delete),
        "f1" => Some(KeyCode::F(1)),
        "f2" => Some(KeyCode::F(2)),
        "f3" => Some(KeyCode::F(3)),
        "f4" => Some(KeyCode::F(4)),
        "f5" => Some(KeyCode::F(5)),
        "f6" => Some(KeyCode::F(6)),
        "f7" => Some(KeyCode::F(7)),
        "f8" => Some(KeyCode::F(8)),
        "f9" => Some(KeyCode::F(9)),
        "f10" => Some(KeyCode::F(10)),
        "f11" => Some(KeyCode::F(11)),
        "f12" => Some(KeyCode::F(12)),
        _ => None,
    };

    if let Some(code) = special {
        return Some(TerminalInputEvent::Key {
            code,
            modifiers: mods,
        });
    }

    // Control or Alt combinations (e.g. Ctrl+C, Ctrl+D, Ctrl+Space, Alt+b, Alt+f)
    if m.control || m.alt {
        if key == "space" {
            return Some(TerminalInputEvent::Key {
                code: KeyCode::Char(' '),
                modifiers: mods,
            });
        }
        let mut chars = key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return Some(TerminalInputEvent::Key {
                code: KeyCode::Char(ch),
                modifiers: mods,
            });
        }
        if let Some(kc) = &keystroke.key_char {
            let mut kc_chars = kc.chars();
            if let (Some(ch), None) = (kc_chars.next(), kc_chars.next()) {
                return Some(TerminalInputEvent::Key {
                    code: KeyCode::Char(ch),
                    modifiers: mods,
                });
            }
        }
        return None;
    }

    // Printable character / IME text input
    if let Some(text) = &keystroke.key_char
        && !text.is_empty()
    {
        return Some(TerminalInputEvent::Text(text.clone()));
    }

    if key == "space" {
        return Some(TerminalInputEvent::Text(" ".to_string()));
    }

    let mut chars = key.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return Some(TerminalInputEvent::Text(ch.to_string()));
    }

    None
}

/// High-performance custom GPUI [`Element`] that renders a [`TerminalSnapshot`] directly
/// using batched background quads, shaped monospace text runs, crisp cursors, and a thin
/// overlay scrollback indicator.
pub struct TerminalCanvas {
    id: ElementId,
    snapshot: Arc<TerminalSnapshot>,
    theme: ResolvedTheme,
    settings: TerminalSettings,
    focused: bool,
    cursor_blink_visible: bool,
    bold_as_bright: bool,
    on_resize: Option<Rc<dyn Fn(TerminalSize)>>,
}

impl TerminalCanvas {
    pub fn new(
        id: impl Into<ElementId>,
        snapshot: impl Into<Arc<TerminalSnapshot>>,
        theme: ResolvedTheme,
        settings: TerminalSettings,
    ) -> Self {
        Self {
            id: id.into(),
            snapshot: snapshot.into(),
            theme,
            settings,
            focused: true,
            cursor_blink_visible: true,
            bold_as_bright: true,
            on_resize: None,
        }
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn cursor_blink_visible(mut self, visible: bool) -> Self {
        self.cursor_blink_visible = visible;
        self
    }

    pub fn bold_as_bright(mut self, enabled: bool) -> Self {
        self.bold_as_bright = enabled;
        self
    }

    /// Registers a callback invoked whenever the viewport bounds imply a different
    /// `(cols, rows)` terminal grid size than `snapshot.size`.
    pub fn on_resize(mut self, callback: impl Fn(TerminalSize) + 'static) -> Self {
        self.on_resize = Some(Rc::new(callback));
        self
    }

    fn build_font(&self, bold: bool, italic: bool) -> Font {
        let mut fallback_families = vec![
            "JetBrains Mono".to_string(),
            "SF Mono".to_string(),
            "Cascadia Mono".to_string(),
            "Menlo".to_string(),
            "Consolas".to_string(),
            "Monospace".to_string(),
        ];
        fallback_families.retain(|f| f != &self.settings.font_family);

        Font {
            family: SharedString::from(self.settings.font_family.clone()),
            features: FontFeatures::default(),
            fallbacks: Some(FontFallbacks::from_fonts(fallback_families)),
            weight: if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            style: if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
        }
    }

    fn measure_cell_metrics(&self, window: &Window) -> CellMetrics {
        let font_size = self.settings.font_size.clamp(9.0, 32.0);
        let line_height = (font_size * self.settings.line_height.clamp(1.0, 1.8)).ceil();
        let base_font = self.build_font(false, false);
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&base_font);
        let cell_width = text_system
            .advance(font_id, px(font_size), 'm')
            .map(|adv| {
                let w: f32 = adv.width.into();
                if w > 1.0 { w } else { font_size * 0.6 }
            })
            .unwrap_or(font_size * 0.6);

        CellMetrics {
            cell_width,
            line_height,
            font_size,
        }
    }
}

/// Pre-shaped segment anchored at a specific grid origin so both fast full-row runs
/// and wide-character / cursor-override glyphs stay locked to exact columns.
struct PaintedTextSegment {
    origin: Point<Pixels>,
    line: ShapedLine,
}

#[doc(hidden)]
pub struct TerminalCanvasPrepaint {
    metrics: CellMetrics,
    bg_quads: Vec<PaintQuad>,
    text_segments: Vec<PaintedTextSegment>,
    cursor_quad: Option<PaintQuad>,
    cursor_glyph: Option<PaintedTextSegment>,
    scrollbar_quad: Option<PaintQuad>,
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
        let metrics = self.measure_cell_metrics(window);
        let padding = self.theme.acrylic.terminal_padding;
        let bounds_w: f32 = bounds.size.width.into();
        let bounds_h: f32 = bounds.size.height.into();

        // Notify session controller if viewport dimensions changed
        let measured_size = metrics.grid_size_for_bounds(bounds_w, bounds_h, padding);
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

        let cols = self.snapshot.size.cols as usize;
        let rows = self.snapshot.size.rows as usize;
        let selection = self.snapshot.selection;
        let display_offset = self.snapshot.display_offset;

        let font_regular = self.build_font(false, false);
        let font_bold = self.build_font(true, false);
        let font_italic = self.build_font(false, true);
        let font_bold_italic = self.build_font(true, true);

        let mut bg_quads = Vec::with_capacity(rows * 2);
        let mut text_segments = Vec::with_capacity(rows);

        for row in 0..rows {
            let row_cells = self.snapshot.row_slice(row);
            if row_cells.is_empty() {
                continue;
            }
            let row_y = grid_top + row as f32 * metrics.line_height;
            if row_y > origin_y + bounds_h {
                break;
            }

            // 1) Batch contiguous non-default background cells into minimal quads.
            let spans = collect_row_bg_spans(
                row_cells,
                row,
                selection,
                display_offset,
                &self.theme,
                self.bold_as_bright,
            );
            for span in spans {
                let x = grid_left + span.start_col as f32 * metrics.cell_width;
                let w = (span.end_col - span.start_col) as f32 * metrics.cell_width;
                bg_quads.push(fill(
                    Bounds::new(point(px(x), px(row_y)), size(px(w), px(metrics.line_height))),
                    span.color,
                ));
            }

            // 2) Shape visible text runs for this row.
            let has_wide_or_combining = row_cells.iter().any(|c| {
                c.flags.intersects(
                    CellFlags::WIDE_CHAR
                        | CellFlags::WIDE_CHAR_SPACER
                        | CellFlags::LEADING_WIDE_CHAR_SPACER,
                ) || c.zerowidth.is_some()
            });

            if !has_wide_or_combining {
                // Fast path: single shaped line for the entire row, locked to `cell_width`.
                if let Some((text, runs)) = build_narrow_row_runs(
                    row_cells,
                    row,
                    selection,
                    display_offset,
                    &self.theme,
                    self.bold_as_bright,
                    &font_regular,
                    &font_bold,
                    &font_italic,
                    &font_bold_italic,
                ) {
                    let shaped = window.text_system().shape_line(
                        SharedString::from(text),
                        px(metrics.font_size),
                        &runs,
                        Some(px(metrics.cell_width)),
                    );
                    text_segments.push(PaintedTextSegment {
                        origin: point(px(grid_left), px(row_y)),
                        line: shaped,
                    });
                }
            } else {
                // Wide-char / combining-mark path: segment around wide cells so every column aligns.
                let segments = build_mixed_width_segments(
                    row_cells,
                    row,
                    selection,
                    display_offset,
                    &self.theme,
                    self.bold_as_bright,
                    &font_regular,
                    &font_bold,
                    &font_italic,
                    &font_bold_italic,
                );
                for seg in segments {
                    let force_w = if seg.is_wide {
                        None
                    } else {
                        Some(px(metrics.cell_width))
                    };
                    let shaped = window.text_system().shape_line(
                        SharedString::from(seg.text),
                        px(metrics.font_size),
                        &seg.runs,
                        force_w,
                    );
                    let seg_x = grid_left + seg.start_col as f32 * metrics.cell_width;
                    text_segments.push(PaintedTextSegment {
                        origin: point(px(seg_x), px(row_y)),
                        line: shaped,
                    });
                }
            }
        }

        // 3) Build cursor quad (+ inverse glyph overlay for solid Block cursor).
        let (cursor_quad, cursor_glyph) = build_cursor_visual(
            &self.snapshot,
            &self.theme,
            &self.settings,
            metrics,
            grid_left,
            grid_top,
            cols,
            rows,
            self.focused,
            self.cursor_blink_visible,
            &font_regular,
            &font_bold,
            &font_italic,
            &font_bold_italic,
            window,
        );

        // 4) Build thin overlay scrollbar when scrollback history exists.
        let scrollbar_quad = build_scrollbar_quad(&self.snapshot, &self.theme, bounds);

        TerminalCanvasPrepaint {
            metrics,
            bg_quads,
            text_segments,
            cursor_quad,
            cursor_glyph,
            scrollbar_quad,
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
        let line_height = px(prepaint.metrics.line_height);
        let term_bg = self.theme.term_bg;
        let unfocused_veil = if !self.focused && self.theme.acrylic.dim_unfocused_panes {
            Some(self.theme.unfocused_pane_veil)
        } else {
            None
        };

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Base Z1 translucent terminal wash
            window.paint_quad(fill(bounds, term_bg));

            // Batched cell background quads (non-default / inverse / selection fills)
            for quad in prepaint.bg_quads.drain(..) {
                window.paint_quad(quad);
            }

            // Shaped monospace text lines
            for seg in &prepaint.text_segments {
                let _ = seg.line.paint(
                    seg.origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }

            // Cursor quad + solid block cursor glyph legibility pass
            if let Some(quad) = prepaint.cursor_quad.take() {
                window.paint_quad(quad);
            }
            if let Some(glyph) = &prepaint.cursor_glyph {
                let _ = glyph.line.paint(
                    glyph.origin,
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }

            // Thin overlay scrollbar thumb
            if let Some(scrollbar) = prepaint.scrollbar_quad.take() {
                window.paint_quad(scrollbar);
            }

            // Subtle dimming veil on unfocused split panes
            if let Some(veil) = unfocused_veil {
                window.paint_quad(fill(bounds, veil));
            }
        });
    }
}

/// Returns `true` if visible `(col, row)` falls inside `selection` accounting for `display_offset`.
pub fn is_cell_selected(
    selection: Option<TerminalSelection>,
    display_offset: usize,
    col: usize,
    row: usize,
) -> bool {
    let Some(sel) = selection else {
        return false;
    };
    let line = row as i32 - display_offset as i32;
    let (start, end) = sel.ordered();
    if sel.block {
        let min_col = start.col.min(end.col);
        let max_col = start.col.max(end.col);
        line >= start.line && line <= end.line && col >= min_col && col <= max_col
    } else {
        let pt = SelectionPoint { line, col };
        pt >= start && pt <= end
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BgSpan {
    start_col: usize,
    end_col: usize,
    color: Hsla,
}

/// Resolves effective `(fg, bg, paint_bg)` for a single cell.
#[inline]
fn resolve_cell_colors(
    cell: &TerminalCell,
    selected: bool,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
) -> (Hsla, Option<Hsla>) {
    if selected {
        let fg = if cell.flags.contains(CellFlags::HIDDEN) {
            transparent_black()
        } else {
            theme.selection_fg
        };
        return (fg, Some(theme.selection_bg));
    }

    let is_bold = cell.flags.contains(CellFlags::BOLD);
    let is_dim = cell.flags.contains(CellFlags::DIM);
    let is_inverse = cell.flags.contains(CellFlags::INVERSE);

    let raw_fg = theme.resolve_cell_color_with_dim(&cell.fg, true, is_bold, bold_as_bright, is_dim);
    let has_explicit_bg = !matches!(cell.bg, ColorSpec::DefaultBg);
    let raw_bg = if has_explicit_bg {
        theme.resolve_cell_color(&cell.bg, false, false, false)
    } else {
        theme.term_bg
    };

    let (fg, bg) = if is_inverse {
        // Inverse swaps fg/bg and always paints an explicit opaque cell background.
        let inv_fg = if has_explicit_bg {
            raw_bg
        } else {
            theme.cursor_text
        };
        let inv_bg = theme.resolve_cell_color(&cell.fg, true, is_bold, bold_as_bright);
        (inv_fg, Some(inv_bg))
    } else {
        (raw_fg, if has_explicit_bg { Some(raw_bg) } else { None })
    };

    let final_fg = if cell.flags.contains(CellFlags::HIDDEN) {
        transparent_black()
    } else {
        fg
    };

    (final_fg, bg)
}

fn collect_row_bg_spans(
    row_cells: &[TerminalCell],
    row: usize,
    selection: Option<TerminalSelection>,
    display_offset: usize,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
) -> Vec<BgSpan> {
    let mut spans: Vec<BgSpan> = Vec::new();
    let mut active: Option<BgSpan> = None;

    for (col, cell) in row_cells.iter().enumerate() {
        let selected = is_cell_selected(selection, display_offset, col, row);
        let (_, maybe_bg) = resolve_cell_colors(cell, selected, theme, bold_as_bright);

        match (maybe_bg, &mut active) {
            (Some(color), Some(span)) if span.color == color && span.end_col == col => {
                span.end_col = col + 1;
            }
            (Some(color), Some(span)) => {
                spans.push(*span);
                *span = BgSpan {
                    start_col: col,
                    end_col: col + 1,
                    color,
                };
            }
            (Some(color), None) => {
                active = Some(BgSpan {
                    start_col: col,
                    end_col: col + 1,
                    color,
                });
            }
            (None, Some(span)) => {
                spans.push(*span);
                active = None;
            }
            (None, None) => {}
        }
    }

    if let Some(span) = active {
        spans.push(span);
    }
    spans
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunStyleKey {
    bold: bool,
    italic: bool,
    fg_bits: [u32; 4],
    underline_kind: u8,
    underline_color_bits: [u32; 4],
    strikeout: bool,
}

fn hsla_bits(c: Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

#[allow(clippy::too_many_arguments)]
fn make_text_run(
    len: usize,
    cell: &TerminalCell,
    fg: Hsla,
    theme: &ResolvedTheme,
    font_regular: &Font,
    font_bold: &Font,
    font_italic: &Font,
    font_bold_italic: &Font,
) -> (RunStyleKey, TextRun) {
    let bold = cell.flags.contains(CellFlags::BOLD);
    let italic = cell.flags.contains(CellFlags::ITALIC);
    let font = match (bold, italic) {
        (true, true) => font_bold_italic.clone(),
        (true, false) => font_bold.clone(),
        (false, true) => font_italic.clone(),
        (false, false) => font_regular.clone(),
    };

    let (underline_kind, underline_color) = if cell.flags.contains(CellFlags::UNDERCURL) {
        (3u8, cell.underline_color.map(|u| theme.resolve_cell_color(&u, true, false, false)))
    } else if cell.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
        (2u8, cell.underline_color.map(|u| theme.resolve_cell_color(&u, true, false, false)))
    } else if cell.flags.contains(CellFlags::UNDERLINE) {
        (1u8, cell.underline_color.map(|u| theme.resolve_cell_color(&u, true, false, false)))
    } else {
        (0u8, None)
    };

    let underline = match underline_kind {
        0 => None,
        1 => Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(underline_color.unwrap_or(fg)),
            wavy: false,
        }),
        2 => Some(UnderlineStyle {
            thickness: px(2.0),
            color: Some(underline_color.unwrap_or(fg)),
            wavy: false,
        }),
        _ => Some(UnderlineStyle {
            thickness: px(1.5),
            color: Some(underline_color.unwrap_or(fg)),
            wavy: true,
        }),
    };

    let strikeout = cell.flags.contains(CellFlags::STRIKEOUT);
    let strikethrough = strikeout.then_some(StrikethroughStyle {
        thickness: px(1.0),
        color: Some(fg),
    });

    let key = RunStyleKey {
        bold,
        italic,
        fg_bits: hsla_bits(fg),
        underline_kind,
        underline_color_bits: hsla_bits(underline_color.unwrap_or(fg)),
        strikeout,
    };

    let run = TextRun {
        len,
        font,
        color: fg,
        background_color: None,
        underline,
        strikethrough,
    };

    (key, run)
}

#[allow(clippy::too_many_arguments)]
fn build_narrow_row_runs(
    row_cells: &[TerminalCell],
    row: usize,
    selection: Option<TerminalSelection>,
    display_offset: usize,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
    font_regular: &Font,
    font_bold: &Font,
    font_italic: &Font,
    font_bold_italic: &Font,
) -> Option<(String, Vec<TextRun>)> {
    // Trim trailing default unstyled spaces to avoid unnecessary shaping work.
    let last_visible = row_cells.iter().rposition(|c| {
        c.ch != ' '
            || c.flags.intersects(
                CellFlags::UNDERLINE
                    | CellFlags::DOUBLE_UNDERLINE
                    | CellFlags::UNDERCURL
                    | CellFlags::STRIKEOUT,
            )
    })?;

    let slice = &row_cells[..=last_visible];
    let mut text = String::with_capacity(slice.len());
    let mut runs: Vec<TextRun> = Vec::with_capacity(8);
    let mut last_key: Option<RunStyleKey> = None;

    for (col, cell) in slice.iter().enumerate() {
        let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
            ' '
        } else {
            cell.ch
        };
        let char_len = ch.len_utf8();
        text.push(ch);

        let selected = is_cell_selected(selection, display_offset, col, row);
        let (fg, _) = resolve_cell_colors(cell, selected, theme, bold_as_bright);
        let (key, run) = make_text_run(
            char_len,
            cell,
            fg,
            theme,
            font_regular,
            font_bold,
            font_italic,
            font_bold_italic,
        );

        if last_key == Some(key) {
            if let Some(prev) = runs.last_mut() {
                prev.len += char_len;
            }
        } else {
            runs.push(run);
            last_key = Some(key);
        }
    }

    if text.is_empty() {
        None
    } else {
        Some((text, runs))
    }
}

struct MixedWidthSegment {
    start_col: usize,
    is_wide: bool,
    text: String,
    runs: Vec<TextRun>,
}

#[allow(clippy::too_many_arguments)]
fn build_mixed_width_segments(
    row_cells: &[TerminalCell],
    row: usize,
    selection: Option<TerminalSelection>,
    display_offset: usize,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
    font_regular: &Font,
    font_bold: &Font,
    font_italic: &Font,
    font_bold_italic: &Font,
) -> Vec<MixedWidthSegment> {
    let mut segments: Vec<MixedWidthSegment> = Vec::new();
    let mut current: Option<(MixedWidthSegment, Option<RunStyleKey>)> = None;

    for (col, cell) in row_cells.iter().enumerate() {
        if cell
            .flags
            .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let is_wide = cell.flags.contains(CellFlags::WIDE_CHAR) || cell.zerowidth.is_some();
        let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
            ' '
        } else {
            cell.ch
        };

        let is_plain_blank = ch == ' '
            && cell.zerowidth.is_none()
            && !cell.flags.intersects(
                CellFlags::UNDERLINE
                    | CellFlags::DOUBLE_UNDERLINE
                    | CellFlags::UNDERCURL
                    | CellFlags::STRIKEOUT,
            );

        if is_wide {
            if let Some((seg, _)) = current.take() {
                segments.push(seg);
            }
            let mut text = String::new();
            text.push(ch);
            if let Some(zw) = &cell.zerowidth {
                text.push_str(zw);
            }
            let selected = is_cell_selected(selection, display_offset, col, row);
            let (fg, _) = resolve_cell_colors(cell, selected, theme, bold_as_bright);
            let (_, run) = make_text_run(
                text.len(),
                cell,
                fg,
                theme,
                font_regular,
                font_bold,
                font_italic,
                font_bold_italic,
            );
            segments.push(MixedWidthSegment {
                start_col: col,
                is_wide: true,
                text,
                runs: vec![run],
            });
            continue;
        }

        if is_plain_blank && current.is_none() {
            continue;
        }

        let selected = is_cell_selected(selection, display_offset, col, row);
        let (fg, _) = resolve_cell_colors(cell, selected, theme, bold_as_bright);
        let char_len = ch.len_utf8();
        let (key, run) = make_text_run(
            char_len,
            cell,
            fg,
            theme,
            font_regular,
            font_bold,
            font_italic,
            font_bold_italic,
        );

        match &mut current {
            Some((seg, last_key)) => {
                seg.text.push(ch);
                if *last_key == Some(key) {
                    if let Some(prev) = seg.runs.last_mut() {
                        prev.len += char_len;
                    }
                } else {
                    seg.runs.push(run);
                    *last_key = Some(key);
                }
            }
            None => {
                current = Some((
                    MixedWidthSegment {
                        start_col: col,
                        is_wide: false,
                        text: ch.to_string(),
                        runs: vec![run],
                    },
                    Some(key),
                ));
            }
        }
    }

    if let Some((seg, _)) = current {
        segments.push(seg);
    }

    segments
}

#[allow(clippy::too_many_arguments)]
fn build_cursor_visual(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
    settings: &TerminalSettings,
    metrics: CellMetrics,
    grid_left: f32,
    grid_top: f32,
    cols: usize,
    rows: usize,
    focused: bool,
    blink_visible: bool,
    font_regular: &Font,
    font_bold: &Font,
    font_italic: &Font,
    font_bold_italic: &Font,
    window: &Window,
) -> (Option<PaintQuad>, Option<PaintedTextSegment>) {
    let cursor = snapshot.cursor;
    if !cursor.visible
        || snapshot.display_offset > 0
        || cursor.col >= cols
        || cursor.row >= rows
    {
        return (None, None);
    }

    let shape = match cursor.shape {
        CursorShape::Hidden => return (None, None),
        CursorShape::HollowBlock => CursorShape::HollowBlock,
        _ => settings.cursor_style,
    };

    let cell = snapshot.cell_at(cursor.col, cursor.row);
    let cell_w = if cell.is_some_and(|c| c.flags.contains(CellFlags::WIDE_CHAR)) {
        metrics.cell_width * 2.0
    } else {
        metrics.cell_width
    };
    let x = grid_left + cursor.col as f32 * metrics.cell_width;
    let y = grid_top + cursor.row as f32 * metrics.line_height;
    let cell_rect = Bounds::new(point(px(x), px(y)), size(px(cell_w), px(metrics.line_height)));

    // Unfocused pane always renders a crisp hollow 1px cursor outline (`design-spec.md` §2.4).
    if !focused || matches!(shape, CursorShape::HollowBlock) {
        return (
            Some(outline(cell_rect, theme.cursor, BorderStyle::Solid)),
            None,
        );
    }

    if settings.cursor_blink && !blink_visible {
        return (None, None);
    }

    match shape {
        CursorShape::Block => {
            let quad = fill(cell_rect, theme.cursor);
            let glyph = cell.and_then(|c| {
                if c.ch == ' ' || c.ch == '\0' || c.flags.contains(CellFlags::HIDDEN) {
                    return None;
                }
                let mut text = c.ch.to_string();
                if let Some(zw) = &c.zerowidth {
                    text.push_str(zw);
                }
                let (_, run) = make_text_run(
                    text.len(),
                    c,
                    theme.cursor_text,
                    theme,
                    font_regular,
                    font_bold,
                    font_italic,
                    font_bold_italic,
                );
                let line = window.text_system().shape_line(
                    SharedString::from(text),
                    px(metrics.font_size),
                    &[run],
                    None,
                );
                Some(PaintedTextSegment {
                    origin: point(px(x), px(y)),
                    line,
                })
            });
            (Some(quad), glyph)
        }
        CursorShape::Beam => {
            let beam_rect = Bounds::new(
                point(px(x), px(y + 1.0)),
                size(px(2.0), px((metrics.line_height - 2.0).max(2.0))),
            );
            (Some(fill(beam_rect, theme.cursor)), None)
        }
        CursorShape::Underline => {
            let bar_rect = Bounds::new(
                point(px(x), px(y + metrics.line_height - 2.0)),
                size(px(cell_w), px(2.0)),
            );
            (Some(fill(bar_rect, theme.cursor)), None)
        }
        CursorShape::HollowBlock => (
            Some(outline(cell_rect, theme.cursor, BorderStyle::Solid)),
            None,
        ),
        CursorShape::Hidden => (None, None),
    }
}

fn build_scrollbar_quad(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
    bounds: Bounds<Pixels>,
) -> Option<PaintQuad> {
    if snapshot.history_size == 0 && snapshot.display_offset == 0 {
        return None;
    }

    let visible_rows = snapshot.size.rows.max(1) as f32;
    let total_lines = visible_rows + snapshot.history_size as f32;
    let bounds_h: f32 = bounds.size.height.into();
    let track_pad = 6.0;
    let track_h = (bounds_h - track_pad * 2.0).max(24.0);

    let thumb_h = ((visible_rows / total_lines) * track_h).clamp(24.0, track_h);
    let max_offset = snapshot.history_size.max(1) as f32;
    // display_offset == 0 is bottom (fraction = 1.0); display_offset == history_size is top (0.0).
    let scroll_fraction = 1.0 - (snapshot.display_offset as f32 / max_offset).clamp(0.0, 1.0);
    let thumb_y = Into::<f32>::into(bounds.origin.y) + track_pad + scroll_fraction * (track_h - thumb_h);

    let thumb_w = if snapshot.display_offset > 0 { 6.0 } else { 4.0 };
    let thumb_x = Into::<f32>::into(bounds.origin.x) + Into::<f32>::into(bounds.size.width) - thumb_w - 3.0;
    let thumb_color = if snapshot.display_offset > 0 {
        theme.scrollbar_thumb_hover
    } else {
        theme.scrollbar_thumb
    };

    let mut quad = fill(
        Bounds::new(point(px(thumb_x), px(thumb_y)), size(px(thumb_w), px(thumb_h))),
        thumb_color,
    );
    quad.corner_radii = Corners::all(px(thumb_w * 0.5));
    Some(quad)
}

/// Renders a placeholder terminal viewport surface (preserved for Phase 2 compatibility
/// with `main.rs` until Phase 3 wires live [`TerminalCanvas`] instances into every pane).
pub fn render_terminal_placeholder(
    snapshot: &TerminalSnapshot,
    theme: &ResolvedTheme,
) -> impl IntoElement {
    let dims = format!("{} × {}", snapshot.size.cols, snapshot.size.rows);
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_center()
        .items_center()
        .gap(px(8.0))
        .p(px(theme.acrylic.terminal_padding))
        .bg(theme.term_bg)
        .text_color(theme.term_fg)
        .child(
            div()
                .text_sm()
                .text_color(theme.accent)
                .child("Pawsh Terminal Canvas Ready"),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format!("Grid {dims} · Acrylic Vibrancy Active")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::{AcrylicSettings, Theme};
    use pawsh_core::RgbColor;

    fn gpui_keystroke(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
    ) -> Keystroke {
        Keystroke {
            modifiers: gpui::Modifiers {
                control: ctrl,
                alt,
                shift,
                platform,
                function: false,
            },
            key: key.to_string(),
            key_char: key_char.map(|s| s.to_string()),
        }
    }

    #[test]
    fn pixel_to_cell_accounts_for_padding_and_clamps() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 18.0,
            font_size: 13.5,
        };
        assert_eq!(pixel_to_cell(point(px(0.0), px(0.0)), metrics, 12.0, 80, 24), (0, 0));
        assert_eq!(pixel_to_cell(point(px(12.0), px(12.0)), metrics, 12.0, 80, 24), (0, 0));
        assert_eq!(pixel_to_cell(point(px(28.0), px(48.0)), metrics, 12.0, 80, 24), (2, 2));
        assert_eq!(pixel_to_cell(point(px(5000.0), px(5000.0)), metrics, 12.0, 80, 24), (79, 23));
    }

    #[test]
    fn grid_size_for_bounds_computes_exact_cols_and_rows() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 18.0,
            font_size: 13.5,
        };
        // 12px padding on each side => 24px total; (824 - 24) / 8 = 100 cols; (564 - 24) / 18 = 30 rows
        let sz = metrics.grid_size_for_bounds(824.0, 564.0, 12.0);
        assert_eq!(sz.cols, 100);
        assert_eq!(sz.rows, 30);
        assert_eq!(sz.cell_width_px, 8);
        assert_eq!(sz.cell_height_px, 18);
    }

    #[test]
    fn keystroke_translation_handles_text_special_ctrl_alt_and_ignores_platform() {
        // Printable char
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("a", Some("a"), false, false, false, false)),
            Some(TerminalInputEvent::Text("a".into()))
        );
        // Shift+Tab
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("tab", None, false, false, true, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::Tab,
                modifiers: Modifiers::SHIFT,
            })
        );
        // Ctrl+C
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("c", None, true, false, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::Char('c'),
                modifiers: Modifiers::CTRL,
            })
        );
        // Alt+b
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("b", None, false, true, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::Char('b'),
                modifiers: Modifiers::ALT,
            })
        );
        // Function key F5
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("f5", None, false, false, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::F(5),
                modifiers: Modifiers::empty(),
            })
        );
        // Cmd+K (platform modifier) ignored so app shortcut owns it
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("k", None, false, false, false, true)),
            None
        );
    }

    #[test]
    fn background_span_batching_merges_contiguous_same_color_cells() {
        let theme = ResolvedTheme::resolve(&Theme::pawsh_obsidian(), &AcrylicSettings::default());
        let red_bg = ColorSpec::Rgb(RgbColor::new(200, 40, 40));
        let blue_bg = ColorSpec::Rgb(RgbColor::new(40, 80, 200));

        let mut row = vec![TerminalCell::default(); 8];
        row[1].bg = red_bg;
        row[2].bg = red_bg;
        row[3].bg = red_bg;
        row[4].bg = blue_bg;
        row[6].flags = CellFlags::INVERSE;

        let spans = collect_row_bg_spans(&row, 0, None, 0, &theme, true);
        assert_eq!(spans.len(), 3);
        assert_eq!((spans[0].start_col, spans[0].end_col), (1, 4));
        assert_eq!((spans[1].start_col, spans[1].end_col), (4, 5));
        assert_eq!((spans[2].start_col, spans[2].end_col), (6, 7));
    }

    #[test]
    fn selection_containment_handles_normal_and_block_modes() {
        let sel = TerminalSelection {
            start: SelectionPoint { line: 0, col: 4 },
            end: SelectionPoint { line: 1, col: 2 },
            block: false,
        };
        assert!(!is_cell_selected(Some(sel), 0, 3, 0));
        assert!(is_cell_selected(Some(sel), 0, 4, 0));
        assert!(is_cell_selected(Some(sel), 0, 10, 0));
        assert!(is_cell_selected(Some(sel), 0, 2, 1));
        assert!(!is_cell_selected(Some(sel), 0, 3, 1));

        let block_sel = TerminalSelection {
            start: SelectionPoint { line: 0, col: 2 },
            end: SelectionPoint { line: 2, col: 5 },
            block: true,
        };
        assert!(is_cell_selected(Some(block_sel), 0, 3, 1));
        assert!(!is_cell_selected(Some(block_sel), 0, 6, 1));
    }
}
