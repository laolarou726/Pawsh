//! Pure, allocation-frugal two-tier terminal row preparation & caching engine.
//!
//! Shared directly between the live GPUI `TerminalCanvas` element and the headless
//! Criterion benchmark suite (`benches/render_prep_bench.rs`) so benchmark results measure
//! the exact production pipeline:
//! - **O(1) blank-row early out** returning a static shared sentinel (`0` allocs).
//! - **Dual-level row cache**:
//!   1. Per-row slot (`row_slots[row]`) keyed by `Arc::ptr_eq` immutable `TerminalRow` identity plus `(sel_range, theme_gen, font_gen, highlight_gen, bold_as_bright, allow_tier1)` -> `0` allocs, `0` scans, `0` shaping on idle/partial frames.
//!   2. Content-hash LRU (`shaped_row_lru`, cap 512) keyed by `(content_hash, last_visible_col, row_flags, cols, sel_range, theme_gen, font_gen, bold_as_bright)` -> `0` allocs, `0` shaping across scroll shifts!
//! - **Tier 1 (`AsciiDirect`)**: For `RowFlags::ASCII_ONLY` rows (when ligatures are off),
//!   emits direct glyph draws (`col, byte, style_idx, fg`) + batched `BgSpan`s + batched
//!   `DecorationSpan`s in a **single pass** with **zero** `String`s, **zero** `Font` clones,
//!   and **zero** text shaping calls.
//! - **Tier 2 (`Shaped`)**: For CJK/emoji/icon/combining/non-ASCII rows, coalesces
//!   `RunStyleKey`s BEFORE cloning `Font`s, batches contiguous `WIDE_CHAR` CJK cells into one
//!   2-column-stride segment, and caches single PUA icons & combining/ZWJ graphemes in a
//!   dedicated `grapheme_lru` (cap 1024).

use crate::terminal_pane::font_plan::{ASCII_ATLAS_END, ASCII_ATLAS_START, ResolvedFontBundle};
use crate::terminal_pane::prompt_ticks::{CachedPromptTicks, ScrollbarPromptTick};
use crate::terminal_pane::vector_glyphs::{VectorPrimitive, is_vector_geometry_char};
use gpui_kit::{
    Hsla, SharedString, StrikethroughStyle, TextRun, UnderlineStyle, px, transparent_black,
};
use lru::LruCache;
use pawsh_core::{
    CellFlags, CompactCell, HighlightSpan, PackedColor, PromptMark, RowFlags, RowHighlighter,
    SearchMatchSnapshot, SelectionPoint, TerminalRow, TerminalSelection, TerminalSnapshot,
};
use pawsh_ui::{ResolvedTheme, rgb_to_hsla};
use rustc_hash::{FxBuildHasher, FxHasher};
use std::cell::{RefCell, RefMut};
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;
use std::sync::Arc;

/// Capacity of the per-pane scroll-resilient content-hash row cache.
pub const SHAPED_ROW_LRU_CAP: usize = 512;
/// Capacity of the per-pane single-grapheme cache for PUA icons and combining/ZWJ clusters.
pub const GRAPHEME_LRU_CAP: usize = 1024;

/// Cell flag bits that affect foreground/background color resolution.
const COLOR_FLAG_MASK: CellFlags = CellFlags::BOLD
    .union(CellFlags::DIM)
    .union(CellFlags::INVERSE)
    .union(CellFlags::HIDDEN);

/// Cell flag bits that represent underline or strikethrough decorations.
const DECORATION_FLAG_MASK: CellFlags = CellFlags::UNDERLINE
    .union(CellFlags::DOUBLE_UNDERLINE)
    .union(CellFlags::UNDERCURL)
    .union(CellFlags::STRIKEOUT);

/// Returns `true` if `ch` sits in Private Use Area / Nerd Font / Powerline icon ranges
/// so segment shaping positions icons precisely on their cell column without drift.
#[inline]
pub fn is_pua_or_icon_glyph(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD
    )
}

/// Computes the inclusive selected column range `(start_col, end_col)` for logical grid `line`
#[inline]
fn usize_to_u16_sat(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

#[inline]
fn viewport_row_to_logical_line(row: usize, display_offset: usize) -> i32 {
    if row >= display_offset {
        i32::try_from(row - display_offset).unwrap_or(i32::MAX)
    } else {
        let mag = i32::try_from(display_offset - row).unwrap_or(i32::MAX);
        -mag
    }
}

/// in **O(1)** time (negative lines sit in scrollback above the live screen).
#[inline]
pub fn selection_cols_for_line(
    selection: Option<TerminalSelection>,
    line: i32,
    cols: usize,
) -> Option<(u16, u16)> {
    let sel = selection?;
    if cols == 0 {
        return None;
    }
    let (start, end) = sel.ordered();
    if line < start.line || line > end.line {
        return None;
    }
    let max_col = cols - 1;
    if sel.block {
        let min_c = start.col.min(end.col);
        let max_c = start.col.max(end.col).min(max_col);
        if min_c > max_c {
            return None;
        }
        Some((usize_to_u16_sat(min_c), usize_to_u16_sat(max_c)))
    } else {
        let c0 = if line == start.line { start.col } else { 0 };
        let c1 = if line == end.line {
            end.col.min(max_col)
        } else {
            max_col
        };
        if c0 > c1 {
            return None;
        }
        Some((usize_to_u16_sat(c0), usize_to_u16_sat(c1)))
    }
}

/// Computes the inclusive selected column range `(start_col, end_col)` for visible `row`
/// in **O(1)** time, eliminating per-cell selection boundary checks across the grid.
#[inline]
pub fn selection_cols_for_row(
    selection: Option<TerminalSelection>,
    display_offset: usize,
    row: usize,
    cols: usize,
) -> Option<(u16, u16)> {
    selection_cols_for_line(
        selection,
        viewport_row_to_logical_line(row, display_offset),
        cols,
    )
}

/// Point-wise selection test retained for unit test clarity and compatibility.
#[inline]
pub fn is_cell_selected(
    selection: Option<TerminalSelection>,
    display_offset: usize,
    col: usize,
    row: usize,
) -> bool {
    let Some(sel) = selection else {
        return false;
    };
    let line = viewport_row_to_logical_line(row, display_offset);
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

/// Contiguous horizontal background span `[start_col, end_col)` sharing one resolved `Hsla`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BgSpan {
    pub start_col: u16,
    pub end_col: u16,
    pub color: Hsla,
}

/// Single direct printable-ASCII glyph painted by Tier 1 (`window.paint_glyph`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsciiGlyphDraw {
    pub col: u16,
    pub byte: u8,
    /// Style index in `0..4`: `(bold as u8) | ((italic as u8) << 1)`.
    pub style_idx: u8,
    pub fg: Hsla,
}

/// Kind of text decoration painted on Tier 1 rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecorationKind {
    Underline,
    DoubleUnderline,
    Undercurl,
    Strikeout,
}

/// Contiguous horizontal underline or strikethrough span `[start_col, end_col)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecorationSpan {
    pub start_col: u16,
    pub end_col: u16,
    pub kind: DecorationKind,
    pub color: Hsla,
}

/// Requested forced glyph stride for a Tier 2 shaped segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SegmentStride {
    /// Narrow 1-column cells (`force_width = Some(cell_width)`).
    Narrow,
    /// Contiguous wide 2-column CJK cells (`force_width = Some(cell_width * 2.0)`).
    Wide,
    /// Single icon / combining / ZWJ cluster anchored at `start_col` (`force_width = None`).
    Natural,
}

/// Single cell-aligned vector geometry glyph (Box Drawing, Block Elements, Shades, Braille,
/// or Powerline) painted directly via exact GPUI quads/paths without font shaping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorGlyphDraw {
    pub col: u16,
    pub ch: char,
    pub fg: Hsla,
    pub underline_kind: u8,
    pub underline_color: Hsla,
    pub strikeout: bool,
}

/// A pre-shaped Tier 2 segment anchored at `start_col` within its row.
#[derive(Clone, Debug)]
pub struct CachedShapedSegment<TLine> {
    pub start_col: u16,
    pub line: TLine,
}

/// Cached visual representation of a single terminal row (independent of viewport `origin_x`/`origin_y`!).
#[derive(Clone, Debug)]
pub enum CachedRowVisual<TLine> {
    /// Completely empty row with no visible text, backgrounds, or decorations.
    Blank,
    /// Tier 1 direct-painted ASCII row (`0` text shaping calls!).
    AsciiDirect {
        bg_spans: Box<[BgSpan]>,
        glyphs: Box<[AsciiGlyphDraw]>,
        decorations: Box<[DecorationSpan]>,
    },
    /// Tier 2 shaped row for non-ASCII, CJK wide, icon, combining, vector geometry, or ligature content.
    ///
    /// When `allow_tier1` is enabled and the row is not BiDi-reordered, printable ASCII cells on
    /// mixed rows (e.g. Neovim splits `│`, indent guides, git signs `▎`, Nerd Font icons, or CJK
    /// comments) are emitted directly into `ascii_glyphs` + `decorations` with ZERO text shaping!
    Shaped {
        bg_spans: Box<[BgSpan]>,
        ascii_glyphs: Box<[AsciiGlyphDraw]>,
        decorations: Box<[DecorationSpan]>,
        segments: Box<[CachedShapedSegment<TLine>]>,
        vector_glyphs: Box<[VectorGlyphDraw]>,
    },
}

/// Per-frame telemetry returned by [`TerminalCanvasCache::prepare_frame`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FramePrepStats {
    pub total_rows: usize,
    pub slot_hits: usize,
    pub lru_hits: usize,
    pub blank_skips: usize,
    pub tier1_builds: usize,
    pub tier2_builds: usize,
    pub bg_quads: usize,
    pub ascii_glyphs: usize,
    pub shape_calls: usize,
    pub grapheme_hits: usize,
    pub text_runs: usize,
    pub inline_images: usize,
}

/// Fast row slot key checked in O(1) before consulting the content-hash LRU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RowSlotKey {
    sel_range: Option<(u16, u16)>,
    theme_gen: u64,
    font_gen: u64,
    highlight_gen: u64,
    bold_as_bright: bool,
    allow_tier1: bool,
    minimum_contrast_bits: u32,
    experimental_bidi: bool,
}

/// Scroll-invariant content key enabling O(1) cache hits when lines scroll up/down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RowContentKey {
    content_hash: u64,
    last_visible_col: Option<u16>,
    row_flags: u8,
    cols: u16,
    sel_range: Option<(u16, u16)>,
    theme_gen: u64,
    font_gen: u64,
    highlight_gen: u64,
    bold_as_bright: bool,
    allow_tier1: bool,
    minimum_contrast_bits: u32,
    experimental_bidi: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GraphemeCacheKey {
    primary_char: char,
    zw_hash: u64,
    style_idx: u8,
    fg_bits: [u32; 4],
    underline_kind: u8,
    underline_color_bits: [u32; 4],
    strikeout: bool,
    font_gen: u64,
}

/// Whole-frame cache key enabling O(1) skip of the entire row loop when the immutable
/// snapshot row slice (`Arc::ptr_eq`) and all render parameters are unchanged.
struct LastFrameKey {
    rows: Arc<[Arc<TerminalRow>]>,
    row_count: usize,
    cols: u16,
    display_offset: usize,
    selection: Option<TerminalSelection>,
    theme_gen: u64,
    font_gen: u64,
    highlight_gen: u64,
    bold_as_bright: bool,
    allow_tier1: bool,
    minimum_contrast_bits: u32,
    experimental_bidi: bool,
}

impl LastFrameKey {
    #[inline]
    #[allow(
        clippy::too_many_arguments,
        reason = "fast-path frame cache key compares independent snapshot and rendering generation fields"
    )]
    fn matches(
        &self,
        snapshot: &TerminalSnapshot,
        row_count: usize,
        theme_gen: u64,
        font_gen: u64,
        highlight_gen: u64,
        bold_as_bright: bool,
        allow_tier1: bool,
        minimum_contrast_bits: u32,
        experimental_bidi: bool,
    ) -> bool {
        Arc::ptr_eq(&self.rows, &snapshot.rows)
            && self.row_count == row_count
            && self.cols == snapshot.size.cols
            && self.display_offset == snapshot.display_offset
            && self.selection == snapshot.selection
            && self.theme_gen == theme_gen
            && self.font_gen == font_gen
            && self.highlight_gen == highlight_gen
            && self.bold_as_bright == bold_as_bright
            && self.allow_tier1 == allow_tier1
            && self.minimum_contrast_bits == minimum_contrast_bits
            && self.experimental_bidi == experimental_bidi
    }
}

/// Cached deduplicated 2px scrollbar search tick Y offsets (relative to `track_top`).
struct CachedSearchTicks {
    snapshot: Arc<SearchMatchSnapshot>,
    total_lines: usize,
    oldest_abs: u64,
    track_h_bits: u32,
    offsets: Vec<f32>,
}

/// Cached shaped background watermark reused across frames until text/color/font/size changes.
struct CachedWatermark<TLine> {
    text: SharedString,
    color_bits: [u32; 4],
    font_gen: u64,
    wm_px_bits: u32,
    line: Arc<TLine>,
}

/// Pre-converted highlight style (`rgb_to_hsla` hoisted once per span instead of per cell).
#[derive(Clone, Copy, Debug)]
struct ResolvedHighlightStyle {
    fg: Option<Hsla>,
    bg: Option<Hsla>,
    bold: bool,
    italic: bool,
    underline: bool,
}

#[derive(Clone, Copy, Debug)]
struct ResolvedHighlightSpan {
    start_col: u16,
    end_col: u16,
    priority: u16,
    style: ResolvedHighlightStyle,
}

struct RowSlot<TLine> {
    row: Arc<TerminalRow>,
    key: RowSlotKey,
    visual: Arc<CachedRowVisual<TLine>>,
}

/// Coalesced style descriptor computed BEFORE constructing a GPUI `TextRun` or cloning `Font`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RunStyleKey {
    style_idx: u8,
    fg: Hsla,
    fg_bits: [u32; 4],
    underline_kind: u8,
    underline_color: Hsla,
    underline_color_bits: [u32; 4],
    strikeout: bool,
}

impl RunStyleKey {
    #[inline]
    fn matches(&self, other: &Self) -> bool {
        self.style_idx == other.style_idx
            && self.fg_bits == other.fg_bits
            && self.underline_kind == other.underline_kind
            && self.underline_color_bits == other.underline_color_bits
            && self.strikeout == other.strikeout
    }

