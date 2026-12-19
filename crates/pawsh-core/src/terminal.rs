use crate::color::ColorSpec;
use bitflags::bitflags;
use serde::{Deserialize, Serialize};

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

    pub const fn with_cell_px(cols: u16, rows: u16, cell_width_px: u16, cell_height_px: u16) -> Self {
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
    /// Visual attribute flags for a single [`TerminalCell`].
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
    }
}

/// Single character cell inside a [`TerminalSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCell {
    pub ch: char,
    pub fg: ColorSpec,
    pub bg: ColorSpec,
    pub underline_color: Option<ColorSpec>,
    pub flags: CellFlags,
    /// Optional trailing zero-width combining codepoints (diacritics, ZWJ emoji).
    pub zerowidth: Option<Box<str>>,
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
        }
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
    }
}

/// Immutable point-in-time snapshot of the visible terminal grid for GPUI rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    pub size: TerminalSize,
    /// Row-major visible cells (`len == size.cols as usize * size.rows as usize`).
    pub cells: Vec<TerminalCell>,
    pub cursor: CursorState,
    /// Number of lines currently scrolled up into scrollback (`0` = live bottom).
    pub display_offset: usize,
    /// Total scrollback history lines currently retained above the viewport.
    pub history_size: usize,
    pub selection: Option<TerminalSelection>,
    pub mode: TerminalModeFlags,
    pub title: Option<String>,
    /// Monotonically increasing revision counter for cheap dirty detection.
    pub generation: u64,
}

impl TerminalSnapshot {
    /// Creates an empty blank snapshot of the given dimensions.
    pub fn blank(size: TerminalSize) -> Self {
        let len = size.cols as usize * size.rows as usize;
        Self {
            size,
            cells: vec![TerminalCell::default(); len],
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
        }
    }

    #[inline]
    pub fn cell_at(&self, col: usize, row: usize) -> Option<&TerminalCell> {
        let cols = self.size.cols as usize;
        let rows = self.size.rows as usize;
        if col < cols && row < rows {
            self.cells.get(row * cols + col)
        } else {
            None
        }
    }

    #[inline]
    pub fn row_slice(&self, row: usize) -> &[TerminalCell] {
        let cols = self.size.cols as usize;
        let start = row.saturating_mul(cols);
        let end = start.saturating_add(cols);
        if end <= self.cells.len() {
            &self.cells[start..end]
        } else {
            &[]
        }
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

/// Structured input event sent from the UI canvas toward `TerminalEngine` / `SessionTransport`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalInputEvent {
    Key {
        code: KeyCode,
        modifiers: Modifiers,
    },
    Text(String),
    Paste(String),
    RawBytes(Vec<u8>),
    Mouse {
        kind: MouseEventKind,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        modifiers: Modifiers,
    },
    FocusChanged(bool),
    Resize(TerminalSize),
}
