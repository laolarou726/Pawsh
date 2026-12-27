//! Scrollback and viewport buffer export helpers producing Plain Text, faithful Raw ANSI
//! escape streams (SGR + OSC 8), and self-contained styled HTML5 transcripts.

use std::fmt::Write as _;

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags};
use pawsh_core::{CellFlags, ColorSpec, RgbColor, ThemePalette};

use crate::engine::TerminalEngine;
use crate::engine::convert::{convert_color, convert_flags};

/// Output encoding format for terminal transcript exports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// Clean UTF-8 text joining soft-wrapped lines without escape sequences.
    #[default]
    PlainText,
    /// Raw ANSI SGR + OSC 8 stream reproducing colors, text styles, and hyperlinks.
    RawAnsi,
    /// Standalone HTML5 document styled with the active [`ThemePalette`].
    StyledHtml,
}

/// Portion of the terminal buffer included in an export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExportScope {
    /// Entire retained scrollback history plus the live screen.
    #[default]
    All,
    /// Only the rows currently visible in the viewport (accounting for `display_offset`).
    Viewport,
    /// Inclusive monotonic absolute line range `[start_abs, end_abs]`.
    LineRange { start_abs: u64, end_abs: u64 },
}

/// Configuration for [`export_engine_transcript`] and [`TerminalEngine::export_transcript`].
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub scope: ExportScope,
    pub palette: ThemePalette,
    pub title: Option<String>,
    /// When `true` (default), strips trailing completely blank lines from the exported range.
    pub trim_trailing_blank_lines: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::PlainText,
            scope: ExportScope::All,
            palette: ThemePalette::core_default(),
            title: None,
            trim_trailing_blank_lines: true,
        }
    }
}

/// Exports terminal content from `engine` according to `options`.
pub fn export_engine_transcript(engine: &TerminalEngine, options: &ExportOptions) -> String {
    let lines = resolve_line_range(engine, options.scope, options.trim_trailing_blank_lines);
    match options.format {
        ExportFormat::PlainText => export_plain_lines(engine, &lines),
        ExportFormat::RawAnsi => export_ansi_lines(engine, &lines),
        ExportFormat::StyledHtml => export_html_lines(
            engine,
            &lines,
            &options.palette,
            options
                .title
                .as_deref()
                .unwrap_or("Pawsh Terminal Transcript"),
        ),
    }
}

impl TerminalEngine {
    /// Exports scrollback/viewport content using full [`ExportOptions`].
    pub fn export_transcript(&self, options: &ExportOptions) -> String {
        export_engine_transcript(self, options)
    }

    /// Exports retained scrollback or viewport content as clean UTF-8 plain text.
    pub fn export_plain_text(&self, scope: ExportScope) -> String {
        let lines = resolve_line_range(self, scope, true);
        export_plain_lines(self, &lines)
    }

    /// Exports retained scrollback or viewport content with ANSI SGR and OSC 8 escape sequences.
    pub fn export_ansi(&self, scope: ExportScope) -> String {
        let lines = resolve_line_range(self, scope, true);
        export_ansi_lines(self, &lines)
    }

    /// Exports up to the last `max_lines` physical rows of the primary screen + scrollback as a
    /// compact ANSI SGR stream suitable for workspace scrollback persistence.
    ///
    /// Returns an empty string when currently inside the alternate screen buffer (TUI apps such as
    /// `vim` or `htop` are never persisted as scrollback).
    pub fn export_scrollback_tail_ansi(&self, max_lines: usize) -> String {
        if max_lines == 0
            || self
                .term
                .mode()
                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
        {
            return String::new();
        }
        let mut lines = resolve_line_range(self, ExportScope::All, true);
        if lines.len() > max_lines {
            let drain_count = lines.len() - max_lines;
            lines.drain(..drain_count);
        }
        export_ansi_lines(self, &lines)
    }

