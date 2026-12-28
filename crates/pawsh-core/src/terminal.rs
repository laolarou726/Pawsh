use crate::color::{ColorSpec, RgbColor};
use bitflags::bitflags;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Terminal grid dimensions in character cells and optional cell pixel geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub cell_width_px: u16,
    #[serde(default)]
    pub cell_height_px: u16,
}

impl TerminalSize {
    pub const fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            cell_width_px: 0,
            cell_height_px: 0,
        }
    }

    pub const fn with_cell_px(
        cols: u16,
        rows: u16,
        cell_width_px: u16,
        cell_height_px: u16,
    ) -> Self {
        Self {
            cols,
            rows,
            cell_width_px,
            cell_height_px,
        }
    }

    pub const fn pixel_width(self) -> u16 {
        self.cols.saturating_mul(self.cell_width_px)
    }

    pub const fn pixel_height(self) -> u16 {
        self.rows.saturating_mul(self.cell_height_px)
    }
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

bitflags! {
    /// Visual attribute flags for a single terminal cell.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct CellFlags: u16 {
        const BOLD                     = 1 << 0;
        const DIM                      = 1 << 1;
        const ITALIC                   = 1 << 2;
        const UNDERLINE                = 1 << 3;
        const DOUBLE_UNDERLINE         = 1 << 4;
        const UNDERCURL                = 1 << 5;
        const STRIKEOUT                = 1 << 6;
        const INVERSE                  = 1 << 7;
        const HIDDEN                   = 1 << 8;
        const BLINK                    = 1 << 9;
        const WIDE_CHAR                = 1 << 10;
        const WIDE_CHAR_SPACER         = 1 << 11;
        const LEADING_WIDE_CHAR_SPACER = 1 << 12;
        const HAS_ZEROWIDTH            = 1 << 13;
        const HAS_UNDERLINE_COLOR      = 1 << 14;
        const HAS_HYPERLINK            = 1 << 15;
    }
}

/// Compact 4-byte packed color specification for 16-byte [`CompactCell`] storage.
///
/// Bit layout:
/// - High byte (`24..32`): discriminant tag (`0 = DefaultFg`, `1 = DefaultBg`, `2 = Indexed`, `3 = Rgb`)
/// - Low 24 bits (`0..24`): palette index in low byte (`Indexed`) or `0xRRGGBB` (`Rgb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct PackedColor(u32);

impl PackedColor {
    pub const TAG_DEFAULT_FG: u8 = 0;
    pub const TAG_DEFAULT_BG: u8 = 1;
    pub const TAG_INDEXED: u8 = 2;
    pub const TAG_RGB: u8 = 3;

    pub const DEFAULT_FG: Self = Self((Self::TAG_DEFAULT_FG as u32) << 24);
    pub const DEFAULT_BG: Self = Self((Self::TAG_DEFAULT_BG as u32) << 24);

    #[inline]
    pub const fn indexed(index: u8) -> Self {
        Self(((Self::TAG_INDEXED as u32) << 24) | (index as u32))
    }

    #[inline]
    pub const fn rgb(color: RgbColor) -> Self {
        Self(((Self::TAG_RGB as u32) << 24) | color.to_u32())
    }

    #[inline]
    pub const fn from_spec(spec: ColorSpec) -> Self {
        match spec {
            ColorSpec::DefaultFg => Self::DEFAULT_FG,
            ColorSpec::DefaultBg => Self::DEFAULT_BG,
            ColorSpec::Indexed(idx) => Self::indexed(idx),
            ColorSpec::Rgb(rgb) => Self::rgb(rgb),
        }
    }

    #[inline]
    pub const fn to_spec(self) -> ColorSpec {
        match self.tag() {
            // TAG_DEFAULT_FG and any unrecognized tag fall through to `_`.
            Self::TAG_DEFAULT_BG => ColorSpec::DefaultBg,
            Self::TAG_INDEXED => ColorSpec::Indexed((self.0 & 0xFF) as u8),
            Self::TAG_RGB => ColorSpec::Rgb(RgbColor::from_u32(self.0 & 0x00FF_FFFF)),
            _ => ColorSpec::DefaultFg,
        }
    }

    #[inline]
    pub const fn tag(self) -> u8 {
        (self.0 >> 24) as u8
    }

    #[inline]
    pub const fn is_default_fg(self) -> bool {
        self.tag() == Self::TAG_DEFAULT_FG
    }

    #[inline]
    pub const fn is_default_bg(self) -> bool {
        self.tag() == Self::TAG_DEFAULT_BG
    }

    #[inline]
    pub const fn raw_bits(self) -> u32 {
        self.0
    }
}

impl Default for PackedColor {
    fn default() -> Self {
        Self::DEFAULT_FG
    }
}

impl From<ColorSpec> for PackedColor {
    #[inline]
    fn from(spec: ColorSpec) -> Self {
        Self::from_spec(spec)
    }
}

impl From<PackedColor> for ColorSpec {
    #[inline]
    fn from(packed: PackedColor) -> Self {
        packed.to_spec()
    }
}

/// Explicit OSC 8 hyperlink metadata stored sparsely inside [`CellExtra`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HyperlinkSpec {
    /// Optional explicit or emulator-assigned grouping identifier (`id=...`).
    pub id: Option<Arc<str>>,
    /// Target URI (e.g. `https://example.com`, `file:///path/to/file`).
    pub uri: Arc<str>,
}

impl HyperlinkSpec {
    /// Creates a [`HyperlinkSpec`] without an explicit grouping identifier.
    pub fn new(uri: impl Into<Arc<str>>) -> Self {
        Self {
            id: None,
            uri: uri.into(),
        }
    }

    /// Creates a [`HyperlinkSpec`] with an explicit grouping identifier and target URI.
    pub fn with_id(id: impl Into<Arc<str>>, uri: impl Into<Arc<str>>) -> Self {
        Self {
            id: Some(id.into()),
            uri: uri.into(),
        }
    }
}

/// Sparse side-table payload for rare cell attributes (combining/ZWJ graphemes, custom underline color, & OSC 8 hyperlinks).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellExtra {
    pub underline_color: Option<ColorSpec>,
    pub zerowidth: Option<Box<str>>,
    pub hyperlink: Option<HyperlinkSpec>,
}

/// Cache-dense 16-byte `Copy` terminal cell (4 cells per 64-byte cache line, zero drop glue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct CompactCell {
    pub ch: char,
    pub fg: PackedColor,
    pub bg: PackedColor,
    pub flags: CellFlags,
    /// Index into [`TerminalRow::extras`], or [`Self::NO_EXTRA`] (`u16::MAX`) when absent.
    pub extra_idx: u16,
}

const _: () = assert!(size_of::<CompactCell>() == 16);

