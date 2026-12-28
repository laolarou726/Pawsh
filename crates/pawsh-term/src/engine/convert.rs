//! Single-pass conversion from `alacritty_terminal` cells/modes into Pawsh's
//! 16-byte `Copy` `CompactCell`, sparse `CellExtra`, and `RowFlags` + streaming `FxHash64`.

use std::hash::Hasher;
use std::sync::Arc;

use alacritty_terminal::grid::Row;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags};
use alacritty_terminal::vte::ansi::{
    Color as AnsiColor, CursorShape as AnsiCursorShape, NamedColor,
};
use pawsh_core::{
    CellExtra, CellFlags, ColorSpec, CompactCell, CursorShape, HyperlinkSpec, KittyKeyboardFlags,
    ModifyOtherKeysMode, PackedColor, RgbColor, RowFlags, TerminalModeFlags, TerminalRow,
};
use rustc_hash::FxHasher;

/// Returns `true` if `ch` lies in Private Use Area / Nerd Font / Powerline icon ranges.
#[inline]
pub(crate) fn is_pua_or_icon_glyph(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD
    )
}

#[inline]
pub(crate) fn convert_color(color: AnsiColor) -> ColorSpec {
    match color {
        AnsiColor::Spec(rgb) => ColorSpec::Rgb(RgbColor::new(rgb.r, rgb.g, rgb.b)),
        AnsiColor::Indexed(idx) => ColorSpec::Indexed(idx),
        AnsiColor::Named(named) => match named {
            NamedColor::Black | NamedColor::DimBlack => ColorSpec::Indexed(0),
            NamedColor::Red | NamedColor::DimRed => ColorSpec::Indexed(1),
            NamedColor::Green | NamedColor::DimGreen => ColorSpec::Indexed(2),
            NamedColor::Yellow | NamedColor::DimYellow => ColorSpec::Indexed(3),
            NamedColor::Blue | NamedColor::DimBlue => ColorSpec::Indexed(4),
            NamedColor::Magenta | NamedColor::DimMagenta => ColorSpec::Indexed(5),
            NamedColor::Cyan | NamedColor::DimCyan => ColorSpec::Indexed(6),
            NamedColor::White | NamedColor::DimWhite => ColorSpec::Indexed(7),
            NamedColor::BrightBlack => ColorSpec::Indexed(8),
            NamedColor::BrightRed => ColorSpec::Indexed(9),
            NamedColor::BrightGreen => ColorSpec::Indexed(10),
            NamedColor::BrightYellow => ColorSpec::Indexed(11),
            NamedColor::BrightBlue => ColorSpec::Indexed(12),
            NamedColor::BrightMagenta => ColorSpec::Indexed(13),
            NamedColor::BrightCyan => ColorSpec::Indexed(14),
            NamedColor::BrightWhite => ColorSpec::Indexed(15),
            NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::DimForeground
            | NamedColor::Cursor => ColorSpec::DefaultFg,
            NamedColor::Background => ColorSpec::DefaultBg,
        },
    }
}

#[inline]
pub(crate) fn convert_packed_color(color: AnsiColor) -> PackedColor {
    match color {
        AnsiColor::Spec(rgb) => PackedColor::rgb(RgbColor::new(rgb.r, rgb.g, rgb.b)),
        AnsiColor::Indexed(idx) => PackedColor::indexed(idx),
        AnsiColor::Named(named) => match named {
            NamedColor::Black | NamedColor::DimBlack => PackedColor::indexed(0),
            NamedColor::Red | NamedColor::DimRed => PackedColor::indexed(1),
            NamedColor::Green | NamedColor::DimGreen => PackedColor::indexed(2),
            NamedColor::Yellow | NamedColor::DimYellow => PackedColor::indexed(3),
            NamedColor::Blue | NamedColor::DimBlue => PackedColor::indexed(4),
            NamedColor::Magenta | NamedColor::DimMagenta => PackedColor::indexed(5),
            NamedColor::Cyan | NamedColor::DimCyan => PackedColor::indexed(6),
            NamedColor::White | NamedColor::DimWhite => PackedColor::indexed(7),
            NamedColor::BrightBlack => PackedColor::indexed(8),
            NamedColor::BrightRed => PackedColor::indexed(9),
            NamedColor::BrightGreen => PackedColor::indexed(10),
            NamedColor::BrightYellow => PackedColor::indexed(11),
            NamedColor::BrightBlue => PackedColor::indexed(12),
            NamedColor::BrightMagenta => PackedColor::indexed(13),
            NamedColor::BrightCyan => PackedColor::indexed(14),
            NamedColor::BrightWhite => PackedColor::indexed(15),
            NamedColor::Foreground
            | NamedColor::BrightForeground
            | NamedColor::DimForeground
            | NamedColor::Cursor => PackedColor::DEFAULT_FG,
            NamedColor::Background => PackedColor::DEFAULT_BG,
        },
    }
}