    fn to_text_run(self, len: usize, fonts: &[gpui_kit::Font; 4]) -> TextRun {
        let underline = match self.underline_kind {
            0 => None,
            1 => Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(self.underline_color),
                wavy: false,
            }),
            2 => Some(UnderlineStyle {
                thickness: px(2.0),
                color: Some(self.underline_color),
                wavy: false,
            }),
            _ => Some(UnderlineStyle {
                thickness: px(1.5),
                color: Some(self.underline_color),
                wavy: true,
            }),
        };
        let strikethrough = self.strikeout.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(self.fg),
        });
        TextRun {
            len,
            font: fonts[(self.style_idx & 0x03) as usize].clone(),
            color: self.fg,
            background_color: None,
            underline,
            strikethrough,
        }
    }
}

#[inline]
fn hsla_bits(c: Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StyleMemoKey {
    fg: PackedColor,
    bg: PackedColor,
    color_flags: u16,
    selected: bool,
}

#[derive(Clone, Copy)]
struct LastCellStyle {
    key: StyleMemoKey,
    fg: Hsla,
    bg: Option<Hsla>,
}

#[inline]
fn hsla_to_rgb(c: Hsla) -> pawsh_core::RgbColor {
    let rgba = c.to_rgb();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "normalized sRGB channel in 0.0..=1.0 scaled and clamped to 0..=255"
    )]
    {
        pawsh_core::RgbColor::new(
            (rgba.r * 255.0).round().clamp(0.0, 255.0) as u8,
            (rgba.g * 255.0).round().clamp(0.0, 255.0) as u8,
            (rgba.b * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    }
}

#[inline]
fn apply_minimum_contrast_hsla(fg: Hsla, bg: Hsla, minimum_contrast: f32) -> Hsla {
    if minimum_contrast <= 1.001 || fg.a <= 0.001 {
        return fg;
    }
    let fg_rgb = hsla_to_rgb(fg);
    let bg_rgb = hsla_to_rgb(bg);
    let adjusted = pawsh_core::enforce_minimum_contrast(fg_rgb, bg_rgb, minimum_contrast);
    if adjusted == fg_rgb {
        fg
    } else {
        rgb_to_hsla(adjusted, fg.a)
    }
}

/// Applies minimum-contrast enforcement to inline highlight foreground/background pairs,
/// guaranteeing WCAG AAA (>= 7.0:1) across all High-Contrast themes (including custom
/// mid-luminance highlight backgrounds by snapping the background to a high-contrast surface).
#[inline]
fn enforce_highlight_contrast_hsla(
    fg: Hsla,
    maybe_bg: Option<Hsla>,
    theme: &ResolvedTheme,
    minimum_contrast: f32,
) -> (Hsla, Option<Hsla>) {
    let effective_min = if theme.palette.high_contrast {
        minimum_contrast.max(7.0)
    } else {
        minimum_contrast
    };
    if effective_min <= 1.001 || fg.a <= 0.001 {
        return (fg, maybe_bg);
    }
    let eff_bg = maybe_bg.unwrap_or(theme.term_bg);
    let safe_fg = apply_minimum_contrast_hsla(fg, eff_bg, effective_min);
    if theme.palette.high_contrast
        && maybe_bg.is_some()
        && pawsh_core::contrast_ratio(hsla_to_rgb(safe_fg), hsla_to_rgb(eff_bg)) < 7.0
    {
        let fallback_bg_rgb = if theme.palette.is_light {
            pawsh_core::RgbColor::BLACK
        } else {
            pawsh_core::RgbColor::WHITE
        };
        let fallback_bg = rgb_to_hsla(fallback_bg_rgb, eff_bg.a.max(0.95));
        let fallback_fg = apply_minimum_contrast_hsla(fg, fallback_bg, 7.0);
        return (fallback_fg, Some(fallback_bg));
    }
    (safe_fg, maybe_bg)
}

/// Resolves `(fg, maybe_bg)` for a `CompactCell` with single-entry last-cell memoization
/// and optional WCAG minimum-contrast enforcement.
#[inline]
fn resolve_compact_cell_colors(
    cell: CompactCell,
    selected: bool,
    theme: &ResolvedTheme,
    bold_as_bright: bool,
    minimum_contrast: f32,
    memo: &mut Option<LastCellStyle>,
) -> (Hsla, Option<Hsla>) {
    let key = StyleMemoKey {
        fg: cell.fg,
        bg: cell.bg,
        color_flags: (cell.flags & COLOR_FLAG_MASK).bits(),
        selected,
    };
    if let Some(prev) = *memo
        && prev.key == key
    {
        return (prev.fg, prev.bg);
    }

    let (mut fg, bg) = if selected {
        let fg = if cell.flags.contains(CellFlags::HIDDEN) {
            transparent_black()
        } else {
            theme.selection_fg
        };
        (fg, Some(theme.selection_bg))
    } else {
        let is_bold = cell.flags.contains(CellFlags::BOLD);
        let is_dim = cell.flags.contains(CellFlags::DIM);
        let is_inverse = cell.flags.contains(CellFlags::INVERSE);
        let has_explicit_bg = !cell.bg.is_default_bg();

        let (fg, bg) = if is_inverse {
            let inv_fg = if has_explicit_bg {
                theme.resolve_packed_color(cell.bg, false, false, false)
            } else {
                theme.cursor_text
            };
            let inv_bg = theme.resolve_packed_color(cell.fg, true, is_bold, bold_as_bright);
            (inv_fg, Some(inv_bg))
        } else {
            let raw_fg =
                theme.resolve_packed_color_with_dim(cell.fg, true, is_bold, bold_as_bright, is_dim);
            let maybe_bg =
                has_explicit_bg.then(|| theme.resolve_packed_color(cell.bg, false, false, false));
            (raw_fg, maybe_bg)
        };

        let final_fg = if cell.flags.contains(CellFlags::HIDDEN) {
            transparent_black()
        } else {
            fg
        };
        (final_fg, bg)
    };

    if minimum_contrast > 1.001 && !cell.flags.contains(CellFlags::HIDDEN) {
        let effective_bg = bg.unwrap_or(theme.term_bg);
        fg = apply_minimum_contrast_hsla(fg, effective_bg, minimum_contrast);
    }

    *memo = Some(LastCellStyle { key, fg, bg });
    (fg, bg)
}

#[inline]
fn resolve_run_style_key(
    cell: CompactCell,
    row: &TerminalRow,
    fg: Hsla,
    theme: &ResolvedTheme,
    hl: Option<ResolvedHighlightStyle>,
) -> RunStyleKey {
    let bold = cell.flags.contains(CellFlags::BOLD) || hl.is_some_and(|s| s.bold);
    let italic = cell.flags.contains(CellFlags::ITALIC) || hl.is_some_and(|s| s.italic);
    let style_idx = ResolvedFontBundle::style_index(bold, italic);
    let underline_kind = if cell.flags.contains(CellFlags::UNDERCURL) {
        3
    } else if cell.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
        2
    } else {
        u8::from(cell.flags.contains(CellFlags::UNDERLINE) || hl.is_some_and(|s| s.underline))
    };
    let underline_color = if underline_kind != 0
        && cell.flags.contains(CellFlags::HAS_UNDERLINE_COLOR)
        && hl.is_none_or(|s| s.fg.is_none())
    {
        row.extra(cell.extra_idx)
            .and_then(|e| e.underline_color)
            .map_or(fg, |u| theme.resolve_cell_color(u, true, false, false))
    } else {
        fg
    };
    let strikeout = cell.flags.contains(CellFlags::STRIKEOUT);
    RunStyleKey {
        style_idx,
        fg,
        fg_bits: hsla_bits(fg),
        underline_kind,
        underline_color,
        underline_color_bits: hsla_bits(underline_color),
        strikeout,
    }
}

/// Resolves the active [`ResolvedHighlightStyle`] covering `col` from a sorted slice of
/// [`ResolvedHighlightSpan`]s using a monotonically advancing cursor (`O(1)` amortized for
/// disjoint spans, zero allocations, and zero per-cell RGB→HSLA conversions).
#[inline]
fn highlight_style_at(
    spans: &[ResolvedHighlightSpan],
    cursor: &mut usize,
    col: u16,
) -> Option<ResolvedHighlightStyle> {
    while *cursor < spans.len() && spans[*cursor].end_col <= col {
        *cursor += 1;
    }
    let first = spans.get(*cursor)?;
    if col < first.start_col {
        return None;
    }
    let mut best_prio = first.priority;
    let mut best_style = first.style;
    let mut probe = *cursor + 1;
    while probe < spans.len() && spans[probe].start_col <= col {
        let candidate = spans[probe];
        if col < candidate.end_col && candidate.priority < best_prio {
            best_prio = candidate.priority;
            best_style = candidate.style;
        }
        probe += 1;
    }
    Some(best_style)
}

#[inline]
fn hash_str_fx(s: &str) -> u64 {
    let mut hasher = FxHasher::default();
    s.hash(&mut hasher);
    hasher.finish()
}

/// Abstract Tier 2 text shaper implemented by GPUI's live `WindowTextSystem` and by
/// headless Criterion benchmarks (measuring real shaping calls & run counts).
pub trait RowTextShaper<TLine> {
    fn shape_segment(&mut self, text: &str, runs: &[TextRun], stride: SegmentStride) -> TLine;
}

/// Per-pane two-tier row render cache and reusable scratch buffers.
pub struct TerminalCanvasCache<TLine> {
    row_slots: Vec<Option<RowSlot<TLine>>>,
    shaped_row_lru: LruCache<RowContentKey, Arc<CachedRowVisual<TLine>>, FxBuildHasher>,
    grapheme_lru: LruCache<GraphemeCacheKey, TLine, FxBuildHasher>,
    blank_row: Arc<CachedRowVisual<TLine>>,
    last_frame: Option<(LastFrameKey, FramePrepStats)>,
    last_font_gen: u64,
    last_theme_gen: u64,
    last_highlight_gen: u64,
    minimum_contrast: f32,
    experimental_bidi: bool,

    // Reusable per-frame / per-row scratch buffers (zero steady-state churn).
    frame_rows: Vec<Arc<CachedRowVisual<TLine>>>,
    scratch_bg: Vec<BgSpan>,
    scratch_glyphs: Vec<AsciiGlyphDraw>,
    scratch_decs: Vec<DecorationSpan>,
    scratch_segments: Vec<CachedShapedSegment<TLine>>,
    scratch_vector_glyphs: Vec<VectorGlyphDraw>,
    scratch_text: String,
    scratch_run_plans: Vec<(RunStyleKey, usize)>,
    scratch_text_runs: Vec<TextRun>,
    scratch_hl_text: String,
    scratch_hl_col_map: Vec<u16>,
    scratch_hl_spans: Vec<HighlightSpan>,
    scratch_resolved_hl: Vec<ResolvedHighlightSpan>,
    vector_scratch: RefCell<Vec<VectorPrimitive>>,
    cached_search_ticks: Option<CachedSearchTicks>,
    cached_prompt_ticks: CachedPromptTicks,
    cached_watermark: Option<CachedWatermark<TLine>>,
}

impl<TLine: Clone> Default for TerminalCanvasCache<TLine> {
    fn default() -> Self {
        Self::new()
    }
}

impl<TLine: Clone> TerminalCanvasCache<TLine> {
    pub fn new() -> Self {
        Self {
            row_slots: Vec::with_capacity(64),
            shaped_row_lru: LruCache::with_hasher(
                const {
                    NonZeroUsize::new(SHAPED_ROW_LRU_CAP)
                        .expect("SHAPED_ROW_LRU_CAP must be non-zero")
                },
                FxBuildHasher,
            ),
            grapheme_lru: LruCache::with_hasher(
                const { NonZeroUsize::new(GRAPHEME_LRU_CAP).expect("GRAPHEME_LRU_CAP must be non-zero") },
                FxBuildHasher,
            ),
            blank_row: Arc::new(CachedRowVisual::Blank),
            last_frame: None,
            last_font_gen: 0,
            last_theme_gen: 0,
            last_highlight_gen: 0,
            minimum_contrast: pawsh_core::MINIMUM_CONTRAST_DISABLED,
            experimental_bidi: false,
            frame_rows: Vec::with_capacity(64),
            scratch_bg: Vec::with_capacity(16),
            scratch_glyphs: Vec::with_capacity(200),
            scratch_decs: Vec::with_capacity(8),
            scratch_segments: Vec::with_capacity(16),
            scratch_vector_glyphs: Vec::with_capacity(32),
            scratch_text: String::with_capacity(256),
            scratch_run_plans: Vec::with_capacity(16),
            scratch_text_runs: Vec::with_capacity(16),
            scratch_hl_text: String::with_capacity(256),
            scratch_hl_col_map: Vec::with_capacity(256),
            scratch_hl_spans: Vec::with_capacity(16),
            scratch_resolved_hl: Vec::with_capacity(16),
            vector_scratch: RefCell::new(Vec::new()),
            cached_search_ticks: None,
            cached_prompt_ticks: CachedPromptTicks::new(),
            cached_watermark: None,
        }
    }

    /// Configures WCAG minimum foreground/background contrast enforcement (`1.0` = disabled).
    #[inline]
    pub fn set_minimum_contrast(&mut self, minimum_contrast: f32) {
        self.minimum_contrast = if minimum_contrast.is_finite() {
            minimum_contrast.clamp(
                pawsh_core::MINIMUM_CONTRAST_DISABLED,
                pawsh_core::MINIMUM_CONTRAST_MAX,
            )
        } else {
            pawsh_core::MINIMUM_CONTRAST_DISABLED
        };
    }

    /// Configures opt-in experimental per-row UAX #9 visual Bidi/RTL reordering.
    #[inline]
    pub fn set_experimental_bidi(&mut self, enabled: bool) {
        self.experimental_bidi = enabled;
    }

    /// Clears all cached row visuals (e.g. when a pane binds to a brand-new session).
    pub fn clear(&mut self) {
        self.row_slots.clear();
        self.shaped_row_lru.clear();
        self.grapheme_lru.clear();
        self.last_frame = None;
        self.cached_search_ticks = None;
        self.cached_prompt_ticks.clear();
        self.cached_watermark = None;
    }

    /// Returns the prepared row visuals for the most recent [`Self::prepare_frame`] call.
    #[inline]
    pub fn prepared_rows(&self) -> &[Arc<CachedRowVisual<TLine>>] {
        &self.frame_rows
    }