impl CompactCell {
    pub const NO_EXTRA: u16 = u16::MAX;

    #[inline]
    pub const fn blank() -> Self {
        Self {
            ch: ' ',
            fg: PackedColor::DEFAULT_FG,
            bg: PackedColor::DEFAULT_BG,
            flags: CellFlags::empty(),
            extra_idx: Self::NO_EXTRA,
        }
    }

    #[inline]
    pub const fn has_extra(self) -> bool {
        self.extra_idx != Self::NO_EXTRA
    }

    /// Unpacks this compact cell together with an optional sparse [`CellExtra`] entry
    /// into an ergonomic owned [`TerminalCell`].
    pub fn unpack(self, extras: Option<&[CellExtra]>) -> TerminalCell {
        let extra = if self.extra_idx == Self::NO_EXTRA {
            None
        } else {
            extras.and_then(|slice| slice.get(self.extra_idx as usize))
        };
        TerminalCell {
            ch: self.ch,
            fg: self.fg.to_spec(),
            bg: self.bg.to_spec(),
            underline_color: extra.and_then(|e| e.underline_color),
            flags: self.flags,
            zerowidth: extra.and_then(|e| e.zerowidth.clone()),
            hyperlink: extra.and_then(|e| e.hyperlink.clone()),
        }
    }
}

impl Default for CompactCell {
    #[inline]
    fn default() -> Self {
        Self::blank()
    }
}

/// Ergonomic unpacked cell view (used by tests and inspection helpers; hot grids store [`CompactCell`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCell {
    pub ch: char,
    pub fg: ColorSpec,
    pub bg: ColorSpec,
    pub underline_color: Option<ColorSpec>,
    pub flags: CellFlags,
    /// Optional trailing zero-width combining codepoints (diacritics, ZWJ emoji).
    pub zerowidth: Option<Box<str>>,
    /// Optional explicit OSC 8 hyperlink metadata.
    pub hyperlink: Option<HyperlinkSpec>,
}

impl Default for TerminalCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: ColorSpec::DefaultFg,
            bg: ColorSpec::DefaultBg,
            underline_color: None,
            flags: CellFlags::empty(),
            zerowidth: None,
            hyperlink: None,
        }
    }
}

bitflags! {
    /// Precomputed per-row fast-path classification flags populated once during snapshot sync.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct RowFlags: u8 {
        /// Every visible cell is printable ASCII (`0x20..=0x7E`) with no wide/icon/zerowidth chars.
        const ASCII_ONLY       = 1 << 0;
        /// Row contains at least one wide CJK/emoji cell, spacer, or PUA/Nerd Font icon glyph.
        const HAS_WIDE_OR_ICON = 1 << 1;
        /// Row contains at least one cell with combining/ZWJ zero-width codepoints.
        const HAS_ZEROWIDTH    = 1 << 2;
        /// Row contains at least one cell with an explicit non-default background or inverse video.
        const HAS_EXPLICIT_BG  = 1 << 3;
        /// Row contains underline, double-underline, undercurl, or strikeout decorations.
        const HAS_DECORATIONS  = 1 << 4;
        /// Row contains at least one cell with an explicit OSC 8 hyperlink.
        const HAS_HYPERLINKS   = 1 << 5;
    }
}

/// Immutable copy-on-write row inside a [`TerminalSnapshot`].
///
/// Unchanged rows retain their exact `Arc<TerminalRow>`, `generation`, and `content_hash`
/// across frames so both engine sync and GPU canvas shaping skip undamaged lines in O(1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRow {
    /// Monotonic generation counter bumped ONLY when this row was damaged.
    pub generation: u64,
    /// Fast streaming content hash of cells + extras (enables scroll-shift LRU cache hits).
    pub content_hash: u64,
    /// Row cells (`len == cols`), 16 bytes each.
    pub cells: Box<[CompactCell]>,
    /// Sparse side-table for cells with `extra_idx != CompactCell::NO_EXTRA` (`None` for >99% of rows).
    pub extras: Option<Box<[CellExtra]>>,
    /// Index of the rightmost visible/decorated cell, or `None` if the row is completely blank.
    pub last_visible_col: Option<u16>,
    /// Precomputed fast-path flags eliminating redundant canvas pre-scans.
    pub row_flags: RowFlags,
    /// Unix epoch timestamp in milliseconds recorded when output was written to this line
    /// (`0` when untouched/blank or inside the alternate screen buffer).
    ///
    /// Deliberately excluded from [`Self::content_hash`] so timestamp updates never invalidate
    /// downstream Tier-1/Tier-2 text shaping LRU caches.
    pub timestamp_unix_ms: u64,
}

impl TerminalRow {
    /// Allocates a blank ASCII-only row of `cols` default cells stamped with `generation`.
    pub fn blank(cols: usize, generation: u64) -> Self {
        Self {
            generation,
            content_hash: cols as u64,
            cells: vec![CompactCell::blank(); cols].into_boxed_slice(),
            extras: None,
            last_visible_col: None,
            row_flags: RowFlags::ASCII_ONLY,
            timestamp_unix_ms: 0,
        }
    }

    #[inline]
    pub fn cell(&self, col: usize) -> Option<&CompactCell> {
        self.cells.get(col)
    }

    #[inline]
    pub fn extra(&self, extra_idx: u16) -> Option<&CellExtra> {
        if extra_idx == CompactCell::NO_EXTRA {
            return None;
        }
        self.extras
            .as_deref()
            .and_then(|slice| slice.get(extra_idx as usize))
    }

    #[inline]
    pub fn unpacked_cell(&self, col: usize) -> Option<TerminalCell> {
        self.cells
            .get(col)
            .map(|c| c.unpack(self.extras.as_deref()))
    }

    /// Returns the explicit OSC 8 [`HyperlinkSpec`] attached to `col`, if any.
    #[inline]
    pub fn hyperlink_at(&self, col: usize) -> Option<&HyperlinkSpec> {
        if !self.row_flags.contains(RowFlags::HAS_HYPERLINKS) {
            return None;
        }
        let cell = self.cells.get(col)?;
        if !cell.flags.contains(CellFlags::HAS_HYPERLINK) {
            return None;
        }
        self.extra(cell.extra_idx)?.hyperlink.as_ref()
    }

    /// Returns the contiguous half-open column span `[start_col, end_col)` and [`HyperlinkSpec`]
    /// for the explicit OSC 8 hyperlink covering `col`, if any.
    pub fn hyperlink_span_at(&self, col: usize) -> Option<(usize, usize, &HyperlinkSpec)> {
        let target = self.hyperlink_at(col)?;
        let mut start = col;
        while start > 0 && self.hyperlink_at(start - 1) == Some(target) {
            start -= 1;
        }
        let mut end = col + 1;
        while end < self.cells.len() && self.hyperlink_at(end) == Some(target) {
            end += 1;
        }
        Some((start, end, target))
    }
}