    /// Replays a previously persisted ANSI SGR scrollback transcript cleanly into this engine
    /// without firing bells, desktop notifications, OSC 52 clipboard actions, or title changes.
    ///
    /// If the newly started shell has already emitted prompt output before off-thread scrollback
    /// restoration completes, the live primary-screen output and cursor column are preserved
    /// immediately below the restored scrollback so the prompt is never overwritten or interleaved.
    pub fn restore_scrollback_ansi(&mut self, data: &[u8]) {
        if data.is_empty()
            || self
                .term
                .mode()
                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
        {
            return;
        }
        let existing_live = self.export_scrollback_tail_ansi(
            self.term
                .grid()
                .history_size()
                .saturating_add(self.term.grid().screen_lines()),
        );
        let existing_cursor_col = if existing_live.is_empty() {
            None
        } else {
            Some(self.term.grid().cursor.point.column.0)
        };

        let mut sanitized = Vec::with_capacity(
            data.len()
                .saturating_add(existing_live.len())
                .saturating_add(48),
        );
        if !existing_live.is_empty() {
            // Reset and clear any live primary buffer before prepending restored history above it.
            sanitized.extend_from_slice(b"\x1b[0m\x1b[2J\x1b[3J\x1b[H");
        }
        append_sanitized_scrollback_ansi(&mut sanitized, data);
        // Reset SGR attributes and move to a fresh line so the new shell prompt starts cleanly.
        sanitized.extend_from_slice(b"\x1b[0m\r\n");
        if !existing_live.is_empty() {
            append_sanitized_scrollback_ansi(&mut sanitized, existing_live.as_bytes());
            if let Some(col) = existing_cursor_col {
                let col_1based = col.saturating_add(1);
                let _ =
                    std::io::Write::write_fmt(&mut sanitized, format_args!("\x1b[{col_1based}G"));
            }
        }
        self.process_bytes(&sanitized);
        // Clear any transient side-effect flags so restore stays silent.
        let _ = self.take_bell();
        let _ = self.take_notifications();
        let _ = self.take_pty_writes();
        let _ = self.take_clipboard_store();
        let _ = self.take_clipboard_loads();
    }

    /// Exports retained scrollback or viewport content as a standalone styled HTML5 document.
    pub fn export_html(
        &self,
        scope: ExportScope,
        palette: &ThemePalette,
        title: Option<&str>,
    ) -> String {
        let lines = resolve_line_range(self, scope, true);
        export_html_lines(
            self,
            &lines,
            palette,
            title.unwrap_or("Pawsh Terminal Transcript"),
        )
    }
}