    /// Borrows the per-pane reusable vector-glyph primitive scratch buffer during `paint`.
    #[inline]
    pub(crate) fn borrow_vector_scratch(&self) -> RefMut<'_, Vec<VectorPrimitive>> {
        self.vector_scratch.borrow_mut()
    }

    /// Ensures cached deduplicated 2px scrollbar search tick Y offsets (relative to `track_top`)
    /// are up-to-date for `(search, total_lines, oldest_abs, track_h)`, avoiding per-frame O(N)
    /// scans over up to 100k search matches.
    pub(crate) fn ensure_search_tick_offsets(
        &mut self,
        search: &Arc<SearchMatchSnapshot>,
        total_lines: usize,
        oldest_abs: u64,
        track_h: f32,
    ) -> &[f32] {
        let track_h_bits = track_h.to_bits();
        let hit = self.cached_search_ticks.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.snapshot, search)
                && c.total_lines == total_lines
                && c.oldest_abs == oldest_abs
                && c.track_h_bits == track_h_bits
        });
        if !hit {
            let mut offsets = self
                .cached_search_ticks
                .take()
                .map_or_else(Vec::new, |mut prev| {
                    prev.offsets.clear();
                    prev.offsets
                });
            if total_lines > 0 && !search.matches.is_empty() {
                let denom = total_lines as f32;
                let span_h = (track_h - 2.0).max(0.0);
                let mut last_bucket: i32 = i32::MIN;
                for m in &*search.matches {
                    let end_line = m.effective_end_abs_line();
                    for line in m.abs_line..=end_line {
                        let rel = line.saturating_sub(oldest_abs) as f32;
                        let frac = (rel / denom).clamp(0.0, 1.0);
                        let rel_y = frac * span_h;
                        let bucket_f = (rel_y * 0.5).floor();
                        let bucket = if bucket_f.is_finite() {
                            let clamped = f64::from(bucket_f).clamp(0.0, f64::from(i32::MAX));
                            #[expect(
                                clippy::cast_possible_truncation,
                                reason = "scrollbar search-tick vertical bucket index is finite and clamped into i32 bounds via exact f64 bounds"
                            )]
                            {
                                clamped as i32
                            }
                        } else {
                            i32::MAX
                        };
                        if bucket == last_bucket {
                            continue;
                        }
                        last_bucket = bucket;
                        offsets.push(rel_y);
                    }
                }
            }
            self.cached_search_ticks = Some(CachedSearchTicks {
                snapshot: Arc::clone(search),
                total_lines,
                oldest_abs,
                track_h_bits,
                offsets,
            });
        }
        self.cached_search_ticks
            .as_ref()
            .map_or(&[], |c| c.offsets.as_slice())
    }

    #[inline]
    pub(crate) fn clear_search_ticks(&mut self) {
        self.cached_search_ticks = None;
    }

    #[inline]
    pub(crate) fn cached_search_tick_offsets(&self) -> &[f32] {
        self.cached_search_ticks
            .as_ref()
            .map_or(&[], |c| c.offsets.as_slice())
    }

    /// Ensures cached deduplicated 2px scrollbar OSC 133 prompt tick offsets are up-to-date.
    pub(crate) fn ensure_prompt_ticks(
        &mut self,
        marks: &Arc<[PromptMark]>,
        total_lines: usize,
        oldest_abs: u64,
        track_h: f32,
        tick_h: f32,
    ) -> &[ScrollbarPromptTick] {
        self.cached_prompt_ticks
            .ensure_ticks(marks, total_lines, oldest_abs, track_h, tick_h)
    }

    #[inline]
    pub(crate) fn clear_prompt_ticks(&mut self) {
        self.cached_prompt_ticks.clear();
    }

    #[inline]
    pub(crate) fn cached_prompt_ticks(&self) -> &[ScrollbarPromptTick] {
        self.cached_prompt_ticks.ticks()
    }

    /// Returns a cached shaped watermark line keyed by `(text, color, font_gen, wm_px)`,
    /// invoking `build` only when watermark content, color, font, or scaled pixel size changes.
    pub(crate) fn get_or_build_watermark(
        &mut self,
        text: &SharedString,
        color: Hsla,
        font_gen: u64,
        wm_px: f32,
        build: impl FnOnce() -> TLine,
    ) -> Arc<TLine> {
        let color_bits = hsla_bits(color);
        let wm_px_bits = wm_px.to_bits();
        if let Some(cached) = &self.cached_watermark
            && cached.font_gen == font_gen
            && cached.wm_px_bits == wm_px_bits
            && cached.color_bits == color_bits
            && cached.text == *text
        {
            return Arc::clone(&cached.line);
        }
        let line = Arc::new(build());
        self.cached_watermark = Some(CachedWatermark {
            text: text.clone(),
            color_bits,
            font_gen,
            wm_px_bits,
            line: Arc::clone(&line),
        });
        line
    }

    #[inline]
    pub(crate) fn clear_watermark(&mut self) {
        self.cached_watermark = None;
    }

    /// Prepares all visible rows (`0..visible_rows`) of `snapshot` using the two-tier
    /// cache and returns detailed frame statistics.
    ///
    /// When `highlighter` is `Some` and enabled, rules are evaluated ONLY on dirty/uncached
    /// rows using reusable scratch buffers (`0` matcher calls & `0` allocs on slot/LRU hits).
    #[allow(
        clippy::too_many_arguments,
        reason = "frame prep entry point threads snapshot, theme, fonts, highlighter, and generic shaper"
    )]
    pub fn prepare_frame<S: RowTextShaper<TLine>>(
        &mut self,
        snapshot: &TerminalSnapshot,
        visible_rows: usize,
        theme: &ResolvedTheme,
        fonts: &[gpui_kit::Font; 4],
        font_gen: u64,
        bold_as_bright: bool,
        allow_tier1: bool,
        highlighter: Option<&dyn RowHighlighter>,
        shaper: &mut S,
    ) -> FramePrepStats {
        let active_highlighter = highlighter.filter(|h| h.is_enabled());
        let highlight_gen = active_highlighter.map_or(0, |h| h.revision().max(1));
        let row_count = visible_rows.min(snapshot.rows.len());

        // 0. O(1) whole-frame hit: skip row loop and all Arc refcount churn on unchanged frames
        // (e.g. cursor blink ticks, mouse hovers, overlay animations, chrome opacity drags).
        let term_theme_gen = theme.terminal_theme_gen;
        let minimum_contrast_bits = self.minimum_contrast.to_bits();
        let experimental_bidi = self.experimental_bidi;
        if let Some((prev_key, prev_stats)) = &self.last_frame
            && prev_key.matches(
                snapshot,
                row_count,
                term_theme_gen,
                font_gen,
                highlight_gen,
                bold_as_bright,
                allow_tier1,
                minimum_contrast_bits,
                experimental_bidi,
            )
            && self.frame_rows.len() == row_count
        {
            return *prev_stats;
        }

        if self.last_font_gen != font_gen {
            self.grapheme_lru.clear();
            self.shaped_row_lru.clear();
            self.row_slots.clear();
            self.cached_watermark = None;
            self.last_frame = None;
            self.last_font_gen = font_gen;
        }
        if self.last_theme_gen != term_theme_gen {
            self.shaped_row_lru.clear();
            self.row_slots.clear();
            self.last_frame = None;
            self.last_theme_gen = term_theme_gen;
        }
        if self.last_highlight_gen != highlight_gen {
            self.shaped_row_lru.clear();
            self.row_slots.clear();
            self.last_frame = None;
            self.last_highlight_gen = highlight_gen;
        }

        if self.row_slots.len() < row_count {
            self.row_slots.resize_with(row_count, || None);
        } else if self.row_slots.len() > row_count {
            self.row_slots.truncate(row_count);
        }
        if self.frame_rows.capacity() < row_count {
            self.frame_rows.reserve(row_count - self.frame_rows.len());
        }

        let cols = snapshot.size.cols as usize;
        let selection = snapshot.selection;
        let display_offset = snapshot.display_offset;

        let mut stats = FramePrepStats {
            total_rows: row_count,
            ..FramePrepStats::default()
        };

        for row_idx in 0..row_count {
            let row = &snapshot.rows[row_idx];
            let sel_range = selection_cols_for_row(selection, display_offset, row_idx, cols);

            // 1. O(1) blank-row early out (zero allocs, zero scans, zero highlighter calls).
            if row.last_visible_col.is_none()
                && !row.row_flags.contains(RowFlags::HAS_EXPLICIT_BG)
                && sel_range.is_none()
            {
                if self.row_slots[row_idx].is_some() {
                    self.row_slots[row_idx] = None;
                }
                stats.blank_skips += 1;
                set_frame_row_ref(&mut self.frame_rows, row_idx, &self.blank_row);
                continue;
            }

            let slot_key = RowSlotKey {
                sel_range,
                theme_gen: term_theme_gen,
                font_gen,
                highlight_gen,
                bold_as_bright,
                allow_tier1,
                minimum_contrast_bits,
                experimental_bidi,
            };

            // 2. Per-row immutable identity slot hit (0 allocs, 0 scans, 0 shaping, 0 Arc churn when in-place).
            if let Some(slot) = &self.row_slots[row_idx]
                && Arc::ptr_eq(&slot.row, row)
                && slot.key == slot_key
            {
                stats.slot_hits += 1;
                accumulate_cached_counts(&slot.visual, &mut stats);
                set_frame_row_ref(&mut self.frame_rows, row_idx, &slot.visual);
                continue;
            }

            // 3. Scroll-resilient content-hash LRU hit (0 allocs, 0 scans, 0 shaping, 0 highlight calls).
            let content_key = RowContentKey {
                content_hash: row.content_hash,
                last_visible_col: row.last_visible_col,
                row_flags: row.row_flags.bits(),
                cols: usize_to_u16_sat(row.cells.len()),
                sel_range,
                theme_gen: term_theme_gen,
                font_gen,
                highlight_gen,
                bold_as_bright,
                allow_tier1,
                minimum_contrast_bits,
                experimental_bidi,
            };

            if let Some(cached) = self.shaped_row_lru.get(&content_key).cloned() {
                stats.lru_hits += 1;
                accumulate_cached_counts(&cached, &mut stats);
                self.row_slots[row_idx] = Some(RowSlot {
                    row: Arc::clone(row),
                    key: slot_key,
                    visual: Arc::clone(&cached),
                });
                set_frame_row_owned(&mut self.frame_rows, row_idx, cached);
                continue;
            }

            // 4. Cache miss: prepare single-pass Tier 1 (AsciiDirect) or Tier 2 (Shaped).
            let visual = if allow_tier1 && row.row_flags.contains(RowFlags::ASCII_ONLY) {
                stats.tier1_builds += 1;
                Arc::new(self.build_tier1_ascii_row(
                    row,
                    sel_range,
                    theme,
                    bold_as_bright,
                    active_highlighter,
                ))
            } else {
                stats.tier2_builds += 1;
                Arc::new(self.build_tier2_shaped_row(
                    row,
                    sel_range,
                    theme,
                    fonts,
                    font_gen,
                    bold_as_bright,
                    allow_tier1,
                    active_highlighter,
                    shaper,
                    &mut stats,
                ))
            };

            accumulate_cached_counts(&visual, &mut stats);
            self.shaped_row_lru.put(content_key, Arc::clone(&visual));
            self.row_slots[row_idx] = Some(RowSlot {
                row: Arc::clone(row),
                key: slot_key,
                visual: Arc::clone(&visual),
            });
            set_frame_row_owned(&mut self.frame_rows, row_idx, visual);
        }

        self.frame_rows.truncate(row_count);

        let steady_stats = FramePrepStats {
            total_rows: row_count,
            slot_hits: row_count.saturating_sub(stats.blank_skips),
            lru_hits: 0,
            blank_skips: stats.blank_skips,
            tier1_builds: 0,
            tier2_builds: 0,
            bg_quads: stats.bg_quads,
            ascii_glyphs: stats.ascii_glyphs,
            shape_calls: 0,
            grapheme_hits: 0,
            text_runs: 0,
            inline_images: 0,
        };
        self.last_frame = Some((
            LastFrameKey {
                rows: Arc::clone(&snapshot.rows),
                row_count,
                cols: snapshot.size.cols,
                display_offset,
                selection,
                theme_gen: term_theme_gen,
                font_gen,
                highlight_gen,
                bold_as_bright,
                allow_tier1,
                minimum_contrast_bits,
                experimental_bidi,
            },
            steady_stats,
        ));

        stats
    }

    /// Prepares a single overscan scrollback row sitting immediately above `rows[0]`
    /// (`line = -(display_offset as i32) - 1`), sharing `self.shaped_row_lru` so when
    /// it crosses into `rows[0]` on the next whole-line boundary it hits the LRU in O(1).
    #[allow(
        clippy::too_many_arguments,
        reason = "overscan row prep threads snapshot, theme, fonts, highlighter, and generic shaper"
    )]
    pub fn prepare_overscan_row<S: RowTextShaper<TLine>>(
        &mut self,
        row: &TerminalRow,
        snapshot: &TerminalSnapshot,
        theme: &ResolvedTheme,
        fonts: &[gpui_kit::Font; 4],
        font_gen: u64,
        bold_as_bright: bool,
        allow_tier1: bool,
        highlighter: Option<&dyn RowHighlighter>,
        shaper: &mut S,
    ) -> Arc<CachedRowVisual<TLine>> {
        let active_highlighter = highlighter.filter(|h| h.is_enabled());
        let highlight_gen = active_highlighter.map_or(0, |h| h.revision().max(1));
        let cols = snapshot.size.cols as usize;
        let overscan_line =
            viewport_row_to_logical_line(0, snapshot.display_offset).saturating_sub(1);
        let sel_range = selection_cols_for_line(snapshot.selection, overscan_line, cols);

        if row.last_visible_col.is_none()
            && !row.row_flags.contains(RowFlags::HAS_EXPLICIT_BG)
            && sel_range.is_none()
        {
            return Arc::clone(&self.blank_row);
        }

        let content_key = RowContentKey {
            content_hash: row.content_hash,
            last_visible_col: row.last_visible_col,
            row_flags: row.row_flags.bits(),
            cols: usize_to_u16_sat(row.cells.len()),
            sel_range,
            theme_gen: theme.terminal_theme_gen,
            font_gen,
            highlight_gen,
            bold_as_bright,
            allow_tier1,
            minimum_contrast_bits: self.minimum_contrast.to_bits(),
            experimental_bidi: self.experimental_bidi,
        };

        if let Some(cached) = self.shaped_row_lru.get(&content_key).cloned() {
            return cached;
        }

        let mut stats = FramePrepStats::default();
        let visual = if allow_tier1 && row.row_flags.contains(RowFlags::ASCII_ONLY) {
            Arc::new(self.build_tier1_ascii_row(
                row,
                sel_range,
                theme,
                bold_as_bright,
                active_highlighter,
            ))
        } else {
            Arc::new(self.build_tier2_shaped_row(
                row,
                sel_range,
                theme,
                fonts,
                font_gen,
                bold_as_bright,
                allow_tier1,
                active_highlighter,
                shaper,
                &mut stats,
            ))
        };
        self.shaped_row_lru.put(content_key, Arc::clone(&visual));
        visual
    }

    /// Converts sorted `scratch_hl_spans` into `scratch_resolved_hl`, hoisting `rgb_to_hsla`
    /// once per highlight span instead of per cell.
    fn resolve_highlight_spans(&mut self) {
        self.scratch_resolved_hl.clear();
        for span in &self.scratch_hl_spans {
            self.scratch_resolved_hl.push(ResolvedHighlightSpan {
                start_col: span.start_col,
                end_col: span.end_col,
                priority: span.priority,
                style: ResolvedHighlightStyle {
                    fg: span.style.fg.map(|rgb| rgb_to_hsla(rgb, 1.0)),
                    bg: span.style.bg.map(|rgb| rgb_to_hsla(rgb, 1.0)),
                    bold: span.style.bold,
                    italic: span.style.italic,
                    underline: span.style.underline,
                },
            });
        }
    }

    /// Evaluates `highlighter` into `self.scratch_resolved_hl` for an ASCII Tier 1 row using
    /// `self.scratch_hl_text` (1 byte == 1 column; zero heap allocations after warmup).
    fn compute_tier1_highlights(
        &mut self,
        cells: &[CompactCell],
        last_vis: Option<usize>,
        highlighter: Option<&dyn RowHighlighter>,
    ) {
        self.scratch_hl_spans.clear();
        self.scratch_resolved_hl.clear();
        let (Some(hl), Some(lv)) = (highlighter, last_vis) else {
            return;
        };
        let end = (lv + 1).min(cells.len());
        if end == 0 {
            return;
        }
        self.scratch_hl_text.clear();
        for cell in &cells[..end] {
            let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
                ' '
            } else {
                cell.ch
            };
            self.scratch_hl_text.push(ch);
        }
        hl.highlight_row(&self.scratch_hl_text, None, &mut self.scratch_hl_spans);
        if self.scratch_hl_spans.len() > 1
            && !self
                .scratch_hl_spans
                .is_sorted_by_key(|s| (s.start_col, s.priority))
        {
            self.scratch_hl_spans
                .sort_unstable_by_key(|s| (s.start_col, s.priority));
        }
        self.resolve_highlight_spans();
    }

    /// Evaluates `highlighter` into `self.scratch_resolved_hl` for a UTF-8 / wide Tier 2 row,
    /// filling `self.scratch_hl_text` and `self.scratch_hl_col_map` in a single pass.
    fn compute_tier2_highlights(
        &mut self,
        cells: &[CompactCell],
        last_vis: Option<usize>,
        highlighter: Option<&dyn RowHighlighter>,
    ) {
        self.scratch_hl_spans.clear();
        self.scratch_resolved_hl.clear();
        let (Some(hl), Some(lv)) = (highlighter, last_vis) else {
            return;
        };
        let end = (lv + 1).min(cells.len());
        if end == 0 {
            return;
        }
        self.scratch_hl_text.clear();
        self.scratch_hl_col_map.clear();
        for (col, cell) in cells[..end].iter().enumerate() {
            if cell
                .flags
                .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
                ' '
            } else {
                cell.ch
            };
            let before = self.scratch_hl_text.len();
            self.scratch_hl_text.push(ch);
            let added = self.scratch_hl_text.len() - before;
            let col_u16 = usize_to_u16_sat(col);
            for _ in 0..added {
                self.scratch_hl_col_map.push(col_u16);
            }
        }
        self.scratch_hl_col_map.push(usize_to_u16_sat(end));

        hl.highlight_row(
            &self.scratch_hl_text,
            Some(&self.scratch_hl_col_map),
            &mut self.scratch_hl_spans,
        );
        if self.scratch_hl_spans.len() > 1
            && !self
                .scratch_hl_spans
                .is_sorted_by_key(|s| (s.start_col, s.priority))
        {
            self.scratch_hl_spans
                .sort_unstable_by_key(|s| (s.start_col, s.priority));
        }
        self.resolve_highlight_spans();
    }

    /// Single-pass Tier 1 ASCII direct row builder: ZERO `String`s, ZERO `Font` clones,
    /// ZERO `TextRun`s, ZERO `shape_line` calls!
    fn build_tier1_ascii_row(
        &mut self,
        row: &TerminalRow,
        sel_range: Option<(u16, u16)>,
        theme: &ResolvedTheme,
        bold_as_bright: bool,
        highlighter: Option<&dyn RowHighlighter>,
    ) -> CachedRowVisual<TLine> {
        self.scratch_bg.clear();
        self.scratch_glyphs.clear();
        self.scratch_decs.clear();

        let cells = &row.cells;
        let has_explicit_bg = row.row_flags.contains(RowFlags::HAS_EXPLICIT_BG);
        let has_decorations = row.row_flags.contains(RowFlags::HAS_DECORATIONS);
        let last_vis = row.last_visible_col.map(|c| c as usize);

        self.compute_tier1_highlights(cells, last_vis, highlighter);
        let has_hl = !self.scratch_resolved_hl.is_empty();
        let hl_has_bg = has_hl
            && self
                .scratch_resolved_hl
                .iter()
                .any(|s| s.style.bg.is_some());
        let hl_has_ul = has_hl && self.scratch_resolved_hl.iter().any(|s| s.style.underline);
        let track_bg = has_explicit_bg || hl_has_bg;
        let track_decs = has_decorations || hl_has_ul;

        // Fast selection-only background emission when row has no explicit or highlight backgrounds.
        if !track_bg && let Some((s, e)) = sel_range {
            self.scratch_bg.push(BgSpan {
                start_col: s,
                end_col: e + 1,
                color: theme.selection_bg,
            });
        }

        let mut scan_limit = if has_explicit_bg {
            cells.len()
        } else {
            last_vis.map_or(0, |c| (c + 1).min(cells.len()))
        };
        if hl_has_bg && let Some((_, e)) = sel_range {
            scan_limit = scan_limit.max((e as usize + 1).min(cells.len()));
        }

        let mut active_bg: Option<BgSpan> = None;
        let mut active_ul: Option<DecorationSpan> = None;
        let mut active_strike: Option<DecorationSpan> = None;
        let mut style_memo: Option<LastCellStyle> = None;
        let mut hl_cursor = 0usize;
        let minimum_contrast = self.minimum_contrast;

        for (col, &cell) in cells.iter().take(scan_limit).enumerate() {
            let col_u16 = usize_to_u16_sat(col);
            let selected = sel_range.is_some_and(|(s, e)| col_u16 >= s && col_u16 <= e);
            let (mut fg, mut maybe_bg) = resolve_compact_cell_colors(
                cell,
                selected,
                theme,
                bold_as_bright,
                minimum_contrast,
                &mut style_memo,
            );

            let hl_style = if has_hl && !selected {
                highlight_style_at(&self.scratch_resolved_hl, &mut hl_cursor, col_u16)
            } else {
                None
            };
            if let Some(hl) = hl_style {
                if let Some(hsla) = hl.fg
                    && !cell.flags.contains(CellFlags::HIDDEN)
                {
                    fg = hsla;
                }
                if let Some(hsla) = hl.bg {
                    maybe_bg = Some(hsla);
                }
                if !cell.flags.contains(CellFlags::HIDDEN) {
                    let (safe_fg, safe_bg) =
                        enforce_highlight_contrast_hsla(fg, maybe_bg, theme, minimum_contrast);
                    fg = safe_fg;
                    maybe_bg = safe_bg;
                }
            }

            if track_bg {
                push_bg_cell(&mut self.scratch_bg, &mut active_bg, col_u16, maybe_bg);
            }

            if last_vis.is_some_and(|lv| col <= lv) {
                let code = cell.ch as u32;
                if code > u32::from(ASCII_ATLAS_START)
                    && code <= u32::from(ASCII_ATLAS_END)
                    && !cell.flags.contains(CellFlags::HIDDEN)
                    && let Ok(byte) = u8::try_from(code)
                {
                    let bold =
                        cell.flags.contains(CellFlags::BOLD) || hl_style.is_some_and(|s| s.bold);
                    let italic = cell.flags.contains(CellFlags::ITALIC)
                        || hl_style.is_some_and(|s| s.italic);
                    let style_idx = ResolvedFontBundle::style_index(bold, italic);
                    self.scratch_glyphs.push(AsciiGlyphDraw {
                        col: col_u16,
                        byte,
                        style_idx,
                        fg,
                    });
                }

                if track_decs {
                    let ul_kind = if cell.flags.contains(CellFlags::UNDERCURL) {
                        Some(DecorationKind::Undercurl)
                    } else if cell.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
                        Some(DecorationKind::DoubleUnderline)
                    } else if cell.flags.contains(CellFlags::UNDERLINE)
                        || hl_style.is_some_and(|s| s.underline)
                    {
                        Some(DecorationKind::Underline)
                    } else {
                        None
                    };
                    let ul_entry = ul_kind.map(|kind| {
                        let color = if cell.flags.contains(CellFlags::HAS_UNDERLINE_COLOR)
                            && hl_style.is_none_or(|s| s.fg.is_none())
                        {
                            row.extra(cell.extra_idx)
                                .and_then(|e| e.underline_color)
                                .map_or(fg, |u| theme.resolve_cell_color(u, true, false, false))
                        } else {
                            fg
                        };
                        (kind, color)
                    });
                    push_decoration_cell(&mut self.scratch_decs, &mut active_ul, col_u16, ul_entry);

                    let strike_entry = cell
                        .flags
                        .contains(CellFlags::STRIKEOUT)
                        .then_some((DecorationKind::Strikeout, fg));
                    push_decoration_cell(
                        &mut self.scratch_decs,
                        &mut active_strike,
                        col_u16,
                        strike_entry,
                    );
                }
            }
        }

        if let Some(span) = active_bg {
            self.scratch_bg.push(span);
        }
        if let Some(dec) = active_ul {
            self.scratch_decs.push(dec);
        }
        if let Some(dec) = active_strike {
            self.scratch_decs.push(dec);
        }

        if self.scratch_bg.is_empty()
            && self.scratch_glyphs.is_empty()
            && self.scratch_decs.is_empty()
        {
            return CachedRowVisual::Blank;
        }

        CachedRowVisual::AsciiDirect {
            bg_spans: self.scratch_bg.as_slice().into(),
            glyphs: self.scratch_glyphs.as_slice().into(),
            decorations: self.scratch_decs.as_slice().into(),
        }
    }

    /// Single-pass Tier 2 row builder for CJK, emoji, Nerd Font icons, combining clusters,
    /// non-ASCII UTF-8, or ligature-enabled rows.
    ///
    /// - When `allow_tier1 && !bidi_reordered`, emits printable ASCII cells directly into
    ///   `ascii_glyphs` + `decorations` with ZERO shaping calls (eliminating DirectWrite/CoreText
    ///   shaping overhead on Neovim rows containing box-drawing splits `│`, indent guides, git
    ///   signs `▎`, icons, or CJK comments!).
    /// - Coalesces `RunStyleKey`s BEFORE cloning `Font`s into `TextRun`s.
    /// - Batches contiguous `WIDE_CHAR` CJK cells into one `SegmentStride::Wide` segment.
    /// - Caches isolated PUA icons & combining/ZWJ graphemes in `grapheme_lru` (cap 1024).
    #[allow(
        clippy::too_many_arguments,
        reason = "Tier 2 shaped row builder threads row, selection, theme, fonts, highlighter, shaper, and stats"
    )]
    fn build_tier2_shaped_row<S: RowTextShaper<TLine>>(
        &mut self,
        row: &TerminalRow,
        sel_range: Option<(u16, u16)>,
        theme: &ResolvedTheme,
        fonts: &[gpui_kit::Font; 4],
        font_gen: u64,
        bold_as_bright: bool,
        allow_tier1: bool,
        highlighter: Option<&dyn RowHighlighter>,
        shaper: &mut S,
        stats: &mut FramePrepStats,
    ) -> CachedRowVisual<TLine> {
        self.scratch_bg.clear();
        self.scratch_glyphs.clear();
        self.scratch_decs.clear();
        self.scratch_segments.clear();
        self.scratch_vector_glyphs.clear();
        self.scratch_text.clear();
        self.scratch_run_plans.clear();
        self.scratch_text_runs.clear();

        let reordered_bidi =
            if self.experimental_bidi && !row.row_flags.contains(RowFlags::ASCII_ONLY) {
                pawsh_term::reorder_row_cells_visual(&row.cells)
            } else {
                None
            };
        let bidi_reordered = reordered_bidi.is_some();
        let use_hybrid_ascii = allow_tier1 && !bidi_reordered;
        let cells: &[CompactCell] = reordered_bidi.as_deref().unwrap_or(&row.cells);
        let has_explicit_bg = row.row_flags.contains(RowFlags::HAS_EXPLICIT_BG);
        let has_decorations = row.row_flags.contains(RowFlags::HAS_DECORATIONS);
        let last_vis = if bidi_reordered {
            cells
                .iter()
                .rposition(|c| c.ch != ' ' || c.flags.contains(CellFlags::HAS_ZEROWIDTH))
                .or_else(|| row.last_visible_col.map(|c| c as usize))
        } else {
            row.last_visible_col.map(|c| c as usize)
        };

        self.compute_tier2_highlights(cells, last_vis, highlighter);
        let has_hl = !self.scratch_resolved_hl.is_empty();
        let hl_has_bg = has_hl
            && self
                .scratch_resolved_hl
                .iter()
                .any(|s| s.style.bg.is_some());
        let hl_has_ul = has_hl && self.scratch_resolved_hl.iter().any(|s| s.style.underline);
        let track_bg = has_explicit_bg || hl_has_bg;
        let track_hybrid_decs = use_hybrid_ascii && (has_decorations || hl_has_ul);

        if !track_bg && let Some((s, e)) = sel_range {
            self.scratch_bg.push(BgSpan {
                start_col: s,
                end_col: e + 1,
                color: theme.selection_bg,
            });
        }

        let mut scan_limit = if has_explicit_bg {
            cells.len()
        } else {
            last_vis.map_or(0, |c| (c + 1).min(cells.len()))
        };
        if hl_has_bg && let Some((_, e)) = sel_range {
            scan_limit = scan_limit.max((e as usize + 1).min(cells.len()));
        }

        let mut active_bg: Option<BgSpan> = None;
        let mut active_ul: Option<DecorationSpan> = None;
        let mut active_strike: Option<DecorationSpan> = None;
        let mut style_memo: Option<LastCellStyle> = None;
        let mut hl_cursor = 0usize;

        // Current in-flight batched segment (either Narrow 1-col or Wide 2-col).
        let mut active_seg: Option<(u16, SegmentStride)> = None;
        let minimum_contrast = self.minimum_contrast;

        for (col, &cell) in cells.iter().take(scan_limit).enumerate() {
            let col_u16 = usize_to_u16_sat(col);
            let selected = sel_range.is_some_and(|(s, e)| col_u16 >= s && col_u16 <= e);
            let (mut fg, mut maybe_bg) = resolve_compact_cell_colors(
                cell,
                selected,
                theme,
                bold_as_bright,
                minimum_contrast,
                &mut style_memo,
            );

            let hl_style = if has_hl && !selected {
                highlight_style_at(&self.scratch_resolved_hl, &mut hl_cursor, col_u16)
            } else {
                None
            };
            if let Some(hl) = hl_style {
                if let Some(hsla) = hl.fg
                    && !cell.flags.contains(CellFlags::HIDDEN)
                {
                    fg = hsla;
                }
                if let Some(hsla) = hl.bg {
                    maybe_bg = Some(hsla);
                }
                if !cell.flags.contains(CellFlags::HIDDEN) {
                    let (safe_fg, safe_bg) =
                        enforce_highlight_contrast_hsla(fg, maybe_bg, theme, minimum_contrast);
                    fg = safe_fg;
                    maybe_bg = safe_bg;
                }
            }

            if track_bg {
                push_bg_cell(&mut self.scratch_bg, &mut active_bg, col_u16, maybe_bg);
            }

            if last_vis.is_none_or(|lv| col > lv) {
                continue;
            }

            // Kitty `U=1` Unicode placeholder cells render the projected inline image without
            // painting a visible private-use replacement glyph on top of it.
            if cell.ch == pawsh_term::UNICODE_PLACEHOLDER_CHAR {
                if track_hybrid_decs {
                    push_decoration_cell(&mut self.scratch_decs, &mut active_ul, col_u16, None);
                    push_decoration_cell(&mut self.scratch_decs, &mut active_strike, col_u16, None);
                }
                flush_active_segment(
                    &mut active_seg,
                    &mut self.scratch_text,
                    &mut self.scratch_run_plans,
                    &mut self.scratch_text_runs,
                    &mut self.scratch_segments,
                    fonts,
                    shaper,
                    stats,
                );
                continue;
            }

            // Wide-char trailing spacers occupy the 2nd column of a wide glyph; do not emit text.
            // Defensively flush any open Narrow segment so an orphaned spacer can never skip a cell.
            if cell
                .flags
                .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            {
                if track_hybrid_decs {
                    push_decoration_cell(&mut self.scratch_decs, &mut active_ul, col_u16, None);
                    push_decoration_cell(&mut self.scratch_decs, &mut active_strike, col_u16, None);
                }
                if matches!(active_seg, Some((_, SegmentStride::Narrow))) {
                    flush_active_segment(
                        &mut active_seg,
                        &mut self.scratch_text,
                        &mut self.scratch_run_plans,
                        &mut self.scratch_text_runs,
                        &mut self.scratch_segments,
                        fonts,
                        shaper,
                        stats,
                    );
                }
                continue;
            }

            let ch = if cell.ch == '\0' || cell.ch == '\n' || cell.ch == '\r' {
                ' '
            } else {
                cell.ch
            };

            let has_zw = cell.flags.contains(CellFlags::HAS_ZEROWIDTH);
            let is_wide = cell.flags.contains(CellFlags::WIDE_CHAR);

            // Hybrid Tier 1+2 direct ASCII fast path: emit printable ASCII cells directly into
            // `ascii_glyphs` + `decorations` without invoking OS text shaping!
            if use_hybrid_ascii && !has_zw && !is_wide {
                let code = ch as u32;
                if code >= u32::from(ASCII_ATLAS_START) && code <= u32::from(ASCII_ATLAS_END) {
                    if active_seg.is_some() {
                        flush_active_segment(
                            &mut active_seg,
                            &mut self.scratch_text,
                            &mut self.scratch_run_plans,
                            &mut self.scratch_text_runs,
                            &mut self.scratch_segments,
                            fonts,
                            shaper,
                            stats,
                        );
                    }
                    if code > u32::from(ASCII_ATLAS_START)
                        && !cell.flags.contains(CellFlags::HIDDEN)
                        && let Ok(byte) = u8::try_from(code)
                    {
                        let bold = cell.flags.contains(CellFlags::BOLD)
                            || hl_style.is_some_and(|s| s.bold);
                        let italic = cell.flags.contains(CellFlags::ITALIC)
                            || hl_style.is_some_and(|s| s.italic);
                        let style_idx = ResolvedFontBundle::style_index(bold, italic);
                        self.scratch_glyphs.push(AsciiGlyphDraw {
                            col: col_u16,
                            byte,
                            style_idx,
                            fg,
                        });
                    }
                    if track_hybrid_decs {
                        let ul_kind = if cell.flags.contains(CellFlags::UNDERCURL) {
                            Some(DecorationKind::Undercurl)
                        } else if cell.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
                            Some(DecorationKind::DoubleUnderline)
                        } else if cell.flags.contains(CellFlags::UNDERLINE)
                            || hl_style.is_some_and(|s| s.underline)
                        {
                            Some(DecorationKind::Underline)
                        } else {
                            None
                        };
                        let ul_entry = ul_kind.map(|kind| {
                            let color = if cell.flags.contains(CellFlags::HAS_UNDERLINE_COLOR)
                                && hl_style.is_none_or(|s| s.fg.is_none())
                            {
                                row.extra(cell.extra_idx)
                                    .and_then(|e| e.underline_color)
                                    .map_or(fg, |u| theme.resolve_cell_color(u, true, false, false))
                            } else {
                                fg
                            };
                            (kind, color)
                        });
                        push_decoration_cell(
                            &mut self.scratch_decs,
                            &mut active_ul,
                            col_u16,
                            ul_entry,
                        );

                        let strike_entry = cell
                            .flags
                            .contains(CellFlags::STRIKEOUT)
                            .then_some((DecorationKind::Strikeout, fg));
                        push_decoration_cell(
                            &mut self.scratch_decs,
                            &mut active_strike,
                            col_u16,
                            strike_entry,
                        );
                    }
                    continue;
                }
            }

            if track_hybrid_decs {
                push_decoration_cell(&mut self.scratch_decs, &mut active_ul, col_u16, None);
                push_decoration_cell(&mut self.scratch_decs, &mut active_strike, col_u16, None);
            }

            let is_icon = is_pua_or_icon_glyph(ch);
            let is_plain_blank = ch == ' '
                && !has_zw
                && !cell.flags.intersects(DECORATION_FLAG_MASK)
                && !hl_style.is_some_and(|s| s.underline);

            // Direct cell-aligned vector geometry path (Box Drawing, Block Elements, Shades,
            // Braille, Powerline): zero font shaping, zero glyph gaps or baseline drift!
            if !has_zw && !is_wide && is_vector_geometry_char(ch) {
                flush_active_segment(
                    &mut active_seg,
                    &mut self.scratch_text,
                    &mut self.scratch_run_plans,
                    &mut self.scratch_text_runs,
                    &mut self.scratch_segments,
                    fonts,
                    shaper,
                    stats,
                );
                if !cell.flags.contains(CellFlags::HIDDEN) {
                    let style_key = resolve_run_style_key(cell, row, fg, theme, hl_style);
                    self.scratch_vector_glyphs.push(VectorGlyphDraw {
                        col: col_u16,
                        ch,
                        fg,
                        underline_kind: style_key.underline_kind,
                        underline_color: style_key.underline_color,
                        strikeout: style_key.strikeout,
                    });
                }
                continue;
            }

            // Isolated grapheme path: PUA/Nerd Font icons, combining/ZWJ clusters, or visually
            // pre-reordered RTL cells (isolated per cell so CoreText/DirectWrite do not double-reorder).
            if is_icon || has_zw || (bidi_reordered && !ch.is_ascii()) {
                flush_active_segment(
                    &mut active_seg,
                    &mut self.scratch_text,
                    &mut self.scratch_run_plans,
                    &mut self.scratch_text_runs,
                    &mut self.scratch_segments,
                    fonts,
                    shaper,
                    stats,
                );

                let style_key = resolve_run_style_key(cell, row, fg, theme, hl_style);
                let zw_str = has_zw
                    .then(|| {
                        row.extra(cell.extra_idx)
                            .and_then(|e| e.zerowidth.as_deref())
                    })
                    .flatten();
                let gkey = GraphemeCacheKey {
                    primary_char: ch,
                    zw_hash: zw_str.map_or(0, hash_str_fx),
                    style_idx: style_key.style_idx,
                    fg_bits: style_key.fg_bits,
                    underline_kind: style_key.underline_kind,
                    underline_color_bits: style_key.underline_color_bits,
                    strikeout: style_key.strikeout,
                    font_gen,
                };

                let line = if let Some(cached_line) = self.grapheme_lru.get(&gkey) {
                    stats.grapheme_hits += 1;
                    cached_line.clone()
                } else {
                    self.scratch_text.clear();
                    self.scratch_text.push(ch);
                    if let Some(zw) = zw_str {
                        self.scratch_text.push_str(zw);
                    }
                    let run = style_key.to_text_run(self.scratch_text.len(), fonts);
                    self.scratch_text_runs.clear();
                    self.scratch_text_runs.push(run);
                    stats.shape_calls += 1;
                    stats.text_runs += 1;
                    let shaped = shaper.shape_segment(
                        &self.scratch_text,
                        &self.scratch_text_runs,
                        SegmentStride::Natural,
                    );
                    self.grapheme_lru.put(gkey, shaped.clone());
                    self.scratch_text.clear();
                    self.scratch_text_runs.clear();
                    shaped
                };

                self.scratch_segments.push(CachedShapedSegment {
                    start_col: col_u16,
                    line,
                });
                continue;
            }

            // Skip leading spaces when no segment is open.
            if is_plain_blank && active_seg.is_none() {
                continue;
            }

            let target_stride = if is_wide {
                SegmentStride::Wide
            } else {
                SegmentStride::Narrow
            };

            // Flush if switching between narrow (1-col) and wide CJK (2-col) strides.
            if let Some((_, cur_stride)) = active_seg
                && cur_stride != target_stride
            {
                flush_active_segment(
                    &mut active_seg,
                    &mut self.scratch_text,
                    &mut self.scratch_run_plans,
                    &mut self.scratch_text_runs,
                    &mut self.scratch_segments,
                    fonts,
                    shaper,
                    stats,
                );
                if is_plain_blank {
                    continue;
                }
            }

            if active_seg.is_none() {
                active_seg = Some((col_u16, target_stride));
            }

            let char_len = ch.len_utf8();
            self.scratch_text.push(ch);

            let style_key = resolve_run_style_key(cell, row, fg, theme, hl_style);
            if let Some((prev_key, prev_len)) = self.scratch_run_plans.last_mut()
                && prev_key.matches(&style_key)
            {
                *prev_len += char_len;
            } else {
                self.scratch_run_plans.push((style_key, char_len));
            }
        }

        flush_active_segment(
            &mut active_seg,
            &mut self.scratch_text,
            &mut self.scratch_run_plans,
            &mut self.scratch_text_runs,
            &mut self.scratch_segments,
            fonts,
            shaper,
            stats,
        );

        if let Some(span) = active_bg {
            self.scratch_bg.push(span);
        }
        if let Some(dec) = active_ul {
            self.scratch_decs.push(dec);
        }
        if let Some(dec) = active_strike {
            self.scratch_decs.push(dec);
        }

        if self.scratch_bg.is_empty()
            && self.scratch_glyphs.is_empty()
            && self.scratch_decs.is_empty()
            && self.scratch_segments.is_empty()
            && self.scratch_vector_glyphs.is_empty()
        {
            return CachedRowVisual::Blank;
        }

        CachedRowVisual::Shaped {
            bg_spans: self.scratch_bg.as_slice().into(),
            ascii_glyphs: self.scratch_glyphs.as_slice().into(),
            decorations: self.scratch_decs.as_slice().into(),
            segments: self.scratch_segments.as_slice().into(),
            vector_glyphs: self.scratch_vector_glyphs.as_slice().into(),
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "segment flush helper mutates reusable scratch buffers alongside font array, shaper, and stats"
)]
fn flush_active_segment<TLine, S: RowTextShaper<TLine>>(
    active_seg: &mut Option<(u16, SegmentStride)>,
    scratch_text: &mut String,
    scratch_run_plans: &mut Vec<(RunStyleKey, usize)>,
    scratch_text_runs: &mut Vec<TextRun>,
    scratch_segments: &mut Vec<CachedShapedSegment<TLine>>,
    fonts: &[gpui_kit::Font; 4],
    shaper: &mut S,
    stats: &mut FramePrepStats,
) {
    let Some((start_col, stride)) = active_seg.take() else {
        return;
    };
    if scratch_text.is_empty() || scratch_run_plans.is_empty() {
        scratch_text.clear();
        scratch_run_plans.clear();
        return;
    }

    scratch_text_runs.clear();
    for (key, len) in scratch_run_plans.drain(..) {
        scratch_text_runs.push(key.to_text_run(len, fonts));
    }

    stats.shape_calls += 1;
    stats.text_runs += scratch_text_runs.len();
    let line = shaper.shape_segment(scratch_text, scratch_text_runs, stride);
    scratch_segments.push(CachedShapedSegment { start_col, line });

    scratch_text.clear();
    scratch_text_runs.clear();
}