/// Cursor rendering shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    #[default]
    Block,
    Beam,
    Underline,
    HollowBlock,
    Hidden,
}

/// Configurable cursor blink animation curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorBlinkStyle {
    /// Always visible (`opacity = 1.0`) with zero timer wakeups (`0` idle CPU).
    Solid,
    /// Classic square-wave binary on/off blink (`1.0` / `0.0`).
    #[default]
    StepBlink,
    /// Smooth 30fps cosine fade (`1.0 -> 0.0 -> 1.0`, holds solid briefly at peak).
    SmoothFade,
    /// Gentle 30fps sine breathing pulse (`0.20..=1.0`, never fully disappears).
    Pulse,
}

impl CursorBlinkStyle {
    pub const ALL: [Self; 4] = [Self::Solid, Self::StepBlink, Self::SmoothFade, Self::Pulse];

    /// Minimum supported cursor blink half-period in milliseconds.
    pub const MIN_PERIOD_MS: u32 = 200;
    /// Maximum supported cursor blink half-period in milliseconds.
    pub const MAX_PERIOD_MS: u32 = 1500;
    /// Default cursor blink half-period in milliseconds (`530ms`).
    pub const DEFAULT_PERIOD_MS: u32 = 530;

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::StepBlink => "Blink",
            Self::SmoothFade => "Fade",
            Self::Pulse => "Pulse",
        }
    }

    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Solid => "core.cursor.blink.solid",
            Self::StepBlink => "core.cursor.blink.step_blink",
            Self::SmoothFade => "core.cursor.blink.smooth_fade",
            Self::Pulse => "core.cursor.blink.pulse",
        }
    }

    /// Returns `false` only for [`Self::Solid`].
    #[inline]
    pub const fn is_blinking(self) -> bool {
        !matches!(self, Self::Solid)
    }

    /// Returns the optimal GPUI repaint timer interval for this blink style (`None` for [`Self::Solid`]).
    #[inline]
    pub const fn tick_interval(self, period_ms: u32) -> Option<Duration> {
        let clamped = if period_ms < Self::MIN_PERIOD_MS {
            Self::MIN_PERIOD_MS
        } else if period_ms > Self::MAX_PERIOD_MS {
            Self::MAX_PERIOD_MS
        } else {
            period_ms
        };
        match self {
            Self::Solid => None,
            Self::StepBlink => Some(Duration::from_millis(clamped as u64)),
            Self::SmoothFade | Self::Pulse => Some(Duration::from_millis(33)),
        }
    }

    /// Evaluates cursor opacity in `0.0..=1.0` at `phase_secs` elapsed since the last keypress.
    ///
    /// Always locks solid (`1.0`) when `reduce_motion` is active or `self == Self::Solid`.
    #[inline]
    pub fn opacity_at(self, phase_secs: f32, period_ms: u32, reduce_motion: bool) -> f32 {
        if reduce_motion || matches!(self, Self::Solid) {
            return 1.0;
        }
        let half_period =
            (period_ms.clamp(Self::MIN_PERIOD_MS, Self::MAX_PERIOD_MS) as f32) / 1000.0;
        let t = phase_secs.max(0.0);
        match self {
            Self::Solid => 1.0,
            Self::StepBlink => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "t >= 0.0 and half_period >= 0.1s, so floor(t / half_period) is non-negative and truncates to a blink phase slot"
                )]
                let slot = (t / half_period).floor() as u64;
                if slot.is_multiple_of(2) { 1.0 } else { 0.0 }
            }
            Self::SmoothFade => {
                let full_period = half_period * 2.0;
                let cycle_pos = (t % full_period) / full_period;
                if cycle_pos < 0.20 {
                    1.0
                } else {
                    let u = (cycle_pos - 0.20) / 0.80;
                    f32::midpoint(1.0, (u * std::f32::consts::TAU).cos())
                }
            }
            Self::Pulse => {
                let wave = f32::midpoint(1.0, (t * std::f32::consts::PI / half_period).cos());
                (0.20 + 0.80 * wave).clamp(0.20, 1.0)
            }
        }
    }
}

/// Stable identifier for a semantic shell command block (OSC 133).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct CommandBlockId(pub u64);

impl fmt::Display for CommandBlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Parsed OSC 133 FinalTerm / Shell Integration semantic prompt marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Osc133Marker {
    /// `OSC 133 ; A ST` — Prompt start.
    PromptStart,
    /// `OSC 133 ; B ST` — Command input start (end of prompt).
    CommandStart,
    /// `OSC 133 ; C ST` — Command execution / output start.
    CommandExecuted,
    /// `OSC 133 ; D [; exit_code] ST` — Command finished with optional exit code.
    CommandFinished { exit_code: Option<i32> },
}

/// Lifecycle state of an OSC 133 [`CommandBlock`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CommandBlockState {
    #[default]
    Prompting,
    Running,
    Finished {
        exit_code: Option<i32>,
    },
}

/// Full semantic command block metadata tracked by `pawsh-term` via OSC 133 A/B/C/D.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBlock {
    pub id: CommandBlockId,
    pub prompt_start_abs_line: u64,
    pub command_start_abs_line: u64,
    pub command_start_col: u16,
    pub output_start_abs_line: Option<u64>,
    pub end_abs_line: Option<u64>,
    pub command_text: String,
    pub cwd: Option<String>,
    pub state: CommandBlockState,
    pub started_at_unix_ms: u64,
    pub finished_at_unix_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub collapsed: bool,
}

/// Lightweight viewport-projected command block descriptor embedded in [`TerminalSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlockVisualSpan {
    pub id: CommandBlockId,
    /// Top visible viewport row index occupied by this block.
    pub start_row: u16,
    /// Bottom inclusive visible viewport row index occupied by this block.
    pub end_row: u16,
    pub state: CommandBlockState,
    pub duration_ms: Option<u64>,
    pub started_at_unix_ms: u64,
    pub collapsed: bool,
    /// Number of hidden output rows when `collapsed == true`.
    pub hidden_lines: u32,
    pub command_preview: Arc<str>,
    /// True when the block's prompt header scrolled above the visible viewport top.
    pub clipped_top: bool,
    /// True when the block's prompt header sits on the top overscan row (`abs_top_line - 1`).
    pub header_in_overscan_top: bool,
    /// True when the block extends below the visible viewport bottom.
    pub clipped_bottom: bool,
}

/// Compact status of an OSC 133 prompt mark for scrollbar and minimap tick rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PromptMarkStatus {
    /// Active or unexecuted prompt (OSC 133 A/B, or finished without exit code).
    #[default]
    Neutral = 0,
    /// Currently executing command (OSC 133 C received, awaiting D).
    Running = 1,
    /// Completed with exit code `0`.
    Success = 2,
    /// Completed with a non-zero exit code.
    Failed = 3,
}