#[inline]
pub(crate) fn convert_flags(flags: AlacFlags) -> CellFlags {
    let mut out = CellFlags::empty();
    if flags.contains(AlacFlags::BOLD) {
        out.insert(CellFlags::BOLD);
    }
    if flags.contains(AlacFlags::DIM) {
        out.insert(CellFlags::DIM);
    }
    if flags.contains(AlacFlags::ITALIC) {
        out.insert(CellFlags::ITALIC);
    }
    if flags.intersects(
        AlacFlags::UNDERLINE | AlacFlags::DOTTED_UNDERLINE | AlacFlags::DASHED_UNDERLINE,
    ) {
        out.insert(CellFlags::UNDERLINE);
    }
    if flags.contains(AlacFlags::DOUBLE_UNDERLINE) {
        out.insert(CellFlags::DOUBLE_UNDERLINE);
    }
    if flags.contains(AlacFlags::UNDERCURL) {
        out.insert(CellFlags::UNDERCURL);
    }
    if flags.contains(AlacFlags::STRIKEOUT) {
        out.insert(CellFlags::STRIKEOUT);
    }
    if flags.contains(AlacFlags::INVERSE) {
        out.insert(CellFlags::INVERSE);
    }
    if flags.contains(AlacFlags::HIDDEN) {
        out.insert(CellFlags::HIDDEN);
    }
    if flags.contains(AlacFlags::WIDE_CHAR) {
        out.insert(CellFlags::WIDE_CHAR);
    }
    if flags.contains(AlacFlags::WIDE_CHAR_SPACER) {
        out.insert(CellFlags::WIDE_CHAR_SPACER);
    }
    if flags.contains(AlacFlags::LEADING_WIDE_CHAR_SPACER) {
        out.insert(CellFlags::LEADING_WIDE_CHAR_SPACER);
    }
    out
}

#[inline]
pub(crate) fn convert_cursor_shape(shape: AnsiCursorShape) -> CursorShape {
    match shape {
        AnsiCursorShape::Block => CursorShape::Block,
        AnsiCursorShape::Beam => CursorShape::Beam,
        AnsiCursorShape::Underline => CursorShape::Underline,
        AnsiCursorShape::HollowBlock => CursorShape::HollowBlock,
        AnsiCursorShape::Hidden => CursorShape::Hidden,
    }
}