#[inline]
fn push_bg_cell(
    spans: &mut Vec<BgSpan>,
    active: &mut Option<BgSpan>,
    col: u16,
    color: Option<Hsla>,
) {
    match (color, active) {
        (Some(c), Some(span)) if span.color == c && span.end_col == col => {
            span.end_col = col + 1;
        }
        (Some(c), Some(span)) => {
            spans.push(*span);
            *span = BgSpan {
                start_col: col,
                end_col: col + 1,
                color: c,
            };
        }
        (Some(c), active_slot @ None) => {
            *active_slot = Some(BgSpan {
                start_col: col,
                end_col: col + 1,
                color: c,
            });
        }
        (None, active_slot) => {
            if let Some(span) = active_slot.take() {
                spans.push(span);
            }
        }
    }
}

#[inline]
fn push_decoration_cell(
    decs: &mut Vec<DecorationSpan>,
    active: &mut Option<DecorationSpan>,
    col: u16,
    entry: Option<(DecorationKind, Hsla)>,
) {
    match (entry, active) {
        (Some((kind, color)), Some(span))
            if span.kind == kind && span.color == color && span.end_col == col =>
        {
            span.end_col = col + 1;
        }
        (Some((kind, color)), Some(span)) => {
            decs.push(*span);
            *span = DecorationSpan {
                start_col: col,
                end_col: col + 1,
                kind,
                color,
            };
        }
        (Some((kind, color)), active_slot @ None) => {
            *active_slot = Some(DecorationSpan {
                start_col: col,
                end_col: col + 1,
                kind,
                color,
            });
        }
        (None, active_slot) => {
            if let Some(span) = active_slot.take() {
                decs.push(span);
            }
        }
    }
}