fn append_sanitized_scrollback_ansi(sanitized: &mut Vec<u8>, data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            // Convert LF -> CRLF so each restored line begins cleanly at column 0.
            b'\n' => {
                sanitized.extend_from_slice(b"\r\n");
                i += 1;
            }
            b'\r' => {
                sanitized.push(b'\r');
                if bytes.get(i + 1) == Some(&b'\n') {
                    sanitized.push(b'\n');
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'\t' => {
                sanitized.push(b'\t');
                i += 1;
            }
            0x1b => {
                match bytes.get(i + 1).copied() {
                    Some(b'[') => {
                        // Allow only SGR (`CSI <digits/;/:> m`) so restored scrollback cannot
                        // inject queries, mode toggles, or cursor/screen manipulation.
                        let mut j = i + 2;
                        while j < bytes.len()
                            && (bytes[j].is_ascii_digit() || bytes[j] == b';' || bytes[j] == b':')
                        {
                            j += 1;
                        }
                        if bytes.get(j) == Some(&b'm') {
                            sanitized.extend_from_slice(&bytes[i..=j]);
                            i = j + 1;
                        } else {
                            // Skip non-SGR CSI sequence up to final byte (0x40..=0x7E).
                            while j < bytes.len() && !(0x40..=0x7E).contains(&bytes[j]) {
                                j += 1;
                            }
                            i = (j + 1).min(bytes.len());
                        }
                    }
                    Some(b']') => {
                        // Allow only *terminated* OSC 8 hyperlinks; drop unterminated OSCs so VTE
                        // never swallows the trailing SGR reset or live shell prompt, and strip
                        // control bytes inside the hyperlink body.
                        let is_osc8 =
                            bytes.get(i + 2) == Some(&b'8') && bytes.get(i + 3) == Some(&b';');
                        let mut j = i + 2;
                        let mut body_end = None;
                        let mut next_i = bytes.len();
                        while j < bytes.len() {
                            if bytes[j] == 0x07 {
                                body_end = Some(j);
                                next_i = j + 1;
                                break;
                            }
                            if bytes[j] == 0x1b && bytes.get(j + 1) == Some(&b'\\') {
                                body_end = Some(j);
                                next_i = j + 2;
                                break;
                            }
                            j += 1;
                        }
                        if is_osc8 && let Some(end) = body_end {
                            sanitized.extend_from_slice(b"\x1b]");
                            for &ch in &bytes[i + 2..end] {
                                if ch >= 0x20 && ch != 0x7f {
                                    sanitized.push(ch);
                                }
                            }
                            sanitized.extend_from_slice(b"\x1b\\");
                        }
                        i = next_i;
                    }
                    // Strip DCS (`\x1bP`), APC (`\x1b_`), PM (`\x1b^`), and SOS (`\x1bX`)
                    // payloads completely up to ST (`\x1b\\`) or BEL (`0x07`) so Kitty graphics
                    // base64 / Sixel bodies never leak as printable text.
                    Some(b'P' | b'_' | b'^' | b'X') => {
                        let mut j = i + 2;
                        let mut next_i = bytes.len();
                        while j < bytes.len() {
                            if bytes[j] == 0x07 {
                                next_i = j + 1;
                                break;
                            }
                            if bytes[j] == 0x1b && bytes.get(j + 1) == Some(&b'\\') {
                                next_i = j + 2;
                                break;
                            }
                            j += 1;
                        }
                        i = next_i;
                    }
                    Some(_) => {
                        // Drop other ESC sequences including intermediate bytes (`0x20..=0x2F`)
                        // plus final byte (e.g. `ESC ( 0` G0 charset designation).
                        let mut j = i + 1;
                        while j < bytes.len() && (0x20..=0x2F).contains(&bytes[j]) {
                            j += 1;
                        }
                        i = (j + 1).min(bytes.len());
                    }
                    None => {
                        i = bytes.len();
                    }
                }
            }
            // Drop all other C0 control bytes (e.g. BEL 0x07, BS 0x08, FF 0x0C, SO 0x0E, SI 0x0F)
            // and DEL (0x7F) so restored scrollback cannot switch G0/G1 charsets or mutate prompts.
            0x00..=0x1f | 0x7f => {
                i += 1;
            }
            b => {
                sanitized.push(b);
                i += 1;
            }
        }
    }
}

fn resolve_line_range(
    engine: &TerminalEngine,
    scope: ExportScope,
    trim_trailing_blank_lines: bool,
) -> Vec<Line> {
    let grid = engine.term.grid();
    let cols = grid.columns();
    if cols == 0 {
        return Vec::new();
    }
    let history_size = grid.history_size();
    let screen_rows = grid.screen_lines();
    let min_line = -crate::engine::usize_to_i32_sat(history_size);
    let max_line = crate::engine::usize_to_i32_sat(screen_rows) - 1;

    let (start_i32, end_i32) = match scope {
        ExportScope::All => (min_line, max_line),
        ExportScope::Viewport => {
            let offset = crate::engine::usize_to_i32_sat(grid.display_offset().min(history_size));
            (-offset, max_line - offset)
        }
        ExportScope::LineRange { start_abs, end_abs } => {
            if end_abs < start_abs {
                return Vec::new();
            }
            let oldest = engine.abs_tracker.oldest_retained_abs_line(history_size);
            let newest = engine
                .abs_tracker
                .abs_line_zero
                .saturating_add(screen_rows.saturating_sub(1) as u64);
            let clamped_start = start_abs.max(oldest);
            let clamped_end = end_abs.min(newest);
            if clamped_end < clamped_start {
                return Vec::new();
            }
            let Some(s) = engine.abs_tracker.abs_to_line(clamped_start) else {
                return Vec::new();
            };
            let Some(e) = engine.abs_tracker.abs_to_line(clamped_end) else {
                return Vec::new();
            };
            (s.0.clamp(min_line, max_line), e.0.clamp(min_line, max_line))
        }
    };

    if end_i32 < start_i32 {
        return Vec::new();
    }

    let mut last = end_i32;
    if trim_trailing_blank_lines {
        while last >= start_i32 && is_row_completely_blank(&grid[Line(last)], cols) {
            last -= 1;
        }
        if last < start_i32 {
            return Vec::new();
        }
    }

    (start_i32..=last).map(Line).collect()
}