#[inline]
pub(crate) fn convert_mode_with_protocols(
    mode: TermMode,
    kitty: KittyKeyboardFlags,
    mok: ModifyOtherKeysMode,
    sync_update_active: bool,
) -> TerminalModeFlags {
    let mut out = TerminalModeFlags::empty();
    if mode.contains(TermMode::SHOW_CURSOR) {
        out.insert(TerminalModeFlags::SHOW_CURSOR);
    }
    if mode.contains(TermMode::APP_CURSOR) {
        out.insert(TerminalModeFlags::APP_CURSOR);
    }
    if mode.contains(TermMode::APP_KEYPAD) {
        out.insert(TerminalModeFlags::APP_KEYPAD);
    }
    if mode.contains(TermMode::ALT_SCREEN) {
        out.insert(TerminalModeFlags::ALT_SCREEN);
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        out.insert(TerminalModeFlags::BRACKETED_PASTE);
    }
    if mode.contains(TermMode::FOCUS_IN_OUT) {
        out.insert(TerminalModeFlags::FOCUS_IN_OUT);
    }
    if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
        out.insert(TerminalModeFlags::MOUSE_REPORT_CLICK);
    }
    if mode.contains(TermMode::MOUSE_DRAG) {
        out.insert(TerminalModeFlags::MOUSE_DRAG);
    }
    if mode.contains(TermMode::MOUSE_MOTION) {
        out.insert(TerminalModeFlags::MOUSE_MOTION);
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        out.insert(TerminalModeFlags::SGR_MOUSE);
    }
    if mode.contains(TermMode::UTF8_MOUSE) {
        out.insert(TerminalModeFlags::UTF8_MOUSE);
    }
    if mode.contains(TermMode::LINE_WRAP) {
        out.insert(TerminalModeFlags::LINE_WRAP);
    }
    if mode.contains(TermMode::ORIGIN) {
        out.insert(TerminalModeFlags::ORIGIN_MODE);
    }
    if mode.contains(TermMode::VI) {
        out.insert(TerminalModeFlags::VI_MODE);
    }
    if kitty.contains(KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES)
        || mode.contains(TermMode::DISAMBIGUATE_ESC_CODES)
    {
        out.insert(TerminalModeFlags::KITTY_DISAMBIGUATE_ESC_CODES);
    }
    if kitty.contains(KittyKeyboardFlags::REPORT_EVENT_TYPES)
        || mode.contains(TermMode::REPORT_EVENT_TYPES)
    {
        out.insert(TerminalModeFlags::KITTY_REPORT_EVENT_TYPES);
    }
    if kitty.contains(KittyKeyboardFlags::REPORT_ALTERNATE_KEYS)
        || mode.contains(TermMode::REPORT_ALTERNATE_KEYS)
    {
        out.insert(TerminalModeFlags::KITTY_REPORT_ALTERNATE_KEYS);
    }
    if kitty.contains(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC)
        || mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC)
    {
        out.insert(TerminalModeFlags::KITTY_REPORT_ALL_KEYS_AS_ESC);
    }
    if kitty.contains(KittyKeyboardFlags::REPORT_ASSOCIATED_TEXT)
        || mode.contains(TermMode::REPORT_ASSOCIATED_TEXT)
    {
        out.insert(TerminalModeFlags::KITTY_REPORT_ASSOCIATED_TEXT);
    }
    match mok {
        ModifyOtherKeysMode::Disabled => {}
        ModifyOtherKeysMode::ExceptWellDefined => {
            out.insert(TerminalModeFlags::MODIFY_OTHER_KEYS_1);
        }
        ModifyOtherKeysMode::All => {
            out.insert(TerminalModeFlags::MODIFY_OTHER_KEYS_2);
        }
    }
    if sync_update_active {
        out.insert(TerminalModeFlags::SYNCHRONIZED_OUTPUT);
    }
    out
}

const DECORATION_FLAGS: CellFlags = CellFlags::UNDERLINE
    .union(CellFlags::DOUBLE_UNDERLINE)
    .union(CellFlags::UNDERCURL)
    .union(CellFlags::STRIKEOUT);

const WIDE_CELL_FLAGS: CellFlags = CellFlags::WIDE_CHAR
    .union(CellFlags::WIDE_CHAR_SPACER)
    .union(CellFlags::LEADING_WIDE_CHAR_SPACER);