impl PromptMarkStatus {
    /// Visual precedence when multiple prompt marks share a single pixel bucket
    /// (`Failed > Running > Success > Neutral`).
    #[inline]
    pub const fn priority(self) -> u8 {
        match self {
            Self::Neutral => 0,
            Self::Success => 1,
            Self::Running => 2,
            Self::Failed => 3,
        }
    }
}

/// Compact OSC 133 prompt mark coordinate and execution status for scrollbar/minimap ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PromptMark {
    pub abs_line: u64,
    pub status: PromptMarkStatus,
}

/// Returns a shared static empty `Arc<[PromptMark]>` (0 allocations on sessions without OSC 133).
#[inline]
pub fn empty_prompt_marks() -> Arc<[PromptMark]> {
    static EMPTY: OnceLock<Arc<[PromptMark]>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::from(Vec::<PromptMark>::new())))
}

/// Returns a shared static empty `Arc<[CommandBlockVisualSpan]>` (0 allocations on snapshots with no blocks).
#[inline]
pub fn empty_visible_blocks() -> Arc<[CommandBlockVisualSpan]> {
    static EMPTY: OnceLock<Arc<[CommandBlockVisualSpan]>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::from(Vec::<CommandBlockVisualSpan>::new())))
}

/// Current visible cursor state within the terminal viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorState {
    pub col: usize,
    pub row: usize,
    pub shape: CursorShape,
    pub visible: bool,
}

/// Coordinate inside the terminal grid or scrollback buffer.
///
/// `line == 0` is the top row of the live grid; negative values address scrollback history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SelectionPoint {
    pub line: i32,
    pub col: usize,
}

/// Active text selection range inside a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSelection {
    pub start: SelectionPoint,
    pub end: SelectionPoint,
    pub block: bool,
}

impl TerminalSelection {
    /// Returns `(min_point, max_point)` in grid reading order.
    pub fn ordered(&self) -> (SelectionPoint, SelectionPoint) {
        if self.start <= self.end {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }
}

bitflags! {
    /// Active DEC/xterm terminal modes relevant to rendering and input encoding.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct TerminalModeFlags: u32 {
        const SHOW_CURSOR        = 1 << 0;
        const APP_CURSOR         = 1 << 1;
        const APP_KEYPAD         = 1 << 2;
        const ALT_SCREEN         = 1 << 3;
        const BRACKETED_PASTE    = 1 << 4;
        const FOCUS_IN_OUT       = 1 << 5;
        const MOUSE_REPORT_CLICK = 1 << 6;
        const MOUSE_DRAG         = 1 << 7;
        const MOUSE_MOTION       = 1 << 8;
        const SGR_MOUSE          = 1 << 9;
        const LINE_WRAP          = 1 << 10;
        const ORIGIN_MODE        = 1 << 11;
        const VI_MODE            = 1 << 12;
        const KITTY_DISAMBIGUATE_ESC_CODES = 1 << 13;
        const KITTY_REPORT_EVENT_TYPES     = 1 << 14;
        const KITTY_REPORT_ALTERNATE_KEYS  = 1 << 15;
        const KITTY_REPORT_ALL_KEYS_AS_ESC = 1 << 16;
        const KITTY_REPORT_ASSOCIATED_TEXT = 1 << 17;
        const MODIFY_OTHER_KEYS_1          = 1 << 18;
        const MODIFY_OTHER_KEYS_2          = 1 << 19;
        const SYNCHRONIZED_OUTPUT          = 1 << 20;
        const HAS_INLINE_GRAPHICS          = 1 << 21;
        /// DECSET `?1016h`: SGR-Pixel mouse reporting (`\x1b[<btn;px_x;px_yM` / `m`).
        const SGR_PIXEL_MOUSE              = 1 << 22;
        /// DECSET `?1005h`: UTF-8 extended mouse coordinate reporting.
        const UTF8_MOUSE                   = 1 << 23;
    }
}

/// Column width policy for Unicode East Asian Ambiguous characters (e.g. `α`, `─`, `★`, `…`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousWidth {
    /// Treat East Asian Ambiguous codepoints as 1 column wide (standard Western/UTF-8 default).
    #[default]
    Narrow,
    /// Treat East Asian Ambiguous codepoints as 2 columns wide (traditional CJK terminal behavior).
    Wide,
}

impl AmbiguousWidth {
    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Narrow => 0,
            Self::Wide => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Wide,
            _ => Self::Narrow,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Narrow => "narrow",
            Self::Wide => "wide",
        }
    }

    #[inline]
    pub const fn is_wide(self) -> bool {
        matches!(self, Self::Wide)
    }
}

bitflags! {
    /// Kitty Keyboard Protocol progressive enhancement flags (`CSI > flags u`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct KittyKeyboardFlags: u8 {
        /// Bit 1: Disambiguate escape codes (`Esc`, `Ctrl+key`, modified `Enter`/`Tab`/`Backspace`).
        const DISAMBIGUATE_ESC_CODES = 1 << 0;
        /// Bit 2: Report key repeat (`:2`) and key release (`:3`) event types.
        const REPORT_EVENT_TYPES     = 1 << 1;
        /// Bit 4: Report shifted and base-layout alternate key codepoints.
        const REPORT_ALTERNATE_KEYS  = 1 << 2;
        /// Bit 8: Report all keys (including plain printable keys) as CSI escape codes.
        const REPORT_ALL_KEYS_AS_ESC = 1 << 3;
        /// Bit 16: Report associated generated UTF-8 text codepoints.
        const REPORT_ASSOCIATED_TEXT = 1 << 4;
    }
}

/// Xterm `modifyOtherKeys` resource mode (`CSI > 4 ; mode m`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum ModifyOtherKeysMode {
    /// Disabled (`CSI > 4 ; 0 m` or `CSI > 4 m`).
    #[default]
    Disabled = 0,
    /// Enabled except for keys with well-defined legacy encodings (`CSI > 4 ; 1 m`).
    ExceptWellDefined = 1,
    /// Enabled for all modified keys (`CSI > 4 ; 2 m`).
    All = 2,
}

/// Physical key lifecycle event kind used by Kitty Keyboard Protocol (`REPORT_EVENT_TYPES`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum KeyEventKind {
    #[default]
    Press = 1,
    Repeat = 2,
    Release = 3,
}

/// Target clipboard buffer for OSC 52 operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardTarget {
    /// System clipboard (`c`).
    #[default]
    Clipboard,
    /// Primary / X11 selection buffer (`p` / `s`).
    Selection,
}