#[inline]
fn set_frame_row_ref<TLine>(
    frame_rows: &mut Vec<Arc<CachedRowVisual<TLine>>>,
    row_idx: usize,
    visual: &Arc<CachedRowVisual<TLine>>,
) {
    if let Some(slot) = frame_rows.get_mut(row_idx) {
        if !Arc::ptr_eq(slot, visual) {
            *slot = Arc::clone(visual);
        }
    } else {
        frame_rows.push(Arc::clone(visual));
    }
}

#[inline]
fn set_frame_row_owned<TLine>(
    frame_rows: &mut Vec<Arc<CachedRowVisual<TLine>>>,
    row_idx: usize,
    visual: Arc<CachedRowVisual<TLine>>,
) {
    if let Some(slot) = frame_rows.get_mut(row_idx) {
        *slot = visual;
    } else {
        frame_rows.push(visual);
    }
}

#[inline]
fn accumulate_cached_counts<TLine>(visual: &CachedRowVisual<TLine>, stats: &mut FramePrepStats) {
    match visual {
        CachedRowVisual::Blank => {}
        CachedRowVisual::AsciiDirect {
            bg_spans, glyphs, ..
        } => {
            stats.bg_quads += bg_spans.len();
            stats.ascii_glyphs += glyphs.len();
        }
        CachedRowVisual::Shaped {
            bg_spans,
            ascii_glyphs,
            ..
        } => {
            stats.bg_quads += bg_spans.len();
            stats.ascii_glyphs += ascii_glyphs.len();
        }
    }
}