/// Converts a single `alacritty_terminal` grid row into a persistent copy-on-write
/// [`TerminalRow`] in one cache-linear pass, populating 16B `Copy` [`CompactCell`]s,
/// sparse [`CellExtra`]s, `last_visible_col`, [`RowFlags`], and a position-independent
/// streaming `FxHash64` `content_hash` (enabling scroll-shift LRU cache hits).
pub(crate) fn build_terminal_row(
    grid_row: &Row<Cell>,
    cols: usize,
    generation: u64,
    timestamp_unix_ms: u64,
) -> Arc<TerminalRow> {
    let mut cells = Vec::with_capacity(cols);
    let mut extras: Option<Vec<CellExtra>> = None;

    let mut hasher = FxHasher::default();
    hasher.write_usize(cols);
    let mut ascii_only = true;
    let mut has_wide_or_icon = false;
    let mut has_zerowidth = false;
    let mut has_explicit_bg = false;
    let mut has_decorations = false;
    let mut has_hyperlinks = false;
    let mut last_visible_col: Option<u16> = None;
    let mut cached_link: Option<HyperlinkSpec> = None;

    for col in 0..cols {
        let cell = &grid_row[Column(col)];
        let ch = cell.c;
        let fg = convert_packed_color(cell.fg);
        let bg = convert_packed_color(cell.bg);
        let mut flags = convert_flags(cell.flags);

        let zw_slice = cell.zerowidth().filter(|zw| !zw.is_empty());
        let ul_color = cell.underline_color().map(convert_color);
        let raw_link = cell.hyperlink();

        let mut cell_has_zw = false;
        let cell_has_link = raw_link.is_some();
        let extra_idx = if zw_slice.is_some() || ul_color.is_some() || cell_has_link {
            let zerowidth = zw_slice.map(|zw| {
                cell_has_zw = true;
                flags.insert(CellFlags::HAS_ZEROWIDTH);
                has_zerowidth = true;
                ascii_only = false;
                let s: String = zw.iter().collect();
                s.into_boxed_str()
            });
            if ul_color.is_some() {
                flags.insert(CellFlags::HAS_UNDERLINE_COLOR);
            }
            let hyperlink = raw_link.map(|link| {
                flags.insert(CellFlags::HAS_HYPERLINK);
                has_hyperlinks = true;
                let link_id = link.id();
                let link_uri = link.uri();
                if let Some(prev) = &cached_link
                    && prev.uri.as_ref() == link_uri
                    && prev.id.as_deref() == (!link_id.is_empty()).then_some(link_id)
                {
                    return prev.clone();
                }
                let spec = if link_id.is_empty() {
                    HyperlinkSpec::new(link_uri)
                } else {
                    HyperlinkSpec::with_id(link_id, link_uri)
                };
                cached_link = Some(spec.clone());
                spec
            });

            let list = extras.get_or_insert_with(Vec::new);
            let idx = list.len();
            if idx < CompactCell::NO_EXTRA as usize {
                // Mix sparse extra contents into row content_hash so LRU distinguishes them.
                if let Some(ul) = ul_color {
                    hasher.write_u8(0x01);
                    hasher.write_u32(PackedColor::from_spec(ul).raw_bits());
                }
                if let Some(zw_str) = zerowidth.as_deref() {
                    hasher.write_u8(0x02);
                    hasher.write(zw_str.as_bytes());
                }
                if let Some(ref hl) = hyperlink {
                    hasher.write_u8(0x03);
                    if let Some(ref id) = hl.id {
                        hasher.write(id.as_bytes());
                    }
                    hasher.write_u8(0x00);
                    hasher.write(hl.uri.as_bytes());
                }
                list.push(CellExtra {
                    underline_color: ul_color,
                    zerowidth,
                    hyperlink,
                });
                u16::try_from(idx).unwrap_or(CompactCell::NO_EXTRA)
            } else {
                CompactCell::NO_EXTRA
            }
        } else {
            CompactCell::NO_EXTRA
        };

        if !bg.is_default_bg() || flags.contains(CellFlags::INVERSE) {
            has_explicit_bg = true;
        }
        let cell_has_deco = flags.intersects(DECORATION_FLAGS);
        if cell_has_deco {
            has_decorations = true;
        }

        if flags.intersects(WIDE_CELL_FLAGS) || is_pua_or_icon_glyph(ch) {
            has_wide_or_icon = true;
            ascii_only = false;
        } else if ch != ' ' && ch != '\0' && !matches!(ch as u32, 0x20..=0x7E) {
            ascii_only = false;
        }

        if (ch != ' ' && ch != '\0') || cell_has_deco || cell_has_zw || cell_has_link {
            last_visible_col = Some(u16::try_from(col).unwrap_or(u16::MAX));
        }

        let w0 = u64::from(ch as u32) | (u64::from(fg.raw_bits()) << 32);
        let w1 = u64::from(bg.raw_bits()) | (u64::from(flags.bits()) << 32);
        hasher.write_u64(w0);
        hasher.write_u64(w1);

        cells.push(CompactCell {
            ch,
            fg,
            bg,
            flags,
            extra_idx,
        });
    }

    let mut row_flags = RowFlags::empty();
    if ascii_only {
        row_flags.insert(RowFlags::ASCII_ONLY);
    }
    if has_wide_or_icon {
        row_flags.insert(RowFlags::HAS_WIDE_OR_ICON);
    }
    if has_zerowidth {
        row_flags.insert(RowFlags::HAS_ZEROWIDTH);
    }
    if has_explicit_bg {
        row_flags.insert(RowFlags::HAS_EXPLICIT_BG);
    }
    if has_decorations {
        row_flags.insert(RowFlags::HAS_DECORATIONS);
    }
    if has_hyperlinks {
        row_flags.insert(RowFlags::HAS_HYPERLINKS);
    }

    Arc::new(TerminalRow {
        generation,
        content_hash: hasher.finish(),
        cells: cells.into_boxed_slice(),
        extras: extras.map(Vec::into_boxed_slice),
        last_visible_col,
        row_flags,
        timestamp_unix_ms,
    })
}