/// Structured OSC 52 clipboard read request emitted when a terminal program queries `OSC 52 ; <target> ; ? ST`.
///
/// The engine never reads the host clipboard directly; instead, the app layer inspects the
/// configured `disabled | prompt | allow` policy and, if permitted, calls [`Self::format_response`]
/// to produce the exact wire-formatted OSC 52 reply bytes for PTY writeback.
#[derive(Clone)]
pub struct ClipboardLoadRequest {
    pub id: u64,
    pub target: ClipboardTarget,
    formatter: Arc<dyn Fn(&str) -> String + Send + Sync>,
}

impl ClipboardLoadRequest {
    /// Creates a new [`ClipboardLoadRequest`] with an engine-provided OSC 52 response formatter.
    pub fn new(
        id: u64,
        target: ClipboardTarget,
        formatter: Arc<dyn Fn(&str) -> String + Send + Sync>,
    ) -> Self {
        Self {
            id,
            target,
            formatter,
        }
    }

    /// Formats `clipboard_text` into the exact OSC 52 reply escape sequence bytes expected by the requester.
    pub fn format_response(&self, clipboard_text: &str) -> Vec<u8> {
        (self.formatter)(clipboard_text).into_bytes()
    }
}

impl fmt::Debug for ClipboardLoadRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipboardLoadRequest")
            .field("id", &self.id)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

/// Progress indicator state reported via `OSC 9 ; 4 ; <state> [; <progress>] ST`
/// (ConEmu / Windows Terminal / Ghostty convention).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TerminalProgressState {
    /// `0` — Progress bar removed / hidden.
    #[default]
    Hidden = 0,
    /// `1` — Normal determinate progress (`0..=100`).
    Normal = 1,
    /// `2` — Error state (red progress bar).
    Error = 2,
    /// `3` — Indeterminate / pulsing progress.
    Indeterminate = 3,
    /// `4` — Paused / warning state.
    Paused = 4,
}

impl TerminalProgressState {
    /// Converts a raw OSC 9;4 numeric state code (`0..=4`) into [`Self`].
    #[inline]
    pub const fn from_osc_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Hidden),
            1 => Some(Self::Normal),
            2 => Some(Self::Error),
            3 => Some(Self::Indeterminate),
            4 => Some(Self::Paused),
            _ => None,
        }
    }

    /// Returns the bilingual i18n key describing this progress state.
    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Hidden => "core.progress.hidden",
            Self::Normal => "core.progress.normal",
            Self::Error => "core.progress.error",
            Self::Indeterminate => "core.progress.indeterminate",
            Self::Paused => "core.progress.paused",
        }
    }
}

/// Structured terminal task progress reported via `OSC 9;4`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalProgress {
    pub state: TerminalProgressState,
    /// Optional completion percentage clamped to `0..=100`.
    pub progress: Option<u8>,
}

impl TerminalProgress {
    pub const HIDDEN: Self = Self {
        state: TerminalProgressState::Hidden,
        progress: None,
    };

    #[inline]
    pub const fn new(state: TerminalProgressState, progress: Option<u8>) -> Self {
        let clamped = match (state, progress) {
            (TerminalProgressState::Hidden | TerminalProgressState::Indeterminate, _) => None,
            (_, Some(p)) if p > 100 => Some(100),
            (_, p) => p,
        };
        Self {
            state,
            progress: clamped,
        }
    }

    #[inline]
    pub const fn is_active(self) -> bool {
        !matches!(self.state, TerminalProgressState::Hidden)
    }

    /// Packs this progress value into a single `u16` for lock-free atomic mirroring.
    #[inline]
    pub const fn to_packed_u16(self) -> u16 {
        let state_bits = (self.state as u16) << 8;
        let pct_bits = match self.progress {
            Some(p) => (p as u16) & 0x7F,
            None => 0xFF,
        };
        state_bits | pct_bits
    }

    /// Unpacks a value produced by [`Self::to_packed_u16`].
    #[inline]
    pub const fn from_packed_u16(packed: u16) -> Self {
        let state = match TerminalProgressState::from_osc_code((packed >> 8) as u8) {
            Some(s) => s,
            None => TerminalProgressState::Hidden,
        };
        let low = (packed & 0xFF) as u8;
        let progress = if low == 0xFF { None } else { Some(low) };
        Self::new(state, progress)
    }
}

/// Source protocol of an in-band terminal desktop notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationProtocol {
    /// iTerm2 / ConEmu `OSC 9 ; <message> ST`.
    Osc9,
    /// Kitty Desktop Notification Protocol `OSC 99 ; <params> ; <payload> ST`.
    Osc99,
    /// rxvt-unicode / VTE / Ghostty `OSC 777 ; notify ; <title> ; <body> ST`.
    Osc777,
}

/// Urgency level of a terminal desktop notification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum TerminalNotificationUrgency {
    Low = 0,
    #[default]
    Normal = 1,
    Critical = 2,
}

/// Structured desktop notification parsed from OSC 9, OSC 99, or OSC 777.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TerminalNotification {
    pub protocol: NotificationProtocol,
    /// Optional notification identifier (e.g. Kitty OSC 99 `i=<id>`).
    pub id: Option<String>,
    /// Optional notification title (e.g. OSC 777 title or OSC 99 `p=title`).
    pub title: Option<String>,
    /// Notification body text.
    pub body: String,
    pub urgency: TerminalNotificationUrgency,
    /// Optional focus/occasion filter from OSC 99 `o=always|unfocused|invisible`.
    pub occasion: Option<String>,
}

/// Immutable, row-shared point-in-time snapshot of the visible terminal grid for GPUI rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub size: TerminalSize,
    /// Copy-on-write row slices (`len == size.rows as usize`).
    pub rows: Arc<[Arc<TerminalRow>]>,
    pub cursor: CursorState,
    /// Number of lines currently scrolled up into scrollback (`0` = live bottom).
    pub display_offset: usize,
    /// Total scrollback history lines currently retained above the viewport.
    pub history_size: usize,
    pub selection: Option<TerminalSelection>,
    pub mode: TerminalModeFlags,
    pub title: Option<Arc<str>>,
    /// Monotonically increasing revision counter for cheap dirty detection.
    pub generation: u64,
    /// Bitmask of damaged viewport rows `0..64` since the previous snapshot (`u64::MAX` for full/tall grids).
    pub damaged_rows_hint: u64,
    /// Monotonic absolute line coordinate corresponding to `rows[0]`.
    pub abs_top_line: u64,
    /// Latest working directory reported via OSC 7, if available.
    pub cwd: Option<Arc<str>>,
    /// Viewport-projected OSC 133 command blocks (shared empty `Arc` when none exist -> 0 allocs).
    pub visible_blocks: Arc<[CommandBlockVisualSpan]>,
    /// All retained OSC 133 prompt mark coordinates and statuses (shared empty `Arc` when none exist).
    pub prompt_marks: Arc<[PromptMark]>,
}