fn is_row_completely_blank(row: &Row<Cell>, cols: usize) -> bool {
    for col in 0..cols {
        let cell = &row[Column(col)];
        if cell.c != ' ' && cell.c != '\0' {
            return false;
        }
        if convert_color(cell.bg) != ColorSpec::DefaultBg {
            return false;
        }
        let flags = convert_flags(cell.flags);
        if flags.intersects(
            CellFlags::INVERSE
                | CellFlags::UNDERLINE
                | CellFlags::DOUBLE_UNDERLINE
                | CellFlags::UNDERCURL
                | CellFlags::STRIKEOUT,
        ) {
            return false;
        }
        if cell.zerowidth().is_some_and(|zw| !zw.is_empty()) || cell.hyperlink().is_some() {
            return false;
        }
    }
    true
}

fn row_styled_end(row: &Row<Cell>, cols: usize, wrapped: bool) -> usize {
    if wrapped {
        return cols;
    }
    for col in (0..cols).rev() {
        let cell = &row[Column(col)];
        let flags = convert_flags(cell.flags);
        let has_visual = (cell.c != ' ' && cell.c != '\0')
            || convert_color(cell.bg) != ColorSpec::DefaultBg
            || flags.intersects(
                CellFlags::INVERSE
                    | CellFlags::UNDERLINE
                    | CellFlags::DOUBLE_UNDERLINE
                    | CellFlags::UNDERCURL
                    | CellFlags::STRIKEOUT,
            )
            || cell.zerowidth().is_some_and(|zw| !zw.is_empty())
            || cell.hyperlink().is_some();
        if has_visual {
            return col + 1;
        }
    }
    0
}

fn export_plain_lines(engine: &TerminalEngine, lines: &[Line]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let grid = engine.term.grid();
    let cols = grid.columns();
    let mut out = String::with_capacity(lines.len() * cols.min(80));

    for (idx, &line) in lines.iter().enumerate() {
        let row = &grid[line];
        let wrapped = row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
        let mut buf = String::with_capacity(cols);
        for col in 0..cols {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            buf.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(zw) = cell.zerowidth() {
                for &z in zw {
                    buf.push(z);
                }
            }
        }
        if wrapped {
            out.push_str(&buf);
        } else {
            out.push_str(buf.trim_end_matches(' '));
            if idx + 1 < lines.len() {
                out.push('\n');
            }
        }
    }
    out
}

#[derive(Clone, PartialEq, Eq)]
struct CellVisualStyle {
    fg: ColorSpec,
    bg: ColorSpec,
    underline_color: Option<ColorSpec>,
    flags: CellFlags,
}

impl Default for CellVisualStyle {
    fn default() -> Self {
        Self {
            fg: ColorSpec::DefaultFg,
            bg: ColorSpec::DefaultBg,
            underline_color: None,
            flags: CellFlags::empty(),
        }
    }
}

const STYLE_RELEVANT_FLAGS: CellFlags = CellFlags::BOLD
    .union(CellFlags::DIM)
    .union(CellFlags::ITALIC)
    .union(CellFlags::UNDERLINE)
    .union(CellFlags::DOUBLE_UNDERLINE)
    .union(CellFlags::UNDERCURL)
    .union(CellFlags::STRIKEOUT)
    .union(CellFlags::INVERSE)
    .union(CellFlags::HIDDEN)
    .union(CellFlags::BLINK);