/// Builds a synthetic collapsed-block summary [`TerminalRow`] without mutating the underlying
/// `alacritty_terminal::Grid`.
pub(crate) fn build_collapsed_summary_row(
    summary: &str,
    cols: usize,
    generation: u64,
    exit_code: Option<i32>,
) -> Arc<TerminalRow> {
    let mut cells = Vec::with_capacity(cols);
    let mut hasher = FxHasher::default();
    hasher.write_usize(cols);

    let accent_fg = match exit_code {
        Some(0) => PackedColor::indexed(2),
        Some(_) => PackedColor::indexed(1),
        None => PackedColor::indexed(6),
    };
    let text_fg = PackedColor::indexed(8);
    let bg = PackedColor::DEFAULT_BG;

    let mut ascii_only = true;
    let mut has_wide_or_icon = false;
    let mut last_visible_col: Option<u16> = None;

    let mut col = 0usize;
    for ch in summary.chars() {
        if col >= cols {
            break;
        }
        let fg = if col == 0 { accent_fg } else { text_fg };
        let flags = if col == 0 {
            CellFlags::BOLD
        } else {
            CellFlags::DIM | CellFlags::ITALIC
        };
        if is_pua_or_icon_glyph(ch) {
            has_wide_or_icon = true;
            ascii_only = false;
        } else if ch != ' ' && !matches!(ch as u32, 0x20..=0x7E) {
            ascii_only = false;
        }
        if ch != ' ' && ch != '\0' {
            last_visible_col = Some(u16::try_from(col).unwrap_or(u16::MAX));
        }
        let w0 = u64::from(ch as u32) | (u64::from(fg.raw_bits()) << 32);
        let w1 = u64::from(bg.raw_bits()) | (u64::from(flags.bits()) << 32);
        hasher.write_u64(w0);
        hasher.write_u64(w1);
        cells.push(CompactCell {
            ch,
            fg,
            bg,
            flags,
            extra_idx: CompactCell::NO_EXTRA,
        });
        col += 1;
    }

    let pad = CompactCell::default();
    let pad_w0 = u64::from(pad.ch as u32) | (u64::from(pad.fg.raw_bits()) << 32);
    let pad_w1 = u64::from(pad.bg.raw_bits()) | (u64::from(pad.flags.bits()) << 32);
    while col < cols {
        hasher.write_u64(pad_w0);
        hasher.write_u64(pad_w1);
        cells.push(pad);
        col += 1;
    }

    let mut row_flags = RowFlags::empty();
    if ascii_only {
        row_flags.insert(RowFlags::ASCII_ONLY);
    }
    if has_wide_or_icon {
        row_flags.insert(RowFlags::HAS_WIDE_OR_ICON);
    }

    Arc::new(TerminalRow {
        generation,
        content_hash: hasher.finish(),
        cells: cells.into_boxed_slice(),
        extras: None,
        last_visible_col,
        row_flags,
        timestamp_unix_ms: 0,
    })
}