impl TerminalSnapshot {
    /// Creates an empty blank snapshot of default dimensions (`80×24`).
    pub fn empty() -> Self {
        Self::blank(TerminalSize::default())
    }

    /// Creates an empty blank snapshot of the given dimensions sharing one blank row template.
    pub fn blank(size: TerminalSize) -> Self {
        let blank_row = Arc::new(TerminalRow::blank(size.cols as usize, 0));
        let rows: Vec<Arc<TerminalRow>> = (0..size.rows as usize)
            .map(|_| Arc::clone(&blank_row))
            .collect();
        Self {
            size,
            rows: Arc::from(rows),
            cursor: CursorState {
                col: 0,
                row: 0,
                shape: CursorShape::Block,
                visible: true,
            },
            display_offset: 0,
            history_size: 0,
            selection: None,
            mode: TerminalModeFlags::SHOW_CURSOR | TerminalModeFlags::LINE_WRAP,
            title: None,
            generation: 0,
            damaged_rows_hint: u64::MAX,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: empty_visible_blocks(),
            prompt_marks: empty_prompt_marks(),
        }
    }

    #[inline]
    pub fn row(&self, row: usize) -> Option<&Arc<TerminalRow>> {
        self.rows.get(row)
    }

    #[inline]
    pub fn row_cells(&self, row: usize) -> &[CompactCell] {
        self.rows.get(row).map_or(&[], |r| &r.cells)
    }

    #[inline]
    pub fn cell_at(&self, col: usize, row: usize) -> Option<&CompactCell> {
        self.rows.get(row).and_then(|r| r.cell(col))
    }

    #[inline]
    pub fn row_extra(&self, row: usize, extra_idx: u16) -> Option<&CellExtra> {
        self.rows.get(row).and_then(|r| r.extra(extra_idx))
    }

    #[inline]
    pub fn unpacked_cell_at(&self, col: usize, row: usize) -> Option<TerminalCell> {
        self.rows.get(row).and_then(|r| r.unpacked_cell(col))
    }

    /// Returns the explicit OSC 8 [`HyperlinkSpec`] at viewport `(col, row)`, if any.
    #[inline]
    pub fn hyperlink_at(&self, col: usize, row: usize) -> Option<&HyperlinkSpec> {
        self.rows.get(row).and_then(|r| r.hyperlink_at(col))
    }
}

bitflags! {
    /// Keyboard modifier flags for terminal input encoding.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Modifiers: u8 {
        const SHIFT = 1 << 0;
        const CTRL  = 1 << 1;
        const ALT   = 1 << 2;
        const SUPER = 1 << 3;
    }
}

/// Logical key identifiers translated into VT/xterm escape sequences by `pawsh-term`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
}

/// Mouse button for terminal mouse reporting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// Kind of pointer event forwarded to mouse-aware terminal programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEventKind {
    Press,
    Release,
    Drag,
    Move,
}

/// Extended keyboard event supporting Kitty Keyboard Protocol progressive enhancements
/// (repeat/release event types, shifted/base-layout alternate keys, and associated text).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TerminalKeyEvent {
    pub code: KeyCode,
    pub modifiers: Modifiers,
    pub kind: KeyEventKind,
    /// Shifted codepoint when Shift produces an alternate key (e.g. `'A'`, `'!'`).
    pub shifted_key: Option<char>,
    /// Base-layout codepoint (e.g. US QWERTY equivalent on non-Latin keyboard layouts).
    pub base_layout_key: Option<char>,
    /// Associated UTF-8 text generated by the keypress (for `REPORT_ASSOCIATED_TEXT`).
    pub text: Option<String>,
}

impl TerminalKeyEvent {
    /// Creates a standard key press event with no alternate key or associated text metadata.
    pub const fn press(code: KeyCode, modifiers: Modifiers) -> Self {
        Self {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            shifted_key: None,
            base_layout_key: None,
            text: None,
        }
    }

    pub const fn with_kind(mut self, kind: KeyEventKind) -> Self {
        self.kind = kind;
        self
    }

    pub const fn with_shifted_key(mut self, shifted: char) -> Self {
        self.shifted_key = Some(shifted);
        self
    }

    pub const fn with_base_layout_key(mut self, base: char) -> Self {
        self.base_layout_key = Some(base);
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }
}

/// Structured input event sent from the UI canvas toward `TerminalEngine` / `SessionTransport`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalInputEvent {
    Key {
        code: KeyCode,
        modifiers: Modifiers,
    },
    /// Extended key event supporting Kitty Keyboard Protocol event types, alternate keys, and text.
    KeyEvent(TerminalKeyEvent),
    Text(String),
    Paste(String),
    RawBytes(Vec<u8>),
    Mouse {
        kind: MouseEventKind,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        modifiers: Modifiers,
        /// Optional exact pixel coordinates `(x, y)` relative to the terminal grid origin
        /// for DECSET 1016 (`SGR_PIXEL_MOUSE`) reporting.
        pixel: Option<(u16, u16)>,
    },
    FocusChanged(bool),
    Resize(TerminalSize),
}

/// Pure-data search query parameters shared between `pawsh-term`, Core, and search plugins.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchQuery {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

impl SearchQuery {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pattern.is_empty()
    }
}

/// Single terminal match span addressed by monotonic absolute line and column range.
///
/// For single-row matches `end_abs_line == abs_line` and the match occupies `[start_col, end_col)`.
/// For soft-wrapped multi-row matches `end_abs_line > abs_line`:
/// - `abs_line` highlights `[start_col, line_cols)`
/// - intermediate lines `abs_line < r < end_abs_line` highlight `[0, line_cols)`
/// - `end_abs_line` highlights `[0, end_col)`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SearchMatch {
    pub abs_line: u64,
    pub start_col: u16,
    #[serde(default)]
    pub end_abs_line: u64,
    pub end_col: u16,
}

impl SearchMatch {
    /// Creates a match contained within a single physical row.
    #[inline]
    pub const fn single_line(abs_line: u64, start_col: u16, end_col: u16) -> Self {
        Self {
            abs_line,
            start_col,
            end_abs_line: abs_line,
            end_col,
        }
    }

    /// Creates a match spanning one or more consecutive soft-wrapped physical rows.
    #[inline]
    pub const fn spanning(
        start_abs_line: u64,
        start_col: u16,
        end_abs_line: u64,
        end_col: u16,
    ) -> Self {
        let clamped_end = if end_abs_line < start_abs_line {
            start_abs_line
        } else {
            end_abs_line
        };
        Self {
            abs_line: start_abs_line,
            start_col,
            end_abs_line: clamped_end,
            end_col,
        }
    }