impl CellVisualStyle {
    fn from_cell(cell: &Cell) -> Self {
        Self {
            fg: convert_color(cell.fg),
            bg: convert_color(cell.bg),
            underline_color: cell.underline_color().map(convert_color),
            flags: convert_flags(cell.flags) & STYLE_RELEVANT_FLAGS,
        }
    }

    fn is_default(&self) -> bool {
        self.fg == ColorSpec::DefaultFg
            && self.bg == ColorSpec::DefaultBg
            && self.underline_color.is_none()
            && self.flags.is_empty()
    }
}

fn write_sgr_reset_and_style(out: &mut String, style: &CellVisualStyle) {
    if style.is_default() {
        out.push_str("\x1b[0m");
        return;
    }
    out.push_str("\x1b[0");
    if style.flags.contains(CellFlags::BOLD) {
        out.push_str(";1");
    }
    if style.flags.contains(CellFlags::DIM) {
        out.push_str(";2");
    }
    if style.flags.contains(CellFlags::ITALIC) {
        out.push_str(";3");
    }
    if style.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
        out.push_str(";4:2");
    } else if style.flags.contains(CellFlags::UNDERCURL) {
        out.push_str(";4:3");
    } else if style.flags.contains(CellFlags::UNDERLINE) {
        out.push_str(";4");
    }
    if style.flags.contains(CellFlags::BLINK) {
        out.push_str(";5");
    }
    if style.flags.contains(CellFlags::INVERSE) {
        out.push_str(";7");
    }
    if style.flags.contains(CellFlags::HIDDEN) {
        out.push_str(";8");
    }
    if style.flags.contains(CellFlags::STRIKEOUT) {
        out.push_str(";9");
    }
    match style.fg {
        ColorSpec::DefaultFg | ColorSpec::DefaultBg => {}
        ColorSpec::Indexed(i) if i < 8 => {
            let _ = write!(out, ";{}", 30 + i);
        }
        ColorSpec::Indexed(i) if i < 16 => {
            let _ = write!(out, ";{}", 90 + (i - 8));
        }
        ColorSpec::Indexed(i) => {
            let _ = write!(out, ";38;5;{i}");
        }
        ColorSpec::Rgb(rgb) => {
            let _ = write!(out, ";38;2;{};{};{}", rgb.r, rgb.g, rgb.b);
        }
    }
    match style.bg {
        ColorSpec::DefaultFg | ColorSpec::DefaultBg => {}
        ColorSpec::Indexed(i) if i < 8 => {
            let _ = write!(out, ";{}", 40 + i);
        }
        ColorSpec::Indexed(i) if i < 16 => {
            let _ = write!(out, ";{}", 100 + (i - 8));
        }
        ColorSpec::Indexed(i) => {
            let _ = write!(out, ";48;5;{i}");
        }
        ColorSpec::Rgb(rgb) => {
            let _ = write!(out, ";48;2;{};{};{}", rgb.r, rgb.g, rgb.b);
        }
    }
    if let Some(ul) = style.underline_color {
        match ul {
            ColorSpec::Indexed(i) => {
                let _ = write!(out, ";58;5;{i}");
            }
            ColorSpec::Rgb(rgb) => {
                let _ = write!(out, ";58;2;{};{};{}", rgb.r, rgb.g, rgb.b);
            }
            ColorSpec::DefaultFg | ColorSpec::DefaultBg => {}
        }
    }
    out.push('m');
}