/// Headless line token and shaper for zero-window Criterion benchmarks and unit tests.
pub mod bench_prep {
    use super::{
        FramePrepStats, ResolvedTheme, RowHighlighter, RowTextShaper, SegmentStride,
        TerminalCanvasCache, TerminalSnapshot, TextRun,
    };
    use crate::terminal_pane::font_plan::{ResolvedFontPlan, font_from_plan};

    /// Lightweight shaped-line stand-in recording run count during headless benchmarks.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct HeadlessLine {
        pub run_count: usize,
        pub byte_len: usize,
    }

    #[derive(Default)]
    pub struct HeadlessShaper;

    impl RowTextShaper<HeadlessLine> for HeadlessShaper {
        #[inline]
        fn shape_segment(
            &mut self,
            text: &str,
            runs: &[TextRun],
            _stride: SegmentStride,
        ) -> HeadlessLine {
            HeadlessLine {
                run_count: runs.len(),
                byte_len: text.len(),
            }
        }
    }

    /// Headless per-pane cache + 4-style font array used by `benches/render_prep_bench.rs`.
    pub struct HeadlessPanePrep {
        pub cache: TerminalCanvasCache<HeadlessLine>,
        pub fonts: [gpui_kit::Font; 4],
        pub font_gen: u64,
    }

    impl HeadlessPanePrep {
        pub fn new() -> Self {
            let plan = ResolvedFontPlan {
                primary_family: "JetBrains Mono".to_string(),
                fallback_families: vec![
                    "Symbols Nerd Font Mono".to_string(),
                    "PingFang SC".to_string(),
                    "Apple Color Emoji".to_string(),
                ],
            };
            let fonts = [
                font_from_plan(&plan, false, false),
                font_from_plan(&plan, true, false),
                font_from_plan(&plan, false, true),
                font_from_plan(&plan, true, true),
            ];
            Self {
                cache: TerminalCanvasCache::new(),
                fonts,
                font_gen: 1,
            }
        }

        /// Runs the exact production two-tier preparation pass over `snapshot` (no highlighter).
        #[inline]
        pub fn prepare_frame(
            &mut self,
            snapshot: &TerminalSnapshot,
            theme: &ResolvedTheme,
            bold_as_bright: bool,
        ) -> FramePrepStats {
            self.prepare_frame_with_highlighter(snapshot, theme, bold_as_bright, None)
        }

        /// Runs the exact production two-tier preparation pass over `snapshot` with an optional
        /// [`RowHighlighter`].
        #[inline]
        pub fn prepare_frame_with_highlighter(
            &mut self,
            snapshot: &TerminalSnapshot,
            theme: &ResolvedTheme,
            bold_as_bright: bool,
            highlighter: Option<&dyn RowHighlighter>,
        ) -> FramePrepStats {
            let mut shaper = HeadlessShaper;
            self.cache.prepare_frame(
                snapshot,
                snapshot.size.rows as usize,
                theme,
                &self.fonts,
                self.font_gen,
                bold_as_bright,
                true,
                highlighter,
                &mut shaper,
            )
        }
    }

    impl Default for HeadlessPanePrep {
        fn default() -> Self {
            Self::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bench_prep::HeadlessPanePrep;
    use super::*;
    use pawsh_core::{
        ColorSpec, CursorState, HighlightStyle, RgbColor, SearchQuery, TerminalModeFlags,
        TerminalSize,
    };

    fn make_row_from_cells(cells: Vec<CompactCell>, generation: u64) -> Arc<TerminalRow> {
        let mut hasher = FxHasher::default();
        let mut last_vis = None;
        let mut ascii_only = true;
        let mut has_wide_or_icon = false;
        let mut has_zerowidth = false;
        let mut has_explicit_bg = false;
        let mut has_decorations = false;

        for (col, cell) in cells.iter().enumerate() {
            cell.ch.hash(&mut hasher);
            cell.fg.raw_bits().hash(&mut hasher);
            cell.bg.raw_bits().hash(&mut hasher);
            cell.flags.bits().hash(&mut hasher);

            if !cell.bg.is_default_bg() || cell.flags.contains(CellFlags::INVERSE) {
                has_explicit_bg = true;
            }
            if cell.flags.intersects(DECORATION_FLAG_MASK) {
                has_decorations = true;
            }
            if cell.flags.intersects(
                CellFlags::WIDE_CHAR
                    | CellFlags::WIDE_CHAR_SPACER
                    | CellFlags::LEADING_WIDE_CHAR_SPACER,
            ) || is_pua_or_icon_glyph(cell.ch)
            {
                has_wide_or_icon = true;
                ascii_only = false;
            }
            if cell.flags.contains(CellFlags::HAS_ZEROWIDTH) {
                has_zerowidth = true;
                ascii_only = false;
            }
            let cp = cell.ch as u32;
            if !(0x20..=0x7E).contains(&cp) {
                ascii_only = false;
            }
            if cell.ch != ' '
                || cell.flags.intersects(DECORATION_FLAG_MASK)
                || cell.flags.contains(CellFlags::WIDE_CHAR)
            {
                last_vis = Some(usize_to_u16_sat(col));
            }
        }

        let mut flags = RowFlags::empty();
        if ascii_only {
            flags |= RowFlags::ASCII_ONLY;
        }
        if has_wide_or_icon {
            flags |= RowFlags::HAS_WIDE_OR_ICON;
        }
        if has_zerowidth {
            flags |= RowFlags::HAS_ZEROWIDTH;
        }
        if has_explicit_bg {
            flags |= RowFlags::HAS_EXPLICIT_BG;
        }
        if has_decorations {
            flags |= RowFlags::HAS_DECORATIONS;
        }

        Arc::new(TerminalRow {
            generation,
            content_hash: hasher.finish(),
            cells: cells.into_boxed_slice(),
            extras: None,
            last_visible_col: last_vis,
            row_flags: flags,
            timestamp_unix_ms: 0,
        })
    }

    fn make_ascii_snapshot(cols: usize, rows: usize, gen_base: u64) -> TerminalSnapshot {
        let mut snap_rows = Vec::with_capacity(rows);
        for r in 0..rows {
            let mut cells = vec![CompactCell::blank(); cols];
            let text = format!("line-{r:02}: hello world");
            for (c, ch) in text.chars().enumerate() {
                if c < cols {
                    cells[c].ch = ch;
                }
            }
            snap_rows.push(make_row_from_cells(cells, gen_base + r as u64));
        }
        TerminalSnapshot {
            size: TerminalSize::new(usize_to_u16_sat(cols), usize_to_u16_sat(rows)),
            rows: snap_rows.into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: gen_base,
            damaged_rows_hint: 0,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        }
    }

    #[test]
    fn selection_cols_matches_pointwise_for_normal_and_block_modes() {
        let sel = TerminalSelection {
            start: SelectionPoint { line: 0, col: 4 },
            end: SelectionPoint { line: 2, col: 6 },
            block: false,
        };
        for row in 0..4 {
            let range = selection_cols_for_row(Some(sel), 0, row, 10);
            for col in 0..10 {
                let col_u16 = usize_to_u16_sat(col);
                let fast = range.is_some_and(|(s, e)| col_u16 >= s && col_u16 <= e);
                assert_eq!(fast, is_cell_selected(Some(sel), 0, col, row));
            }
        }

        let block_sel = TerminalSelection {
            start: SelectionPoint { line: 0, col: 2 },
            end: SelectionPoint { line: 2, col: 5 },
            block: true,
        };
        for row in 0..4 {
            let range = selection_cols_for_row(Some(block_sel), 0, row, 10);
            for col in 0..10 {
                let col_u16 = usize_to_u16_sat(col);
                let fast = range.is_some_and(|(s, e)| col_u16 >= s && col_u16 <= e);
                assert_eq!(fast, is_cell_selected(Some(block_sel), 0, col, row));
            }
        }
    }

    #[test]
    fn tier1_ascii_uses_zero_shaping_and_caches_hits_across_idle_and_scroll() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        // Cold frame: 10 ASCII rows built via Tier 1 with ZERO shaping calls.
        let snap1 = make_ascii_snapshot(40, 10, 1);
        let s1 = prep.prepare_frame(&snap1, &theme, true);
        assert_eq!(s1.tier1_builds, 10);
        assert_eq!(s1.tier2_builds, 0);
        assert_eq!(s1.shape_calls, 0);
        assert!(s1.ascii_glyphs > 100);

        // Idle frame (same snapshot): 100% slot hits, 0 builds!
        let s2 = prep.prepare_frame(&snap1, &theme, true);
        assert_eq!(s2.slot_hits, 10);
        assert_eq!(s2.tier1_builds, 0);
        assert_eq!(s2.shape_calls, 0);

        // Scroll shift by 1 line: 9 old rows shift up -> 9 LRU hits + only 1 new row built!
        let mut shifted_rows: Vec<Arc<TerminalRow>> = snap1.rows[1..].to_vec();
        let mut new_bottom = vec![CompactCell::blank(); 40];
        for (i, ch) in "fresh-bottom-line".chars().enumerate() {
            new_bottom[i].ch = ch;
        }
        shifted_rows.push(make_row_from_cells(new_bottom, 99));
        let snap_scroll = TerminalSnapshot {
            rows: shifted_rows.into(),
            generation: 2,
            ..snap1
        };
        let s3 = prep.prepare_frame(&snap_scroll, &theme, true);
        assert_eq!(s3.lru_hits, 9);
        assert_eq!(s3.tier1_builds, 1);
        assert_eq!(s3.shape_calls, 0);
    }

    #[test]
    fn background_span_batching_merges_contiguous_colors_in_tier1() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();
        let red_bg = PackedColor::from(ColorSpec::Rgb(RgbColor::new(200, 40, 40)));
        let blue_bg = PackedColor::from(ColorSpec::Rgb(RgbColor::new(40, 80, 200)));

        let mut cells = vec![CompactCell::blank(); 8];
        cells[1].bg = red_bg;
        cells[2].bg = red_bg;
        cells[3].bg = red_bg;
        cells[4].bg = blue_bg;
        cells[6].flags = CellFlags::INVERSE;

        let snap = TerminalSnapshot {
            size: TerminalSize::new(8, 1),
            rows: vec![make_row_from_cells(cells, 1)].into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 1,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let stats = prep.prepare_frame(&snap, &theme, true);
        assert_eq!(stats.bg_quads, 3);
        let CachedRowVisual::AsciiDirect { bg_spans, .. } = prep.cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected AsciiDirect visual");
        };
        assert_eq!(bg_spans.len(), 3);
        assert_eq!((bg_spans[0].start_col, bg_spans[0].end_col), (1, 4));
        assert_eq!((bg_spans[1].start_col, bg_spans[1].end_col), (4, 5));
        assert_eq!((bg_spans[2].start_col, bg_spans[2].end_col), (6, 7));
    }

    #[test]
    fn tier2_batches_contiguous_cjk_wide_chars_and_caches_repeated_pua_icons() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        // Build a row: 4 contiguous CJK wide chars + 3 repeated Nerd Font PUA icons.
        let mut cells = vec![CompactCell::blank(); 16];
        let cjk = ['中', '文', '终', '端'];
        for (i, ch) in cjk.iter().enumerate() {
            let col = i * 2;
            cells[col].ch = *ch;
            cells[col].flags = CellFlags::WIDE_CHAR;
            cells[col + 1].ch = ' ';
            cells[col + 1].flags = CellFlags::WIDE_CHAR_SPACER;
        }
        // 3 identical Nerd Font git branch icons (\u{E0A0})
        for col in [9, 11, 13] {
            cells[col].ch = '\u{E0A0}';
        }

        let snap = TerminalSnapshot {
            size: TerminalSize::new(16, 1),
            rows: vec![make_row_from_cells(cells, 1)].into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 1,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let stats = prep.prepare_frame(&snap, &theme, true);
        assert_eq!(stats.tier2_builds, 1);
        // 4 CJK chars batched into 1 Wide segment + 1 shape for the first PUA icon
        // (+ 2 spaces between icons) — repeated PUA icons hit grapheme_lru!
        assert_eq!(stats.grapheme_hits, 2);
        assert!(
            stats.shape_calls <= 4,
            "expected <= 4 shape calls, got {}",
            stats.shape_calls
        );
    }

    #[test]
    fn row_highlighter_applies_overrides_skips_cached_rows_and_invalidates_on_revision() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        struct CountingHighlighter {
            rev: AtomicU64,
            calls: AtomicUsize,
        }

        impl RowHighlighter for CountingHighlighter {
            fn revision(&self) -> u64 {
                self.rev.load(Ordering::Relaxed)
            }

            fn is_enabled(&self) -> bool {
                true
            }

            fn highlight_row(
                &self,
                row_text: &str,
                col_map: Option<&[u16]>,
                out: &mut Vec<HighlightSpan>,
            ) {
                self.calls.fetch_add(1, Ordering::Relaxed);
                if let Some(pos) = row_text.find("hello") {
                    let start = col_map.map_or_else(|| usize_to_u16_sat(pos), |m| m[pos]);
                    let end = col_map.map_or_else(|| usize_to_u16_sat(pos + 5), |m| m[pos + 5]);
                    out.push(HighlightSpan::new(
                        start,
                        end,
                        HighlightStyle {
                            fg: Some(RgbColor::new(255, 80, 80)),
                            bg: Some(RgbColor::new(40, 10, 10)),
                            bold: true,
                            italic: true,
                            underline: true,
                        },
                        0,
                    ));
                }
            }
        }

        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();
        let hl = CountingHighlighter {
            rev: AtomicU64::new(1),
            calls: AtomicUsize::new(0),
        };

        let snap1 = make_ascii_snapshot(32, 4, 1);
        let s1 = prep.prepare_frame_with_highlighter(&snap1, &theme, true, Some(&hl));
        assert_eq!(s1.tier1_builds, 4);
        assert_eq!(hl.calls.load(Ordering::Relaxed), 4);

        // Verify Tier 1 applied highlight fg, bg, bold+italic (style_idx = 3), and underline!
        let CachedRowVisual::AsciiDirect {
            bg_spans,
            glyphs,
            decorations,
        } = prep.cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected Tier 1 AsciiDirect row");
        };
        assert_eq!(bg_spans.len(), 1);
        assert_eq!((bg_spans[0].start_col, bg_spans[0].end_col), (9, 14));
        assert_eq!(decorations.len(), 1);
        assert_eq!(decorations[0].kind, DecorationKind::Underline);
        assert_eq!((decorations[0].start_col, decorations[0].end_col), (9, 14));
        let h_glyph = glyphs.iter().find(|g| g.col == 9).unwrap();
        assert_eq!(h_glyph.style_idx, 3);
        assert_eq!(h_glyph.fg, rgb_to_hsla(RgbColor::new(255, 80, 80), 1.0));

        // Idle frame: 100% slot hits -> ZERO highlighter calls!
        let s2 = prep.prepare_frame_with_highlighter(&snap1, &theme, true, Some(&hl));
        assert_eq!(s2.slot_hits, 4);
        assert_eq!(hl.calls.load(Ordering::Relaxed), 4);

        // Scroll shift by 1 line: 3 LRU hits + 1 new row -> ONLY 1 highlighter call!
        let mut shifted = snap1.rows[1..].to_vec();
        let mut new_bottom = vec![CompactCell::blank(); 32];
        for (i, ch) in "fresh hello row".chars().enumerate() {
            new_bottom[i].ch = ch;
        }
        shifted.push(make_row_from_cells(new_bottom, 99));
        let snap2 = TerminalSnapshot {
            rows: shifted.into(),
            generation: 2,
            ..snap1.clone()
        };
        let s3 = prep.prepare_frame_with_highlighter(&snap2, &theme, true, Some(&hl));
        assert_eq!(s3.lru_hits, 3);
        assert_eq!(s3.tier1_builds, 1);
        assert_eq!(hl.calls.load(Ordering::Relaxed), 5);

        // Revision bump invalidates cached rows and re-highlights all 4 rows cleanly.
        hl.rev.store(2, Ordering::Relaxed);
        let s4 = prep.prepare_frame_with_highlighter(&snap2, &theme, true, Some(&hl));
        assert_eq!(s4.tier1_builds, 4);
        assert_eq!(hl.calls.load(Ordering::Relaxed), 9);

        // Selection takes visual precedence over highlight bg/fg.
        let snap_sel = TerminalSnapshot {
            selection: Some(TerminalSelection {
                start: SelectionPoint { line: 0, col: 9 },
                end: SelectionPoint { line: 0, col: 13 },
                block: false,
            }),
            ..snap1
        };
        let _ = prep.prepare_frame_with_highlighter(&snap_sel, &theme, true, Some(&hl));
        let CachedRowVisual::AsciiDirect { bg_spans, .. } = prep.cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected Tier 1 AsciiDirect row");
        };
        assert_eq!(bg_spans[0].color, theme.selection_bg);
    }

    #[test]
    fn row_highlighter_aligns_columns_accurately_for_tier2_cjk_wide_rows() {
        struct CjkKeywordHighlighter;
        impl RowHighlighter for CjkKeywordHighlighter {
            fn revision(&self) -> u64 {
                7
            }
            fn is_enabled(&self) -> bool {
                true
            }
            fn highlight_row(
                &self,
                row_text: &str,
                col_map: Option<&[u16]>,
                out: &mut Vec<HighlightSpan>,
            ) {
                let map = col_map.expect("Tier 2 passes col_map");
                if let Some(pos) = row_text.find("ERR") {
                    out.push(HighlightSpan::new(
                        map[pos],
                        map[pos + 3],
                        HighlightStyle {
                            bg: Some(RgbColor::new(180, 30, 30)),
                            bold: true,
                            ..Default::default()
                        },
                        0,
                    ));
                }
            }
        }

        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();
        // Two CJK chars occupy cols 0..4, space at col 4, "ERR" at cols 5..8!
        let mut cells = vec![CompactCell::blank(); 12];
        cells[0].ch = '错';
        cells[0].flags = CellFlags::WIDE_CHAR;
        cells[1].ch = ' ';
        cells[1].flags = CellFlags::WIDE_CHAR_SPACER;
        cells[2].ch = '误';
        cells[2].flags = CellFlags::WIDE_CHAR;
        cells[3].ch = ' ';
        cells[3].flags = CellFlags::WIDE_CHAR_SPACER;
        cells[4].ch = ' ';
        cells[5].ch = 'E';
        cells[6].ch = 'R';
        cells[7].ch = 'R';

        let snap = TerminalSnapshot {
            size: TerminalSize::new(12, 1),
            rows: vec![make_row_from_cells(cells, 1)].into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 1,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let hl = CjkKeywordHighlighter;
        let stats = prep.prepare_frame_with_highlighter(&snap, &theme, true, Some(&hl));
        assert_eq!(stats.tier2_builds, 1);
        let CachedRowVisual::Shaped { bg_spans, .. } = prep.cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected Tier 2 Shaped visual");
        };
        assert_eq!(bg_spans.len(), 1);
        assert_eq!((bg_spans[0].start_col, bg_spans[0].end_col), (5, 8));
    }

    struct RecordingShaper;

    impl RowTextShaper<String> for RecordingShaper {
        fn shape_segment(
            &mut self,
            text: &str,
            _runs: &[TextRun],
            _stride: SegmentStride,
        ) -> String {
            text.to_string()
        }
    }

    fn snapshot_row_text(row: &TerminalRow) -> String {
        row.cells
            .iter()
            .filter(|c| {
                !c.flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            })
            .map(|c| if c.ch == '\0' { ' ' } else { c.ch })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn visual_row_text<TLine: AsRef<str>>(visual: &CachedRowVisual<TLine>, cols: usize) -> String {
        let mut buf = vec![' '; cols];
        match visual {
            CachedRowVisual::Blank => {}
            CachedRowVisual::AsciiDirect { glyphs, .. } => {
                for g in glyphs {
                    if let Some(slot) = buf.get_mut(g.col as usize) {
                        *slot = g.byte as char;
                    }
                }
            }
            CachedRowVisual::Shaped {
                ascii_glyphs,
                segments,
                vector_glyphs,
                ..
            } => {
                for g in ascii_glyphs {
                    if let Some(slot) = buf.get_mut(g.col as usize) {
                        *slot = g.byte as char;
                    }
                }
                for seg in segments {
                    for (col, ch) in (seg.start_col as usize..).zip(seg.line.as_ref().chars()) {
                        if col >= cols {
                            break;
                        }
                        buf[col] = ch;
                    }
                }
                for vg in vector_glyphs {
                    if let Some(slot) = buf.get_mut(vg.col as usize) {
                        *slot = vg.ch;
                    }
                }
            }
        }
        buf.into_iter().collect::<String>().trim_end().to_string()
    }

    fn ascii_visual_row_text<TLine>(visual: &CachedRowVisual<TLine>, cols: usize) -> String {
        let mut buf = vec![' '; cols];
        match visual {
            CachedRowVisual::Blank => {}
            CachedRowVisual::AsciiDirect { glyphs, .. } => {
                for g in glyphs {
                    if let Some(slot) = buf.get_mut(g.col as usize) {
                        *slot = g.byte as char;
                    }
                }
            }
            CachedRowVisual::Shaped { .. } => {
                panic!("expected Blank or AsciiDirect row visual");
            }
        }
        buf.into_iter().collect::<String>().trim_end().to_string()
    }

    #[test]
    fn scroll_up_and_down_with_shared_row_generation_never_duplicates_or_drops_lines() {
        enum ScrollOp {
            Lines(i32),
            Top,
            Bottom,
        }

        let cols = 60usize;
        let rows = 10usize;
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();
        let mut engine = pawsh_term::TerminalEngine::new(
            TerminalSize::new(usize_to_u16_sat(cols), usize_to_u16_sat(rows)),
            500,
        );

        let mut payload = String::new();
        for i in 0..40 {
            use std::fmt::Write;
            let _ = write!(payload, "line-{i:02} unique-entry\r\n");
        }
        engine.process_bytes(payload.as_bytes());

        let snap0 = engine.sync_snapshot();
        // Verify the real engine assigns the same generation across all initial rows.
        assert!(
            snap0
                .rows
                .windows(2)
                .all(|w| w[0].generation == w[1].generation)
        );
        let _ = prep.prepare_frame(&snap0, &theme, true);
        for r in 0..rows {
            assert_eq!(
                ascii_visual_row_text(&prep.cache.prepared_rows()[r], cols),
                snapshot_row_text(&snap0.rows[r]),
                "initial row {r} mismatch"
            );
        }

        // Scroll up, down, jump to top/bottom, verifying every rendered line verbatim.
        let ops = [
            ScrollOp::Lines(1),
            ScrollOp::Lines(1),
            ScrollOp::Lines(1),
            ScrollOp::Lines(3),
            ScrollOp::Lines(2),
            ScrollOp::Lines(-1),
            ScrollOp::Lines(-2),
            ScrollOp::Lines(-1),
            ScrollOp::Lines(1),
            ScrollOp::Lines(1),
            ScrollOp::Lines(4),
            ScrollOp::Top,
            ScrollOp::Lines(-1),
            ScrollOp::Lines(-1),
            ScrollOp::Lines(-3),
            ScrollOp::Bottom,
        ];

        for (step, op) in ops.iter().enumerate() {
            let prev_offset = engine.display_offset();
            match *op {
                ScrollOp::Lines(delta) => engine.scroll_lines(delta),
                ScrollOp::Top => engine.scroll_to_top(),
                ScrollOp::Bottom => engine.scroll_to_bottom(),
            }
            let new_offset = engine.display_offset();
            let shift = new_offset.abs_diff(prev_offset);
            let snap = engine.sync_snapshot();
            let stats = prep.prepare_frame(&snap, &theme, true);

            // Re-rendered frame must match snapshot rows exactly with zero duplicates or gaps.
            for r in 0..rows {
                assert_eq!(
                    ascii_visual_row_text(&prep.cache.prepared_rows()[r], cols),
                    snapshot_row_text(&snap.rows[r]),
                    "step {step} (offset {prev_offset}->{new_offset}) row {r} mismatch"
                );
            }
            if shift > 0 && shift < rows {
                let non_blank_retained = (0..rows)
                    .filter(|&r| {
                        let was_new = if new_offset > prev_offset {
                            r < shift
                        } else {
                            r >= rows - shift
                        };
                        !was_new && snap.rows[r].last_visible_col.is_some()
                    })
                    .count();
                assert!(
                    stats.lru_hits >= non_blank_retained,
                    "step {step}: retained rows should hit shaped_row_lru (previously seen rows may hit too)"
                );
                assert!(
                    stats.tier1_builds + stats.tier2_builds <= shift,
                    "step {step}: only newly exposed rows should build"
                );
            }

            // Idle re-prepare of the exact same snapshot must hit all non-blank row slots.
            let non_blank = snap
                .rows
                .iter()
                .filter(|r| r.last_visible_col.is_some())
                .count();
            let idle = prep.prepare_frame(&snap, &theme, true);
            assert_eq!(idle.slot_hits, non_blank, "step {step} idle slot hits");
            assert_eq!(idle.lru_hits, 0, "step {step} idle lru hits");
            assert_eq!(
                idle.tier1_builds + idle.tier2_builds,
                0,
                "step {step} idle rebuilds"
            );
        }
    }

    #[test]
    fn osc133_command_blocks_scroll_expanded_and_collapsed_without_duplicate_rows() {
        let cols = 60usize;
        let rows = 8usize;
        let theme = ResolvedTheme::core_default();
        let fonts = HeadlessPanePrep::new().fonts;
        let mut cache: TerminalCanvasCache<String> = TerminalCanvasCache::new();
        let mut shaper = RecordingShaper;
        let mut engine = pawsh_term::TerminalEngine::new(
            TerminalSize::new(usize_to_u16_sat(cols), usize_to_u16_sat(rows)),
            200,
        );

        let mut stream = String::new();
        for b in 0..5 {
            use std::fmt::Write;
            let _ = write!(
                stream,
                "\x1b]133;A\x07$ \x1b]133;B\x07cmd_{b}\r\n\x1b]133;C\x07"
            );
            for l in 0..4 {
                let _ = write!(stream, "b{b}_out_{l}\r\n");
            }
            stream.push_str("\x1b]133;D;0\x07");
        }
        stream.push_str("\x1b]133;A\x07$ \x1b]133;B\x07live");
        engine.process_bytes(stream.as_bytes());

        let assert_matches = |engine: &mut pawsh_term::TerminalEngine,
                              cache: &mut TerminalCanvasCache<String>,
                              shaper: &mut RecordingShaper,
                              label: &str| {
            let snap = engine.sync_snapshot();
            cache.prepare_frame(&snap, rows, &theme, &fonts, 1, true, true, None, shaper);
            for r in 0..rows {
                assert_eq!(
                    visual_row_text(&cache.prepared_rows()[r], cols),
                    snapshot_row_text(&snap.rows[r]),
                    "{label}: row {r} mismatch"
                );
            }
        };

        // Expanded scrolling up and down
        assert_matches(&mut engine, &mut cache, &mut shaper, "expanded-bottom");
        for delta in [1, 2, 1, 3, -1, -2, 4, -3, 1, -1] {
            engine.scroll_lines(delta);
            assert_matches(
                &mut engine,
                &mut cache,
                &mut shaper,
                &format!("expanded-delta-{delta}"),
            );
        }

        // Collapse one block and scroll up and down across its synthetic summary row
        let b2_id = engine.command_blocks()[2].id;
        assert!(engine.toggle_block_collapsed(b2_id));
        engine.scroll_to_bottom();
        assert_matches(&mut engine, &mut cache, &mut shaper, "collapsed-bottom");
        for delta in [1, 1, 2, 3, 2, -1, -2, -1, 4, -4] {
            engine.scroll_lines(delta);
            assert_matches(
                &mut engine,
                &mut cache,
                &mut shaper,
                &format!("collapsed-delta-{delta}"),
            );
        }
    }

    #[test]
    fn blank_row_transition_and_viewport_shrink_clear_stale_row_slots() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        // Start with 4 non-blank ASCII rows sharing generation 1.
        let mut row_a = vec![CompactCell::blank(); 20];
        let mut row_b = vec![CompactCell::blank(); 20];
        for (i, ch) in "alpha".chars().enumerate() {
            row_a[i].ch = ch;
        }
        for (i, ch) in "bravo".chars().enumerate() {
            row_b[i].ch = ch;
        }
        let arc_a = make_row_from_cells(row_a, 1);
        let arc_b = make_row_from_cells(row_b, 1);
        let blank = Arc::new(TerminalRow::blank(20, 1));

        let snap1 = TerminalSnapshot {
            size: TerminalSize::new(20, 4),
            rows: vec![
                Arc::clone(&arc_a),
                Arc::clone(&arc_b),
                Arc::clone(&arc_a),
                Arc::clone(&arc_b),
            ]
            .into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: u64::MAX,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };
        let _ = prep.prepare_frame(&snap1, &theme, true);
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[1], 20),
            "bravo"
        );

        // Transition row 1 to blank and shrink viewport to 2 rows.
        let snap2 = TerminalSnapshot {
            size: TerminalSize::new(20, 2),
            rows: vec![Arc::clone(&arc_a), Arc::clone(&blank)].into(),
            generation: 2,
            ..snap1.clone()
        };
        let _ = prep.prepare_frame(&snap2, &theme, true);
        assert_eq!(prep.cache.row_slots.len(), 2);
        assert!(prep.cache.row_slots[1].is_none());
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[1], 20),
            ""
        );

        // Grow back to 4 rows with row 1 still same-generation `arc_a`: must NOT hit stale `arc_b`!
        let snap3 = TerminalSnapshot {
            size: TerminalSize::new(20, 4),
            rows: vec![
                Arc::clone(&arc_a),
                Arc::clone(&arc_a),
                Arc::clone(&arc_b),
                Arc::clone(&arc_a),
            ]
            .into(),
            generation: 3,
            ..snap1
        };
        let _ = prep.prepare_frame(&snap3, &theme, true);
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[0], 20),
            "alpha"
        );
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[1], 20),
            "alpha"
        );
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[2], 20),
            "bravo"
        );
        assert_eq!(
            ascii_visual_row_text(&prep.cache.prepared_rows()[3], 20),
            "alpha"
        );
    }

    #[test]
    fn vector_geometry_cells_bypass_text_shaping_and_coexist_with_text_segments() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        // Row 0: pure Box Drawing + Block + Shade + Braille + Powerline -> 0 shape_calls!
        let pure_chars = ['┌', '─', '┐', '█', '▒', '⣿', '\u{E0B0}', '\u{E0B2}'];
        let mut pure_cells = vec![CompactCell::blank(); 20];
        for (i, &ch) in pure_chars.iter().enumerate() {
            pure_cells[i].ch = ch;
        }
        // Row 1: mixed border + label -> 1 text segment ("hi") + 2 vector border glyphs ('│')
        let mut mixed_cells = vec![CompactCell::blank(); 20];
        mixed_cells[0].ch = '│';
        mixed_cells[1].ch = 'h';
        mixed_cells[2].ch = 'i';
        mixed_cells[3].ch = '│';

        let snap = TerminalSnapshot {
            size: TerminalSize::new(20, 2),
            rows: vec![
                make_row_from_cells(pure_cells, 1),
                make_row_from_cells(mixed_cells, 2),
            ]
            .into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 0b11,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let stats = prep.prepare_frame(&snap, &theme, true);
        assert_eq!(stats.tier2_builds, 2);
        // Hybrid Tier 1+2 emits both box-drawing geometry AND surrounding ASCII ("hi") with ZERO
        // OS text shaping calls!
        assert_eq!(stats.shape_calls, 0);

        let CachedRowVisual::Shaped {
            ascii_glyphs: ag0,
            segments: s0,
            vector_glyphs: vg0,
            ..
        } = prep.cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected Shaped row 0");
        };
        assert_eq!(ag0.len(), 0);
        assert_eq!(s0.len(), 0);
        assert_eq!(vg0.len(), pure_chars.len());

        let CachedRowVisual::Shaped {
            ascii_glyphs: ag1,
            segments: s1,
            vector_glyphs: vg1,
            ..
        } = prep.cache.prepared_rows()[1].as_ref()
        else {
            panic!("expected Shaped row 1");
        };
        assert_eq!(s1.len(), 0);
        assert_eq!(ag1.len(), 2);
        assert_eq!((ag1[0].col, ag1[0].byte), (1, b'h'));
        assert_eq!((ag1[1].col, ag1[1].byte), (2, b'i'));
        assert_eq!(vg1.len(), 2);
        assert_eq!((vg1[0].col, vg1[0].ch), (0, '│'));
        assert_eq!((vg1[1].col, vg1[1].ch), (3, '│'));

        // With ligatures enabled (`allow_tier1 = false`), ASCII between box-drawing chars still
        // goes through Tier 2 shaping cleanly while box-drawing chars stay direct vector geometry.
        let mut lig_shaper = bench_prep::HeadlessShaper;
        let lig_stats = prep.cache.prepare_frame(
            &snap,
            snap.size.rows as usize,
            &theme,
            &prep.fonts,
            prep.font_gen,
            true,
            false,
            None,
            &mut lig_shaper,
        );
        assert_eq!(lig_stats.tier2_builds, 2);
        assert_eq!(lig_stats.shape_calls, 1);
        let CachedRowVisual::Shaped {
            ascii_glyphs: lig_ag1,
            segments: lig_s1,
            vector_glyphs: lig_vg1,
            ..
        } = prep.cache.prepared_rows()[1].as_ref()
        else {
            panic!("expected Shaped row 1 in ligatures mode");
        };
        assert_eq!(lig_ag1.len(), 0);
        assert_eq!(lig_s1.len(), 1);
        assert_eq!(lig_s1[0].start_col, 1);
        assert_eq!(lig_vg1.len(), 2);
    }

    #[test]
    fn whole_frame_hit_search_tick_cache_and_watermark_cache_work_cleanly() {
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        let mut row0 = vec![CompactCell::blank(); 20];
        row0[0].ch = 'o';
        row0[1].ch = 'k';
        let blank = vec![CompactCell::blank(); 20];
        let snap = TerminalSnapshot {
            size: TerminalSize::new(20, 2),
            rows: vec![make_row_from_cells(row0, 1), make_row_from_cells(blank, 1)].into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 100,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 0b11,
            abs_top_line: 100,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        // Frame 1 builds row 0 and skips blank row 1.
        let s1 = prep.prepare_frame(&snap, &theme, true);
        assert_eq!(s1.tier1_builds, 1);
        assert_eq!(s1.blank_skips, 1);
        let row0_ptr = Arc::as_ptr(&prep.cache.prepared_rows()[0]);

        // Frame 2 hits O(1) whole-frame fast path with identical steady-state stats & zero Arc churn.
        let s2 = prep.prepare_frame(&snap, &theme, true);
        assert_eq!(s2.tier1_builds, 0);
        assert_eq!(s2.slot_hits, 1);
        assert_eq!(s2.blank_skips, 1);
        assert_eq!(s2.ascii_glyphs, s1.ascii_glyphs);
        assert_eq!(Arc::as_ptr(&prep.cache.prepared_rows()[0]), row0_ptr);

        // Search tick bucket cache deduplicates 5,000 matches into <= 200 buckets and hits cache.
        let matches: Vec<pawsh_core::SearchMatch> = (0..5_000u64)
            .map(|line| pawsh_core::SearchMatch::single_line(line, 0, 4))
            .collect();
        let search_snap = Arc::new(SearchMatchSnapshot {
            query: SearchQuery::default(),
            matches: Arc::from(matches),
            active_index: Some(0),
            capped: false,
            generation: 1,
            error: None,
        });
        let offsets_len = prep
            .cache
            .ensure_search_tick_offsets(&search_snap, 5_000, 0, 400.0)
            .len();
        assert!(offsets_len > 0 && offsets_len <= 205);
        let cached_ptr = prep.cache.cached_search_tick_offsets().as_ptr();
        let offsets_len2 = prep
            .cache
            .ensure_search_tick_offsets(&search_snap, 5_000, 0, 400.0)
            .len();
        assert_eq!(offsets_len, offsets_len2);
        assert_eq!(prep.cache.cached_search_tick_offsets().as_ptr(), cached_ptr);

        // Watermark cache reuses Arc on identical key and rebuilds on size/text change.
        let mut builds = 0usize;
        let text = SharedString::from("PROD");
        let color = gpui_kit::white();
        let wm1 = prep
            .cache
            .get_or_build_watermark(&text, color, 1, 48.0, || {
                builds += 1;
                bench_prep::HeadlessLine {
                    run_count: 1,
                    byte_len: 4,
                }
            });
        let wm2 = prep
            .cache
            .get_or_build_watermark(&text, color, 1, 48.0, || {
                builds += 1;
                bench_prep::HeadlessLine {
                    run_count: 1,
                    byte_len: 4,
                }
            });
        assert_eq!(builds, 1);
        assert!(Arc::ptr_eq(&wm1, &wm2));

        let wm3 = prep
            .cache
            .get_or_build_watermark(&text, color, 1, 64.0, || {
                builds += 1;
                bench_prep::HeadlessLine {
                    run_count: 1,
                    byte_len: 4,
                }
            });
        assert_eq!(builds, 2);
        assert!(!Arc::ptr_eq(&wm1, &wm3));
    }

    #[test]
    fn minimum_contrast_hsla_enforces_floor_and_preserves_compliant_colors() {
        let dark_bg = rgb_to_hsla(RgbColor::new(16, 18, 22), 1.0);
        let dim_dark_fg = rgb_to_hsla(RgbColor::new(34, 38, 44), 1.0);
        let adjusted = apply_minimum_contrast_hsla(dim_dark_fg, dark_bg, 4.5);
        assert!(
            pawsh_core::contrast_ratio(hsla_to_rgb(adjusted), hsla_to_rgb(dark_bg)) >= 4.45,
            "dark-on-dark foreground must be lifted to meet 4.5:1 WCAG AA floor"
        );

        let light_bg = rgb_to_hsla(RgbColor::new(245, 245, 245), 1.0);
        let pale_fg = rgb_to_hsla(RgbColor::new(210, 210, 210), 1.0);
        let adjusted_light = apply_minimum_contrast_hsla(pale_fg, light_bg, 7.0);
        assert!(
            pawsh_core::contrast_ratio(hsla_to_rgb(adjusted_light), hsla_to_rgb(light_bg)) >= 6.95,
            "light-on-light foreground must be darkened to meet 7.0:1 WCAG AAA floor"
        );

        // Already high-contrast themes (e.g. HC Dark white on black) remain untouched.
        let hc_dark = ResolvedTheme::core_high_contrast_dark_default();
        let untouched = apply_minimum_contrast_hsla(hc_dark.term_fg, hc_dark.term_bg, 7.0);
        assert_eq!(untouched, hc_dark.term_fg);
    }

    #[test]
    fn hybrid_tier1_tier2_emits_direct_ascii_on_neovim_split_indent_icon_cjk_rows() {
        let theme = ResolvedTheme::core_default();
        let mut cache: TerminalCanvasCache<String> = TerminalCanvasCache::new();
        let prep = HeadlessPanePrep::new();
        let mut shaper = RecordingShaper;

        // Row 0: Neovim git sign `▎`, indent guide `│`, ASCII Rust code with undercurl + strikeout,
        // and vertical split `│` -> ZERO OS text shaping calls!
        let mut r0 = vec![CompactCell::blank(); 32];
        r0[0].ch = '▎';
        r0[2].ch = '│';
        for (idx, ch) in "fn ok()".chars().enumerate() {
            r0[4 + idx].ch = ch;
            if idx < 2 {
                r0[4 + idx].flags = CellFlags::UNDERCURL;
            } else if (3..5).contains(&idx) {
                r0[4 + idx].flags = CellFlags::STRIKEOUT;
            }
        }
        r0[12].ch = '│';

        // Row 1: Nerd Font Rust icon (`\u{e7a8}`) + ASCII path + CJK comment -> ONLY 2 shape calls
        // (1 icon + 1 CJK wide segment; 0 for the ASCII text between them!).
        let mut r1 = vec![CompactCell::blank(); 32];
        r1[0].ch = '\u{e7a8}';
        for (idx, ch) in " main.rs ".chars().enumerate() {
            r1[1 + idx].ch = ch;
        }
        r1[10].ch = '中';
        r1[10].flags = CellFlags::WIDE_CHAR;
        r1[11].ch = ' ';
        r1[11].flags = CellFlags::WIDE_CHAR_SPACER;
        r1[12].ch = '文';
        r1[12].flags = CellFlags::WIDE_CHAR;
        r1[13].ch = ' ';
        r1[13].flags = CellFlags::WIDE_CHAR_SPACER;
        r1[14].ch = '!';

        let snap = TerminalSnapshot {
            size: TerminalSize::new(32, 2),
            rows: vec![make_row_from_cells(r0, 1), make_row_from_cells(r1, 1)].into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::ALT_SCREEN,
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 0b11,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let stats = cache.prepare_frame(
            &snap,
            2,
            &theme,
            &prep.fonts,
            prep.font_gen,
            true,
            true,
            None,
            &mut shaper,
        );
        assert_eq!(stats.tier2_builds, 2);
        // Row 0 = 0 shape calls; Row 1 = 2 shape calls (Nerd Font icon + batched "中文" CJK).
        assert_eq!(stats.shape_calls, 2);
        assert!(stats.ascii_glyphs >= 14);

        let CachedRowVisual::Shaped {
            ascii_glyphs: ag0,
            decorations: dec0,
            segments: seg0,
            vector_glyphs: vg0,
            ..
        } = cache.prepared_rows()[0].as_ref()
        else {
            panic!("expected Shaped row 0");
        };
        assert_eq!(seg0.len(), 0);
        assert_eq!(vg0.len(), 3);
        assert_eq!(ag0.len(), 6); // "fn" + "ok()" (space skipped)
        assert!(
            dec0.iter()
                .any(|d| d.kind == DecorationKind::Undercurl && d.start_col == 4 && d.end_col == 6)
        );
        assert!(
            dec0.iter()
                .any(|d| d.kind == DecorationKind::Strikeout && d.start_col == 7 && d.end_col == 9)
        );
        assert_eq!(
            visual_row_text(cache.prepared_rows()[0].as_ref(), 32),
            "▎ │ fn ok() │"
        );

        let CachedRowVisual::Shaped {
            ascii_glyphs: ag1,
            segments: seg1,
            ..
        } = cache.prepared_rows()[1].as_ref()
        else {
            panic!("expected Shaped row 1");
        };
        assert_eq!(seg1.len(), 2);
        assert_eq!((seg1[0].start_col, seg1[0].line.as_str()), (0, "\u{e7a8}"));
        assert_eq!((seg1[1].start_col, seg1[1].line.as_str()), (10, "中文"));
        assert_eq!(ag1.len(), 8); // "main.rs" (7) + "!" (1)
        assert_eq!(ag1.last().map(|g| (g.col, g.byte)), Some((14, b'!')));
    }
}