    /// Returns the inclusive ending absolute line (never less than [`Self::abs_line`]).
    #[inline]
    pub const fn effective_end_abs_line(&self) -> u64 {
        if self.end_abs_line < self.abs_line {
            self.abs_line
        } else {
            self.end_abs_line
        }
    }

    /// Returns the half-open column span `[col_start, col_end)` highlighted by this match on
    /// physical row `abs_line` (clamped to `line_cols`), or `None` if this match does not intersect
    /// `abs_line`.
    #[inline]
    pub const fn col_range_on_line(&self, abs_line: u64, line_cols: u16) -> Option<(u16, u16)> {
        let end_line = self.effective_end_abs_line();
        if abs_line < self.abs_line || abs_line > end_line || line_cols == 0 {
            return None;
        }
        let raw_start = if abs_line == self.abs_line {
            self.start_col
        } else {
            0
        };
        let start = if raw_start > line_cols {
            line_cols
        } else {
            raw_start
        };
        let raw_end = if abs_line == end_line {
            self.end_col
        } else {
            line_cols
        };
        let end = if raw_end > line_cols {
            line_cols
        } else {
            raw_end
        };
        if start >= line_cols {
            return None;
        }
        let clamped_end = if end <= start {
            if start < line_cols { start + 1 } else { start }
        } else {
            end
        };
        if clamped_end > start {
            Some((start, clamped_end))
        } else {
            None
        }
    }
}

/// Immutable per-session search result snapshot shared across `TerminalCanvas`, search UI, and minimap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchMatchSnapshot {
    pub query: SearchQuery,
    pub matches: Arc<[SearchMatch]>,
    pub active_index: Option<usize>,
    pub capped: bool,
    pub generation: u64,
    pub error: Option<String>,
}

impl SearchMatchSnapshot {
    pub fn empty(query: SearchQuery, generation: u64) -> Self {
        Self {
            query,
            matches: Arc::from([]),
            active_index: None,
            capped: false,
            generation,
            error: None,
        }
    }

    #[inline]
    pub fn active_match(&self) -> Option<SearchMatch> {
        self.active_index
            .and_then(|idx| self.matches.get(idx).copied())
    }
}

/// Maximum number of per-row horizontal colored runs stored inside a [`MinimapBucket`].
pub const MAX_MINIMAP_RUNS: usize = 12;

/// [`MinimapRun::flags`] bit: run represents bold foreground text.
pub const MINIMAP_RUN_BOLD: u8 = 1 << 0;
/// [`MinimapRun::flags`] bit: run represents dim/faint foreground text.
pub const MINIMAP_RUN_DIM: u8 = 1 << 1;
/// [`MinimapRun::flags`] bit: run represents a background-only highlight (no visible glyph).
pub const MINIMAP_RUN_BG_ONLY: u8 = 1 << 2;

/// Compact 8-byte horizontal color segment inside a [`MinimapBucket`] (`[start_bin, end_bin)` in `0..=64`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct MinimapRun {
    pub start_bin: u8,
    pub end_bin: u8,
    pub flags: u8,
    _pad: u8,
    pub color: PackedColor,
}

const _: () = assert!(size_of::<MinimapRun>() == 8);

impl MinimapRun {
    #[inline]
    pub const fn new(start_bin: u8, end_bin: u8, color: PackedColor, flags: u8) -> Self {
        Self {
            start_bin,
            end_bin,
            flags,
            _pad: 0,
            color,
        }
    }

    #[inline]
    pub const fn is_bold(self) -> bool {
        (self.flags & MINIMAP_RUN_BOLD) != 0
    }

    #[inline]
    pub const fn is_dim(self) -> bool {
        (self.flags & MINIMAP_RUN_DIM) != 0
    }

    #[inline]
    pub const fn is_bg_only(self) -> bool {
        (self.flags & MINIMAP_RUN_BG_ONLY) != 0
    }

    #[inline]
    pub const fn bin_len(self) -> u8 {
        self.end_bin.saturating_sub(self.start_bin)
    }
}

/// Strided terminal line summary bucket for GPU minimap rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MinimapBucket {
    pub abs_line: u64,
    pub occupancy_mask: u64,
    pub dominant_color: Option<RgbColor>,
    pub has_content: bool,
    pub run_count: u8,
    pub runs: [MinimapRun; MAX_MINIMAP_RUNS],
}

impl Default for MinimapBucket {
    fn default() -> Self {
        Self {
            abs_line: 0,
            occupancy_mask: 0,
            dominant_color: None,
            has_content: false,
            run_count: 0,
            runs: [MinimapRun::default(); MAX_MINIMAP_RUNS],
        }
    }
}

impl MinimapBucket {
    #[inline]
    pub fn runs(&self) -> &[MinimapRun] {
        &self.runs[..(self.run_count as usize).min(MAX_MINIMAP_RUNS)]
    }
}

/// Immutable strided minimap snapshot cached per `(generation, max_buckets)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinimapSnapshot {
    pub total_lines: usize,
    pub history_size: usize,
    pub screen_rows: usize,
    pub abs_top_history_line: u64,
    pub buckets: Arc<[MinimapBucket]>,
    pub prompt_marks: Arc<[PromptMark]>,
    pub generation: u64,
}

impl Default for MinimapSnapshot {
    fn default() -> Self {
        Self {
            total_lines: 0,
            history_size: 0,
            screen_rows: 0,
            abs_top_history_line: 0,
            buckets: Arc::from([]),
            prompt_marks: empty_prompt_marks(),
            generation: 0,
        }
    }
}

/// Right-rail terminal scrollbar presentation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollbarMode {
    #[default]
    Standard,
    Minimap,
}