fn export_ansi_lines(engine: &TerminalEngine, lines: &[Line]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let grid = engine.term.grid();
    let cols = grid.columns();
    let mut out = String::with_capacity(lines.len() * cols.min(96));
    let mut cur_style = CellVisualStyle::default();
    let mut cur_link: Option<String> = None;

    for (idx, &line) in lines.iter().enumerate() {
        let row = &grid[line];
        let wrapped = row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
        let limit = row_styled_end(row, cols, wrapped);

        for col in 0..limit {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let next_link = cell.hyperlink().map(|h| h.uri().to_owned());
            if next_link != cur_link {
                match &next_link {
                    Some(uri) => {
                        let _ = write!(out, "\x1b]8;;{uri}\x1b\\");
                    }
                    None => out.push_str("\x1b]8;;\x1b\\"),
                }
                cur_link = next_link;
            }

            let next_style = CellVisualStyle::from_cell(cell);
            if next_style != cur_style {
                write_sgr_reset_and_style(&mut out, &next_style);
                cur_style = next_style;
            }

            out.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(zw) = cell.zerowidth() {
                for &z in zw {
                    out.push(z);
                }
            }
        }

        if !wrapped {
            if cur_link.take().is_some() {
                out.push_str("\x1b]8;;\x1b\\");
            }
            if !cur_style.is_default() {
                out.push_str("\x1b[0m");
                cur_style = CellVisualStyle::default();
            }
            if idx + 1 < lines.len() {
                out.push('\n');
            }
        }
    }

    if cur_link.is_some() {
        out.push_str("\x1b]8;;\x1b\\");
    }
    if !cur_style.is_default() {
        out.push_str("\x1b[0m");
    }
    out
}

fn is_safe_html_href(uri: &str) -> bool {
    let trimmed = uri.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with("file://")
}

fn push_html_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

fn build_inline_css(
    style: &CellVisualStyle,
    default_fg: RgbColor,
    default_bg: RgbColor,
    ansi16: &[RgbColor; 16],
) -> String {
    let mut fg_rgb = style.fg.resolve(default_fg, default_bg, ansi16);
    let mut bg_rgb = style.bg.resolve(default_fg, default_bg, ansi16);
    let mut emit_fg = style.fg != ColorSpec::DefaultFg;
    let mut emit_bg = style.bg != ColorSpec::DefaultBg;

    if style.flags.contains(CellFlags::INVERSE) {
        std::mem::swap(&mut fg_rgb, &mut bg_rgb);
        emit_fg = true;
        emit_bg = true;
    }

    let mut css = String::new();
    if emit_fg {
        let _ = write!(css, "color:{};", fg_rgb.to_hex());
    }
    if emit_bg {
        let _ = write!(css, "background-color:{};", bg_rgb.to_hex());
    }
    if style.flags.contains(CellFlags::BOLD) {
        css.push_str("font-weight:700;");
    }
    if style.flags.contains(CellFlags::DIM) {
        css.push_str("opacity:0.65;");
    }
    if style.flags.contains(CellFlags::ITALIC) {
        css.push_str("font-style:italic;");
    }
    if style.flags.contains(CellFlags::HIDDEN) {
        css.push_str("visibility:hidden;");
    }

    let has_ul = style
        .flags
        .intersects(CellFlags::UNDERLINE | CellFlags::DOUBLE_UNDERLINE | CellFlags::UNDERCURL);
    let has_strike = style.flags.contains(CellFlags::STRIKEOUT);
    if has_ul || has_strike {
        css.push_str("text-decoration-line:");
        match (has_ul, has_strike) {
            (true, true) => css.push_str("underline line-through;"),
            (true, false) => css.push_str("underline;"),
            (false, true) => css.push_str("line-through;"),
            (false, false) => {}
        }
        if style.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
            css.push_str("text-decoration-style:double;");
        } else if style.flags.contains(CellFlags::UNDERCURL) {
            css.push_str("text-decoration-style:wavy;");
        }
        if let Some(ul) = style.underline_color {
            let rgb = ul.resolve(default_fg, default_bg, ansi16);
            let _ = write!(css, "text-decoration-color:{};", rgb.to_hex());
        }
    }
    css
}

fn export_html_lines(
    engine: &TerminalEngine,
    lines: &[Line],
    palette: &ThemePalette,
    title: &str,
) -> String {
    let default_fg = palette.colors.term_fg;
    let default_bg = palette.colors.term_bg;
    let ansi16 = palette.ansi.as_array();

    let mut out = String::with_capacity(512 + lines.len() * 64);
    out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>");
    push_html_escaped(&mut out, title);
    let _ = write!(
        out,
        "</title>\n<style>\nbody{{margin:0;padding:16px;background:{bg};color:{fg};font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:13px;line-height:1.4;}}\npre.pawsh-transcript{{margin:0;white-space:pre;overflow-x:auto;}}\npre.pawsh-transcript a{{color:inherit;text-decoration:underline;}}\n</style>\n</head>\n<body>\n<pre class=\"pawsh-transcript\">",
        bg = default_bg.to_hex(),
        fg = default_fg.to_hex(),
    );

    let grid = engine.term.grid();
    let cols = grid.columns();

    let mut run_text = String::new();
    let mut run_style: Option<CellVisualStyle> = None;
    let mut run_link: Option<String> = None;

    let flush_run = |out: &mut String,
                     text: &mut String,
                     style: &Option<CellVisualStyle>,
                     link: &Option<String>| {
        if text.is_empty() {
            return;
        }
        let css = style
            .as_ref()
            .map_or_default(|s| build_inline_css(s, default_fg, default_bg, &ansi16));
        let safe_href = link.as_deref().filter(|u| is_safe_html_href(u));

        if let Some(href) = safe_href {
            out.push_str("<a href=\"");
            push_html_escaped(out, href);
            out.push_str("\" target=\"_blank\" rel=\"noopener noreferrer\">");
        }
        if css.is_empty() {
            push_html_escaped(out, text);
        } else {
            out.push_str("<span style=\"");
            out.push_str(&css);
            out.push_str("\">");
            push_html_escaped(out, text);
            out.push_str("</span>");
        }
        if safe_href.is_some() {
            out.push_str("</a>");
        }
        text.clear();
    };

    for (idx, &line) in lines.iter().enumerate() {
        let row = &grid[line];
        let wrapped = row[Column(cols - 1)].flags.contains(AlacFlags::WRAPLINE);
        let limit = row_styled_end(row, cols, wrapped);

        for col in 0..limit {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let style = CellVisualStyle::from_cell(cell);
            let link = cell.hyperlink().map(|h| h.uri().to_owned());

            if run_style.as_ref() != Some(&style) || run_link != link {
                flush_run(&mut out, &mut run_text, &run_style, &run_link);
                run_style = Some(style);
                run_link = link;
            }

            run_text.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(zw) = cell.zerowidth() {
                for &z in zw {
                    run_text.push(z);
                }
            }
        }

        if !wrapped {
            flush_run(&mut out, &mut run_text, &run_style, &run_link);
            run_style = None;
            run_link = None;
            if idx + 1 < lines.len() {
                out.push('\n');
            }
        }
    }
    flush_run(&mut out, &mut run_text, &run_style, &run_link);

    out.push_str("</pre>\n</body>\n</html>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;

    #[test]
    fn exports_plain_text_raw_ansi_and_styled_html_faithfully() {
        let mut engine = TerminalEngine::new(TerminalSize::new(60, 6), 100);
        engine.process_bytes(
            b"\x1b[1;31mERROR\x1b[0m: <tag> & \x1b]8;;https://pawsh.dev\x1b\\docs\x1b]8;;\x1b\\\r\n\x1b[38;2;10;200;50mOK\x1b[0m\r\n",
        );

        let plain = engine.export_plain_text(ExportScope::All);
        assert_eq!(plain, "ERROR: <tag> & docs\nOK");

        let ansi = engine.export_ansi(ExportScope::All);
        assert!(ansi.contains("\x1b[0;1;31mERROR\x1b[0m"));
        assert!(ansi.contains("\x1b]8;;https://pawsh.dev\x1b\\docs\x1b]8;;\x1b\\"));
        assert!(ansi.contains("38;2;10;200;50mOK\x1b[0m"));

        // Re-feeding RawAnsi into a fresh engine reproduces identical plain text!
        let mut replay = TerminalEngine::new(TerminalSize::new(60, 6), 100);
        replay.process_bytes(ansi.replace('\n', "\r\n").as_bytes());
        assert_eq!(replay.export_plain_text(ExportScope::All), plain);

        let html = engine.export_html(
            ExportScope::All,
            &ThemePalette::core_default(),
            Some("Test <Export>"),
        );
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<title>Test &lt;Export&gt;</title>"));
        assert!(html.contains("&lt;tag&gt; &amp;"));
        assert!(html.contains("font-weight:700;"));
        assert!(html.contains("href=\"https://pawsh.dev\""));
        assert!(html.contains("color:#0AC832;"));
    }

    #[test]
    fn html_export_blocks_javascript_href_injection() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 10);
        engine.process_bytes(b"\x1b]8;;javascript:alert(1)\x1b\\evil\x1b]8;;\x1b\\\r\n");
        let html = engine.export_html(ExportScope::All, &ThemePalette::core_default(), None);
        assert!(!html.contains("javascript:"));
        assert!(html.contains("evil"));
    }

    #[test]
    fn restore_scrollback_ansi_preserves_live_prompt_and_strips_control_side_effects() {
        let mut restored = TerminalEngine::new(TerminalSize::new(40, 6), 100);
        // Simulate shell emitting its fresh prompt before off-thread scrollback finishes decrypting.
        restored.process_bytes(b"pawsh$ ");
        assert_eq!(restored.sync_snapshot().cursor.col, 7);

        // Include malicious BEL, OSC 52 clipboard write, and CSI query inside restored scrollback.
        restored.restore_scrollback_ansi(
            b"\x1b[32mold line 1\x1b[0m\x07\x1b]52;c;Zm9v\x07\x1b[6n\nold line 2",
        );

        assert!(!restored.take_bell());
        assert_eq!(restored.take_clipboard_store(), None);
        assert_eq!(restored.take_pty_writes(), Vec::<Vec<u8>>::new());

        let plain = restored.export_plain_text(ExportScope::All);
        assert_eq!(plain, "old line 1\nold line 2\npawsh$");
        assert_eq!(restored.sync_snapshot().cursor.col, 7);
    }

    #[test]
    fn restore_scrollback_ansi_hardens_unterminated_osc8_apc_dcs_and_c0_controls() {
        let mut engine = TerminalEngine::new(TerminalSize::new(60, 6), 100);
        engine.process_bytes(b"live$ ");

        // Contains:
        // - APC Kitty graphics payload (must NOT leak base64 text)
        // - DCS Sixel payload (must NOT leak Sixel data)
        // - SO (0x0E) charset shift, BS (0x08), FF (0x0C), DEL (0x7F), and ESC ( 0 charset designate
        // - Unterminated OSC 8 at the end (must NOT swallow trailing SGR reset or `live$ `)
        let hostile = b"before\x1b_Ga=T,f=32;SECRET_APC_BODY\x1b\\\x1bPq#0;2;0;0;0SECRET_DCS\x1b\\\x0e\x08\x0c\x7f\x1b(0after\x1b]8;;https://unterminated";
        engine.restore_scrollback_ansi(hostile);

        let plain = engine.export_plain_text(ExportScope::All);
        assert!(!plain.contains("SECRET_APC_BODY"));
        assert!(!plain.contains("SECRET_DCS"));
        assert!(!plain.contains("unterminated"));
        assert_eq!(plain, "beforeafter\nlive$");
        assert_eq!(engine.sync_snapshot().cursor.col, 6);

        // Terminated OSC 8 hyperlink IS preserved (with embedded C0 controls stripped).
        let mut link_engine = TerminalEngine::new(TerminalSize::new(60, 4), 100);
        link_engine.restore_scrollback_ansi(b"\x1b]8;;https://pawsh.dev\x07click\x1b]8;;\x1b\\");
        let ansi = link_engine.export_ansi(ExportScope::All);
        assert!(ansi.contains("\x1b]8;;https://pawsh.dev\x1b\\click\x1b]8;;\x1b\\"));
    }
}