/// Lightweight read-only terminal scrollback and viewport metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SessionScrollMetrics {
    pub display_offset: usize,
    pub history_size: usize,
    pub screen_rows: usize,
    pub abs_top_line: u64,
    pub total_lines: usize,
    pub generation: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_cell_is_16_bytes_and_packed_color_roundtrips() {
        assert_eq!(size_of::<CompactCell>(), 16);

        let specs = [
            ColorSpec::DefaultFg,
            ColorSpec::DefaultBg,
            ColorSpec::Indexed(0),
            ColorSpec::Indexed(196),
            ColorSpec::Indexed(255),
            ColorSpec::Rgb(RgbColor::new(0x12, 0x34, 0x56)),
        ];
        for spec in specs {
            let packed = PackedColor::from(spec);
            assert_eq!(ColorSpec::from(packed), spec);
        }
    }

    #[test]
    fn blank_snapshot_shares_rows_and_indexes_cleanly() {
        let snap = TerminalSnapshot::blank(TerminalSize::new(80, 24));
        assert_eq!(snap.rows.len(), 24);
        assert_eq!(snap.row_cells(0).len(), 80);
        assert_eq!(snap.cell_at(79, 23).map(|c| c.ch), Some(' '));
        assert!(snap.cell_at(80, 0).is_none());
        assert!(Arc::ptr_eq(&snap.rows[0], &snap.rows[1]));
        assert!(snap.visible_blocks.is_empty());
        assert_eq!(snap.abs_top_line, 0);
        assert!(snap.cwd.is_none());
    }

    #[test]
    fn cursor_blink_style_curves_and_intervals_are_exact() {
        assert_eq!(CursorBlinkStyle::Solid.tick_interval(530), None);
        assert!(!CursorBlinkStyle::Solid.is_blinking());
        assert_eq!(CursorBlinkStyle::Solid.opacity_at(0.60, 530, false), 1.0);

        assert_eq!(
            CursorBlinkStyle::StepBlink.tick_interval(530),
            Some(Duration::from_millis(530))
        );
        assert_eq!(CursorBlinkStyle::StepBlink.opacity_at(0.0, 530, false), 1.0);
        assert_eq!(
            CursorBlinkStyle::StepBlink.opacity_at(0.60, 530, false),
            0.0
        );
        assert_eq!(
            CursorBlinkStyle::StepBlink.opacity_at(1.10, 530, false),
            1.0
        );
        assert_eq!(CursorBlinkStyle::StepBlink.opacity_at(0.60, 530, true), 1.0);

        assert_eq!(
            CursorBlinkStyle::SmoothFade.tick_interval(530),
            Some(Duration::from_millis(33))
        );
        assert_eq!(
            CursorBlinkStyle::SmoothFade.opacity_at(0.0, 500, false),
            1.0
        );
        assert_eq!(
            CursorBlinkStyle::SmoothFade.opacity_at(0.15, 500, false),
            1.0
        );
        assert!(CursorBlinkStyle::SmoothFade.opacity_at(0.60, 500, false) < 0.01);

        assert_eq!(
            CursorBlinkStyle::Pulse.tick_interval(530),
            Some(Duration::from_millis(33))
        );
        assert!((CursorBlinkStyle::Pulse.opacity_at(0.0, 530, false) - 1.0).abs() < 1e-4);
        let trough = CursorBlinkStyle::Pulse.opacity_at(0.53, 530, false);
        assert!(
            (0.19..=0.22).contains(&trough),
            "unexpected pulse trough {trough}"
        );
        assert_eq!(CursorBlinkStyle::Pulse.opacity_at(0.53, 530, true), 1.0);

        assert_eq!(
            CursorBlinkStyle::StepBlink.tick_interval(10),
            Some(Duration::from_millis(u64::from(
                CursorBlinkStyle::MIN_PERIOD_MS
            )))
        );
        assert_eq!(
            CursorBlinkStyle::StepBlink.tick_interval(9999),
            Some(Duration::from_millis(u64::from(
                CursorBlinkStyle::MAX_PERIOD_MS
            )))
        );
    }

    #[test]
    fn hyperlink_extra_unpacks_and_spans_contiguously() {
        let link = HyperlinkSpec::with_id("doc-1", "https://example.com/docs");
        let mut cells = vec![CompactCell::blank(); 8];
        for (i, ch) in "click".chars().enumerate() {
            cells[i + 1] = CompactCell {
                ch,
                fg: PackedColor::DEFAULT_FG,
                bg: PackedColor::DEFAULT_BG,
                flags: CellFlags::HAS_HYPERLINK,
                extra_idx: 0,
            };
        }
        let row = TerminalRow {
            generation: 1,
            content_hash: 42,
            cells: cells.into_boxed_slice(),
            extras: Some(
                vec![CellExtra {
                    underline_color: None,
                    zerowidth: None,
                    hyperlink: Some(link.clone()),
                }]
                .into_boxed_slice(),
            ),
            last_visible_col: Some(5),
            row_flags: RowFlags::ASCII_ONLY | RowFlags::HAS_HYPERLINKS,
            timestamp_unix_ms: 0,
        };

        assert_eq!(row.hyperlink_at(0), None);
        assert_eq!(row.hyperlink_at(3), Some(&link));
        assert_eq!(row.hyperlink_span_at(3), Some((1, 6, &link)));
        let unpacked = row.unpacked_cell(2).unwrap();
        assert_eq!(unpacked.hyperlink, Some(link));
    }

    #[test]
    fn terminal_progress_packs_and_clamps() {
        let p = TerminalProgress::new(TerminalProgressState::Normal, Some(150));
        assert_eq!(p.progress, Some(100));
        assert!(p.is_active());
        assert_eq!(TerminalProgress::from_packed_u16(p.to_packed_u16()), p);

        let ind = TerminalProgress::new(TerminalProgressState::Indeterminate, Some(50));
        assert_eq!(ind.progress, None);
        assert!(ind.is_active());
        assert_eq!(TerminalProgress::from_packed_u16(ind.to_packed_u16()), ind);

        let hidden = TerminalProgress::HIDDEN;
        assert!(!hidden.is_active());
        assert_eq!(
            TerminalProgress::from_packed_u16(hidden.to_packed_u16()),
            hidden
        );
    }

    #[test]
    fn clipboard_load_request_formats_wire_reply() {
        let req = ClipboardLoadRequest::new(
            7,
            ClipboardTarget::Clipboard,
            Arc::new(|text| format!("\x1b]52;c;{text}\x07")),
        );
        assert_eq!(req.id, 7);
        assert_eq!(req.target, ClipboardTarget::Clipboard);
        assert_eq!(req.format_response("YWJj"), b"\x1b]52;c;YWJj\x07");
    }

    #[test]
    fn minimap_run_layout_flags_and_bucket_slice() {
        assert_eq!(size_of::<MinimapRun>(), 8);

        let r = MinimapRun::new(
            4,
            18,
            PackedColor::indexed(2),
            MINIMAP_RUN_BOLD | MINIMAP_RUN_DIM,
        );
        assert!(r.is_bold());
        assert!(r.is_dim());
        assert!(!r.is_bg_only());
        assert_eq!(r.bin_len(), 14);

        let bg = MinimapRun::new(
            0,
            6,
            PackedColor::rgb(RgbColor::new(10, 20, 30)),
            MINIMAP_RUN_BG_ONLY,
        );
        assert!(!bg.is_bold());
        assert!(!bg.is_dim());
        assert!(bg.is_bg_only());

        let mut bucket = MinimapBucket::default();
        assert_eq!(bucket.runs(), []);
        bucket.runs[0] = r;
        bucket.runs[1] = bg;
        bucket.run_count = 2;
        assert_eq!(bucket.runs(), &[r, bg]);

        // Clamps safely if run_count ever exceeds MAX_MINIMAP_RUNS.
        bucket.run_count = u8::MAX;
        assert_eq!(bucket.runs().len(), MAX_MINIMAP_RUNS);
    }
}
