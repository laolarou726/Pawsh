//! Terminal accessibility adapter translating [`pawsh_core::TerminalSnapshot`], cursor/selection
//! state, active modes (Vi / Hints / Alt-Screen / OSC 8 hyperlinks), and terminal notifications
//! into screen-reader-ready text indices and bounded, throttled live announcements.

use crate::a11y::i18n::{a11y_format, a11y_text};
use crate::a11y::tree::{
    A11yBounds, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole, A11yState,
};
use pawsh_core::{
    CellFlags, HyperlinkSpec, Locale, TerminalModeFlags, TerminalNotification,
    TerminalNotificationUrgency, TerminalRow, TerminalSelection, TerminalSnapshot,
};
use std::collections::VecDeque;
use std::ops::Range;

/// Live announcement queued for screen-reader speech output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yAnnouncement {
    pub message: String,
    pub politeness: A11yLivePoliteness,
    pub timestamp_ms: u64,
}

/// Additional interactive terminal state layered on top of [`TerminalSnapshot`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalA11yModeState {
    /// True when Copy / Vi navigation mode is active (also auto-detected from `TerminalModeFlags::VI_MODE`).
    pub vi_mode: bool,
    /// True when Quick Select Hints overlay mode is active.
    pub hints_mode: bool,
    /// Number of visible quick-select hints when `hints_mode` is `true`.
    pub hints_count: usize,
    /// Optional hovered or explicitly focused hyperlink overriding cursor cell lookup.
    pub active_hyperlink: Option<HyperlinkSpec>,
    /// Optional human-readable session title (e.g. `"zsh — ~/workspace"` or `"prod-api"`).
    pub session_label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CellOffsetSpan {
    col: usize,
    col_span: usize,
    char_start: usize,
    char_end: usize,
    utf16_start: usize,
    utf16_end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RowTextIndex {
    byte_start: usize,
    byte_end: usize,
    char_start: usize,
    char_end: usize,
    utf16_start: usize,
    utf16_end: usize,
    trimmed_cols: usize,
    spans: Vec<CellOffsetSpan>,
}

/// Indexed accessible text projection of a [`TerminalSnapshot`] viewport supporting exact
/// bidirectional `(row, col) <-> char / UTF-16` offset mapping for UIA `ITextProvider`,
/// `NSAccessibility`, and AT-SPI `AccessibleText`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalTextIndex {
    text: String,
    rows: usize,
    cols: usize,
    char_len: usize,
    utf16_len: usize,
    row_indices: Vec<RowTextIndex>,
}

impl TerminalTextIndex {
    /// Extracts viewport text and builds full per-cell char/UTF-16 offset maps from `snapshot`.
    #[must_use]
    pub fn from_snapshot(snapshot: &TerminalSnapshot) -> Self {
        let rows = snapshot.rows.len();
        let cols = snapshot.size.cols as usize;
        let mut text = String::with_capacity(rows.saturating_mul(cols.min(120) + 1));
        let mut row_indices = Vec::with_capacity(rows);

        let mut char_offset = 0usize;
        let mut utf16_offset = 0usize;

        for (row_idx, row) in snapshot.rows.iter().enumerate() {
            if row_idx > 0 {
                text.push('\n');
                char_offset += 1;
                utf16_offset += 1;
            }

            let byte_start = text.len();
            let char_start = char_offset;
            let utf16_start = utf16_offset;
            let trimmed_cols = visible_row_col_limit(row);
            let mut spans = Vec::with_capacity(trimmed_cols);

            let mut col = 0usize;
            while col < trimmed_cols {
                let cell = row.cells[col];
                if cell
                    .flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    col += 1;
                    continue;
                }

                let c_start = char_offset;
                let u16_start = utf16_offset;

                let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
                text.push(ch);
                char_offset += 1;
                utf16_offset += ch.len_utf16();

                if cell.flags.contains(CellFlags::HAS_ZEROWIDTH)
                    && let Some(zw) = row
                        .extra(cell.extra_idx)
                        .and_then(|e| e.zerowidth.as_deref())
                {
                    for zch in zw.chars() {
                        text.push(zch);
                        char_offset += 1;
                        utf16_offset += zch.len_utf16();
                    }
                }

                let col_span = if cell.flags.contains(CellFlags::WIDE_CHAR)
                    && col + 1 < row.cells.len()
                    && row.cells[col + 1]
                        .flags
                        .contains(CellFlags::WIDE_CHAR_SPACER)
                {
                    2
                } else {
                    1
                };

                spans.push(CellOffsetSpan {
                    col,
                    col_span,
                    char_start: c_start,
                    char_end: char_offset,
                    utf16_start: u16_start,
                    utf16_end: utf16_offset,
                });

                col += col_span;
            }

            row_indices.push(RowTextIndex {
                byte_start,
                byte_end: text.len(),
                char_start,
                char_end: char_offset,
                utf16_start,
                utf16_end: utf16_offset,
                trimmed_cols,
                spans,
            });
        }

        Self {
            text,
            rows,
            cols,
            char_len: char_offset,
            utf16_len: utf16_offset,
            row_indices,
        }
    }

    /// Full accessible viewport text with `\n` line separators and trimmed trailing spaces.
    #[inline]
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Number of indexed viewport rows.
    #[inline]
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Viewport column width.
    #[inline]
    #[must_use]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Total Unicode scalar (`char`) length of [`Self::text`].
    #[inline]
    #[must_use]
    pub const fn char_len(&self) -> usize {
        self.char_len
    }

    /// Total UTF-16 code-unit length of [`Self::text`] (Windows UIA / macOS NSAccessibility).
    #[inline]
    #[must_use]
    pub const fn utf16_len(&self) -> usize {
        self.utf16_len
    }

    /// Returns the trimmed UTF-8 text of viewport `row`.
    #[must_use]
    pub fn line_text(&self, row: usize) -> Option<&str> {
        let info = self.row_indices.get(row)?;
        self.text.get(info.byte_start..info.byte_end)
    }

    /// Returns the Unicode `char` offset range of viewport `row` (excluding `\n`).
    #[must_use]
    pub fn line_char_range(&self, row: usize) -> Option<Range<usize>> {
        let info = self.row_indices.get(row)?;
        Some(info.char_start..info.char_end)
    }

    /// Returns the UTF-16 code-unit offset range of viewport `row` (excluding `\n`).
    #[must_use]
    pub fn line_utf16_range(&self, row: usize) -> Option<Range<usize>> {
        let info = self.row_indices.get(row)?;
        Some(info.utf16_start..info.utf16_end)
    }

    /// Maps viewport `(row, col)` to its Unicode scalar (`char`) offset in [`Self::text`].
    ///
    /// Wide-character spacer cells resolve cleanly to their owning leading cell; columns past the
    /// row's trimmed visible content clamp to the row's end offset.
    #[must_use]
    pub fn cell_to_char_offset(&self, row: usize, col: usize) -> Option<usize> {
        let info = self.row_indices.get(row)?;
        if col >= info.trimmed_cols {
            return Some(info.char_end);
        }
        match info
            .spans
            .binary_search_by(|span| compare_col_to_span(col, span))
        {
            Ok(idx) => Some(info.spans[idx].char_start),
            Err(idx) => info
                .spans
                .get(idx)
                .map_or(Some(info.char_end), |s| Some(s.char_start)),
        }
    }

    /// Maps viewport `(row, col)` to its UTF-16 code-unit offset in [`Self::text`].
    #[must_use]
    pub fn cell_to_utf16_offset(&self, row: usize, col: usize) -> Option<usize> {
        let info = self.row_indices.get(row)?;
        if col >= info.trimmed_cols {
            return Some(info.utf16_end);
        }
        match info
            .spans
            .binary_search_by(|span| compare_col_to_span(col, span))
        {
            Ok(idx) => Some(info.spans[idx].utf16_start),
            Err(idx) => info
                .spans
                .get(idx)
                .map_or(Some(info.utf16_end), |s| Some(s.utf16_start)),
        }
    }

    /// Maps a Unicode scalar (`char`) offset back to viewport `(row, col)`.
    #[must_use]
    pub fn char_offset_to_cell(&self, offset: usize) -> Option<(usize, usize)> {
        if self.row_indices.is_empty() || offset > self.char_len {
            return None;
        }
        let row_idx = self
            .row_indices
            .partition_point(|r| r.char_end < offset)
            .min(self.row_indices.len() - 1);
        let row = &self.row_indices[row_idx];
        if offset >= row.char_end {
            return Some((row_idx, row.trimmed_cols));
        }
        for span in &row.spans {
            if offset >= span.char_start && offset < span.char_end {
                return Some((row_idx, span.col));
            }
        }
        Some((row_idx, row.trimmed_cols))
    }

    /// Maps a UTF-16 code-unit offset back to viewport `(row, col)` (surrogate pairs snap cleanly
    /// to their owning character cell).
    #[must_use]
    pub fn utf16_offset_to_cell(&self, offset: usize) -> Option<(usize, usize)> {
        if self.row_indices.is_empty() || offset > self.utf16_len {
            return None;
        }
        let row_idx = self
            .row_indices
            .partition_point(|r| r.utf16_end < offset)
            .min(self.row_indices.len() - 1);
        let row = &self.row_indices[row_idx];
        if offset >= row.utf16_end {
            return Some((row_idx, row.trimmed_cols));
        }
        for span in &row.spans {
            if offset >= span.utf16_start && offset < span.utf16_end {
                return Some((row_idx, span.col));
            }
        }
        Some((row_idx, row.trimmed_cols))
    }

    /// Computes the viewport-clamped Unicode `char` range covered by `selection`.
    #[must_use]
    pub fn selection_char_range(
        &self,
        selection: &TerminalSelection,
        display_offset: usize,
    ) -> Option<Range<usize>> {
        let (start_row, start_col, end_row, end_col) =
            self.viewport_selection_bounds(selection, display_offset)?;
        let start = self.cell_to_char_offset(start_row, start_col)?;
        let end = self.cell_to_char_offset(end_row, end_col.saturating_add(1))?;
        Some(start..end.max(start))
    }

    /// Computes the viewport-clamped UTF-16 code-unit range covered by `selection`.
    #[must_use]
    pub fn selection_utf16_range(
        &self,
        selection: &TerminalSelection,
        display_offset: usize,
    ) -> Option<Range<usize>> {
        let (start_row, start_col, end_row, end_col) =
            self.viewport_selection_bounds(selection, display_offset)?;
        let start = self.cell_to_utf16_offset(start_row, start_col)?;
        let end = self.cell_to_utf16_offset(end_row, end_col.saturating_add(1))?;
        Some(start..end.max(start))
    }

    /// Extracts the selected viewport text (supporting both linear and rectangular block selections).
    #[must_use]
    pub fn selected_text(
        &self,
        selection: &TerminalSelection,
        display_offset: usize,
    ) -> Option<String> {
        let (start_row, start_col, end_row, end_col) =
            self.viewport_selection_bounds(selection, display_offset)?;
        let mut out = String::new();
        for row_idx in start_row..=end_row {
            if row_idx > start_row {
                out.push('\n');
            }
            let row = self.row_indices.get(row_idx)?;
            let (col_lo, col_hi) = if selection.block {
                (start_col.min(end_col), start_col.max(end_col))
            } else {
                let lo = if row_idx == start_row { start_col } else { 0 };
                let hi = if row_idx == end_row {
                    end_col
                } else {
                    row.trimmed_cols.saturating_sub(1)
                };
                (lo, hi)
            };
            if row.spans.is_empty() || col_lo > col_hi {
                continue;
            }
            let row_slice = self.text.get(row.byte_start..row.byte_end)?;
            let mut chars_iter = row_slice.chars();
            let mut consumed_chars = 0usize;
            for span in &row.spans {
                let rel_start = span.char_start - row.char_start;
                let rel_end = span.char_end - row.char_start;
                while consumed_chars < rel_start {
                    let _ = chars_iter.next();
                    consumed_chars += 1;
                }
                let overlaps = span.col + span.col_span > col_lo && span.col <= col_hi;
                while consumed_chars < rel_end {
                    if let Some(ch) = chars_iter.next()
                        && overlaps
                    {
                        out.push(ch);
                    }
                    consumed_chars += 1;
                }
            }
        }
        Some(out)
    }

    fn viewport_selection_bounds(
        &self,
        selection: &TerminalSelection,
        display_offset: usize,
    ) -> Option<(usize, usize, usize, usize)> {
        if self.rows == 0 {
            return None;
        }
        let (start_pt, end_pt) = selection.ordered();
        let offset = i32::try_from(display_offset).unwrap_or(i32::MAX);
        let max_row = i32::try_from(self.rows - 1).unwrap_or(i32::MAX);

        let raw_start_row = start_pt.line.saturating_add(offset);
        let raw_end_row = end_pt.line.saturating_add(offset);
        if raw_end_row < 0 || raw_start_row > max_row {
            return None;
        }

        let start_row = usize::try_from(raw_start_row.clamp(0, max_row)).unwrap_or(0);
        let end_row = usize::try_from(raw_end_row.clamp(0, max_row)).unwrap_or(0);
        let start_col = if raw_start_row < 0 { 0 } else { start_pt.col };
        let end_col = if raw_end_row > max_row {
            self.cols.saturating_sub(1)
        } else {
            end_pt.col
        };
        Some((start_row, start_col, end_row, end_col))
    }
}

fn compare_col_to_span(col: usize, span: &CellOffsetSpan) -> std::cmp::Ordering {
    if col < span.col {
        std::cmp::Ordering::Greater
    } else if col >= span.col + span.col_span {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Equal
    }
}

fn visible_row_col_limit(row: &TerminalRow) -> usize {
    if let Some(last) = row.last_visible_col {
        let mut limit = (last as usize + 1).min(row.cells.len());
        // Include trailing spacer if the last visible cell is wide.
        if limit < row.cells.len() && row.cells[limit].flags.contains(CellFlags::WIDE_CHAR_SPACER) {
            limit += 1;
        }
        // Trim plain trailing spaces even if `last_visible_col` counted a styled blank cell.
        while limit > 0 {
            let cell = row.cells[limit - 1];
            if cell.ch == ' '
                && !cell
                    .flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::HAS_ZEROWIDTH)
            {
                limit -= 1;
            } else {
                break;
            }
        }
        return limit;
    }
    // Fallback scan if `last_visible_col` was not precomputed by a synthetic test row.
    let mut limit = row.cells.len();
    while limit > 0 {
        let cell = row.cells[limit - 1];
        if (cell.ch == ' ' || cell.ch == '\0')
            && !cell
                .flags
                .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::HAS_ZEROWIDTH)
        {
            limit -= 1;
        } else {
            break;
        }
    }
    limit
}

/// Accessible summary of the terminal cursor, selection, hyperlink, and interactive mode state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCursorA11ySummary {
    pub row: usize,
    pub col: usize,
    pub char_offset: usize,
    pub utf16_offset: usize,
    pub visible: bool,
    pub current_char: Option<char>,
    pub current_line: String,
    pub active_hyperlink: Option<String>,
    pub vi_mode: bool,
    pub hints_mode: bool,
    pub selection_range_char: Option<Range<usize>>,
    pub selection_range_utf16: Option<Range<usize>>,
    pub selected_text: Option<String>,
    pub summary_text: String,
}

/// Tuning parameters for live announcement throttling, deduplication, and bounded delta speech.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnouncementQueueConfig {
    /// Minimum spacing between consecutive [`A11yLivePoliteness::Polite`] announcements.
    pub throttle_ms: u64,
    /// Window during which identical announcement messages are deduplicated.
    pub dedup_window_ms: u64,
    /// Maximum number of queued announcements retained at once.
    pub max_queue_len: usize,
    /// Maximum number of characters spoken for a single terminal output delta.
    pub max_output_delta_chars: usize,
    /// Maximum number of raw lines concatenated before switching to a line-count summary.
    pub max_output_delta_lines: usize,
}

impl Default for AnnouncementQueueConfig {
    fn default() -> Self {
        Self {
            throttle_ms: 150,
            dedup_window_ms: 1_500,
            max_queue_len: 32,
            max_output_delta_chars: 240,
            max_output_delta_lines: 4,
        }
    }
}

/// Stateful adapter bridging [`TerminalSnapshot`] updates into accessible viewport text,
/// cursor/selection summaries, and bounded screen-reader announcements.
#[derive(Clone, Debug)]
pub struct TerminalA11yAdapter {
    locale: Locale,
    config: AnnouncementQueueConfig,
    last_generation: Option<u64>,
    last_rows: Vec<(u64, String)>,
    last_vi_mode: bool,
    last_hints_mode: bool,
    last_alt_screen: bool,
    last_polite_ms: Option<u64>,
    recent_messages: VecDeque<(String, u64)>,
    queue: VecDeque<A11yAnnouncement>,
    latest_index: Option<TerminalTextIndex>,
    latest_cursor_summary: Option<TerminalCursorA11ySummary>,
}

impl Default for TerminalA11yAdapter {
    fn default() -> Self {
        Self::new(Locale::En)
    }
}

impl TerminalA11yAdapter {
    /// Creates a new [`TerminalA11yAdapter`] formatted for `locale`.
    #[must_use]
    pub fn new(locale: Locale) -> Self {
        Self::with_config(locale, AnnouncementQueueConfig::default())
    }

    /// Creates a new [`TerminalA11yAdapter`] with explicit throttling and queue limits.
    #[must_use]
    pub fn with_config(locale: Locale, config: AnnouncementQueueConfig) -> Self {
        Self {
            locale,
            config,
            last_generation: None,
            last_rows: Vec::new(),
            last_vi_mode: false,
            last_hints_mode: false,
            last_alt_screen: false,
            last_polite_ms: None,
            recent_messages: VecDeque::new(),
            queue: VecDeque::new(),
            latest_index: None,
            latest_cursor_summary: None,
        }
    }

    /// Returns the active announcement/summary [`Locale`].
    #[inline]
    #[must_use]
    pub const fn locale(&self) -> Locale {
        self.locale
    }

    /// Switches the adapter's bilingual [`Locale`] (`en` or `zh-CN`).
    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    /// Extracts a standalone [`TerminalTextIndex`] from `snapshot`.
    #[must_use]
    pub fn extract_text_index(snapshot: &TerminalSnapshot) -> TerminalTextIndex {
        TerminalTextIndex::from_snapshot(snapshot)
    }

    /// Extracts both a [`TerminalTextIndex`] and matching [`TerminalCursorA11ySummary`] in a single
    /// viewport pass, avoiding duplicate grid scans when mirroring live GPUI synthetic subtrees.
    #[must_use]
    pub fn extract_index_and_summary(
        locale: Locale,
        snapshot: &TerminalSnapshot,
        mode_state: &TerminalA11yModeState,
    ) -> (TerminalTextIndex, TerminalCursorA11ySummary) {
        let index = TerminalTextIndex::from_snapshot(snapshot);
        let vi_mode = mode_state.vi_mode || snapshot.mode.contains(TerminalModeFlags::VI_MODE);
        let summary = build_cursor_summary(locale, snapshot, &index, mode_state, vi_mode);
        (index, summary)
    }

    /// Synchronizes the adapter against the latest [`TerminalSnapshot`] and mode overlay state.
    ///
    /// Rebuilds the text index when `snapshot.generation` advances, updates cursor/selection
    /// summaries, announces Vi / Hints / Alt-Screen mode transitions, and enqueues bounded
    /// live output deltas when new non-blank output lines arrive.
    pub fn sync_snapshot(
        &mut self,
        snapshot: &TerminalSnapshot,
        mode_state: &TerminalA11yModeState,
        now_ms: u64,
    ) -> &TerminalCursorA11ySummary {
        let generation_changed = self.last_generation != Some(snapshot.generation);
        let first_sync = self.last_generation.is_none();

        if generation_changed || self.latest_index.is_none() {
            self.latest_index = Some(TerminalTextIndex::from_snapshot(snapshot));
            self.last_generation = Some(snapshot.generation);
        }

        let vi_mode = mode_state.vi_mode || snapshot.mode.contains(TerminalModeFlags::VI_MODE);
        let hints_mode = mode_state.hints_mode;
        let alt_screen = snapshot.mode.contains(TerminalModeFlags::ALT_SCREEN);

        // Mode transition announcements (after initial sync so startup stays quiet).
        if !first_sync {
            if vi_mode != self.last_vi_mode {
                let msg = if vi_mode {
                    a11y_text(self.locale, "announce.vi_entered")
                } else {
                    a11y_text(self.locale, "announce.vi_exited")
                };
                self.enqueue_announcement(msg, A11yLivePoliteness::Assertive, now_ms);
            }
            if hints_mode != self.last_hints_mode {
                let msg = if hints_mode {
                    if mode_state.hints_count > 0 {
                        let count = mode_state.hints_count.to_string();
                        a11y_format(self.locale, "announce.hints_entered", &[("count", &count)])
                    } else {
                        a11y_text(self.locale, "announce.hints_entered_empty").to_string()
                    }
                } else {
                    a11y_text(self.locale, "announce.hints_exited").to_string()
                };
                self.enqueue_announcement(msg, A11yLivePoliteness::Assertive, now_ms);
            }
            if alt_screen != self.last_alt_screen {
                let msg = if alt_screen {
                    a11y_text(self.locale, "announce.alt_screen_entered")
                } else {
                    a11y_text(self.locale, "announce.alt_screen_exited")
                };
                self.enqueue_announcement(msg, A11yLivePoliteness::Polite, now_ms);
            }
        }

        self.last_vi_mode = vi_mode;
        self.last_hints_mode = hints_mode;
        self.last_alt_screen = alt_screen;

        // Compute bounded new-output deltas on primary screen when viewport text changed.
        if generation_changed {
            let current_rows: Vec<(u64, String)> = {
                let index = self
                    .latest_index
                    .as_ref()
                    .expect("text index populated above");
                snapshot
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        (
                            r.content_hash,
                            index.line_text(i).unwrap_or_default().to_string(),
                        )
                    })
                    .collect()
            };

            if !first_sync && !alt_screen {
                let delta_lines = collect_new_output_lines(&self.last_rows, &current_rows);
                if !delta_lines.is_empty() {
                    let message = format_bounded_output_delta(
                        self.locale,
                        &delta_lines,
                        self.config.max_output_delta_lines,
                        self.config.max_output_delta_chars,
                    );
                    self.enqueue_announcement(message, A11yLivePoliteness::Polite, now_ms);
                }
            }
            self.last_rows = current_rows;
        }

        let index = self
            .latest_index
            .as_ref()
            .expect("text index populated above");
        let summary = build_cursor_summary(self.locale, snapshot, index, mode_state, vi_mode);
        self.latest_cursor_summary = Some(summary);
        self.latest_cursor_summary
            .as_ref()
            .expect("cursor summary populated above")
    }

    /// Enqueues a bilingual announcement when an OSC 133 command completes.
    pub fn announce_command_finished(
        &mut self,
        command: Option<&str>,
        exit_code: Option<i32>,
        now_ms: u64,
    ) -> bool {
        let code = exit_code.unwrap_or(0);
        let cmd_clean = command.map(str::trim).filter(|s| !s.is_empty());
        let (msg, politeness) = match (cmd_clean, code) {
            (Some(cmd), 0) => (
                a11y_format(
                    self.locale,
                    "announce.command_ok_named",
                    &[("cmd", &truncate_chars(cmd, 64))],
                ),
                A11yLivePoliteness::Polite,
            ),
            (None, 0) => (
                a11y_text(self.locale, "announce.command_ok").to_string(),
                A11yLivePoliteness::Polite,
            ),
            (Some(cmd), exit) => {
                let code_s = exit.to_string();
                (
                    a11y_format(
                        self.locale,
                        "announce.command_exit_named",
                        &[("cmd", &truncate_chars(cmd, 64)), ("code", &code_s)],
                    ),
                    A11yLivePoliteness::Assertive,
                )
            }
            (None, exit) => {
                let code_s = exit.to_string();
                (
                    a11y_format(self.locale, "announce.command_exit", &[("code", &code_s)]),
                    A11yLivePoliteness::Assertive,
                )
            }
        };
        self.enqueue_announcement(msg, politeness, now_ms)
    }

    /// Enqueues a bilingual announcement for an in-band terminal notification (OSC 9 / 99 / 777).
    pub fn announce_notification(
        &mut self,
        notification: &TerminalNotification,
        now_ms: u64,
    ) -> bool {
        let body = notification.body.trim();
        let title = notification
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if body.is_empty() && title.is_none() {
            return false;
        }
        let msg = match title {
            Some(t) if !body.is_empty() => a11y_format(
                self.locale,
                "announce.notification_titled",
                &[
                    ("title", &truncate_chars(t, 80)),
                    ("body", &truncate_chars(body, 180)),
                ],
            ),
            Some(t) => a11y_format(
                self.locale,
                "announce.notification_body",
                &[("body", &truncate_chars(t, 180))],
            ),
            None => a11y_format(
                self.locale,
                "announce.notification_body",
                &[("body", &truncate_chars(body, 180))],
            ),
        };
        let politeness = match notification.urgency {
            TerminalNotificationUrgency::Critical => A11yLivePoliteness::Assertive,
            TerminalNotificationUrgency::Normal | TerminalNotificationUrgency::Low => {
                A11yLivePoliteness::Polite
            }
        };
        self.enqueue_announcement(msg, politeness, now_ms)
    }

    /// Enqueues an assertive bilingual announcement for multi-line paste confirmation dialogs.
    pub fn announce_paste_confirmation(
        &mut self,
        line_count: usize,
        char_count: usize,
        now_ms: u64,
    ) -> bool {
        let lines = line_count.to_string();
        let chars = char_count.to_string();
        let msg = a11y_format(
            self.locale,
            "announce.paste_confirm",
            &[("lines", &lines), ("chars", &chars)],
        );
        self.enqueue_announcement(msg, A11yLivePoliteness::Assertive, now_ms)
    }

    /// Enqueues an assertive bilingual announcement for dangerous command / operation confirmations.
    pub fn announce_danger_confirmation(&mut self, summary: &str, now_ms: u64) -> bool {
        let trimmed = summary.trim();
        if trimmed.is_empty() {
            return false;
        }
        let msg = a11y_format(
            self.locale,
            "announce.danger_confirm",
            &[("summary", &truncate_chars(trimmed, 160))],
        );
        self.enqueue_announcement(msg, A11yLivePoliteness::Assertive, now_ms)
    }

    /// Enqueues an announcement subject to deduplication, polite throttling, and bounded queue capacity.
    ///
    /// Returns `true` if accepted into the queue, or `false` if ignored/deduplicated/throttled.
    pub fn enqueue_announcement(
        &mut self,
        message: impl Into<String>,
        politeness: A11yLivePoliteness,
        now_ms: u64,
    ) -> bool {
        if politeness == A11yLivePoliteness::Off {
            return false;
        }
        let raw = message.into();
        let normalized = normalize_announcement(&raw);
        if normalized.is_empty() {
            return false;
        }

        // Prune expired deduplication entries.
        while let Some((_, ts)) = self.recent_messages.front() {
            if now_ms.saturating_sub(*ts) > self.config.dedup_window_ms {
                let _ = self.recent_messages.pop_front();
            } else {
                break;
            }
        }

        // Deduplicate identical messages inside the dedup window.
        if self.recent_messages.iter().any(|(msg, ts)| {
            msg == &normalized && now_ms.saturating_sub(*ts) <= self.config.dedup_window_ms
        }) {
            return false;
        }

        // Throttle polite messages to avoid flooding screen readers; assertive alerts pass immediately.
        if politeness == A11yLivePoliteness::Polite
            && let Some(last_ms) = self.last_polite_ms
            && now_ms.saturating_sub(last_ms) < self.config.throttle_ms
        {
            return false;
        }

        // Enforce bounded queue capacity (prefer evicting oldest polite announcement first).
        let cap = self.config.max_queue_len.max(1);
        if self.queue.len() >= cap {
            if let Some(polite_idx) = self
                .queue
                .iter()
                .position(|a| a.politeness == A11yLivePoliteness::Polite)
            {
                let _ = self.queue.remove(polite_idx);
            } else {
                let _ = self.queue.pop_front();
            }
        }

        if politeness == A11yLivePoliteness::Polite {
            self.last_polite_ms = Some(now_ms);
        }
        self.recent_messages.push_back((normalized.clone(), now_ms));
        self.queue.push_back(A11yAnnouncement {
            message: normalized,
            politeness,
            timestamp_ms: now_ms,
        });
        true
    }

    /// Drains all pending announcements in FIFO order for platform bridge delivery.
    pub fn drain_announcements(&mut self) -> Vec<A11yAnnouncement> {
        self.queue.drain(..).collect()
    }

    /// Pops the next queued announcement, if any.
    pub fn pop_announcement(&mut self) -> Option<A11yAnnouncement> {
        self.queue.pop_front()
    }

    /// Number of announcements currently queued.
    #[inline]
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.queue.len()
    }

    /// Latest extracted [`TerminalTextIndex`].
    #[inline]
    #[must_use]
    pub fn text_index(&self) -> Option<&TerminalTextIndex> {
        self.latest_index.as_ref()
    }

    /// Latest computed [`TerminalCursorA11ySummary`].
    #[inline]
    #[must_use]
    pub fn cursor_summary(&self) -> Option<&TerminalCursorA11ySummary> {
        self.latest_cursor_summary.as_ref()
    }

    /// Builds an [`A11yNode`] representing this terminal viewport ready for insertion into [`crate::a11y::A11yTree`].
    #[must_use]
    pub fn build_terminal_node(
        &self,
        node_id: A11yNodeId,
        label_override: Option<&str>,
        bounds: A11yBounds,
        focused: bool,
    ) -> A11yNode {
        let label = label_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| a11y_text(self.locale, "terminal.default_label"));
        let mut node = A11yNode::new(node_id, A11yRole::Terminal, label)
            .with_bounds(bounds)
            .with_state(A11yState::new().with_focused(focused))
            .with_live(A11yLivePoliteness::Polite);
        if let Some(summary) = &self.latest_cursor_summary {
            node.description = Some(summary.summary_text.clone());
        }
        if let Some(index) = &self.latest_index {
            node.value = Some(index.text().to_string());
        }
        node
    }
}

fn build_cursor_summary(
    locale: Locale,
    snapshot: &TerminalSnapshot,
    index: &TerminalTextIndex,
    mode_state: &TerminalA11yModeState,
    vi_mode: bool,
) -> TerminalCursorA11ySummary {
    let row = snapshot.cursor.row.min(index.rows().saturating_sub(1));
    let col = snapshot.cursor.col;
    let char_offset = index.cell_to_char_offset(row, col).unwrap_or(0);
    let utf16_offset = index.cell_to_utf16_offset(row, col).unwrap_or(0);
    let current_line = index.line_text(row).unwrap_or_default().to_string();
    let current_char = snapshot.cell_at(col, row).and_then(|c| {
        if c.ch == ' ' || c.ch == '\0' {
            None
        } else {
            Some(c.ch)
        }
    });

    let active_hyperlink = mode_state
        .active_hyperlink
        .as_ref()
        .or_else(|| snapshot.hyperlink_at(col, row))
        .map(|h| h.uri.to_string());

    let selection_range_char = snapshot
        .selection
        .as_ref()
        .and_then(|sel| index.selection_char_range(sel, snapshot.display_offset));
    let selection_range_utf16 = snapshot
        .selection
        .as_ref()
        .and_then(|sel| index.selection_utf16_range(sel, snapshot.display_offset));
    let selected_text = snapshot
        .selection
        .as_ref()
        .and_then(|sel| index.selected_text(sel, snapshot.display_offset))
        .filter(|s| !s.is_empty());

    let row_1 = (row + 1).to_string();
    let col_1 = (col + 1).to_string();
    let mut parts = vec![a11y_format(
        locale,
        "terminal.cursor_pos",
        &[("row", &row_1), ("col", &col_1)],
    )];

    if let Some(ch) = current_char {
        let ch_s = ch.to_string();
        parts.push(a11y_format(
            locale,
            "terminal.cursor_char",
            &[("ch", &ch_s)],
        ));
    } else {
        parts.push(a11y_text(locale, "terminal.cursor_blank").to_string());
    }

    if vi_mode {
        parts.push(a11y_text(locale, "terminal.vi_active").to_string());
    }
    if mode_state.hints_mode {
        parts.push(a11y_text(locale, "terminal.hints_active").to_string());
    }
    if let Some(ref uri) = active_hyperlink {
        parts.push(a11y_format(
            locale,
            "terminal.hyperlink",
            &[("uri", &truncate_chars(uri, 80))],
        ));
    }
    if let Some(ref sel) = selected_text {
        let char_count = sel.chars().count();
        let line_count = sel.lines().count().max(1);
        let chars_s = char_count.to_string();
        if line_count > 1 {
            let lines_s = line_count.to_string();
            parts.push(a11y_format(
                locale,
                "terminal.selection_multiline",
                &[("chars", &chars_s), ("lines", &lines_s)],
            ));
        } else {
            let preview = truncate_chars(sel, 64);
            parts.push(a11y_format(
                locale,
                "terminal.selection_inline",
                &[("chars", &chars_s), ("preview", &preview)],
            ));
        }
    }

    let separator = match locale {
        Locale::ZhCn => "，",
        _ => ", ",
    };

    TerminalCursorA11ySummary {
        row,
        col,
        char_offset,
        utf16_offset,
        visible: snapshot.cursor.visible,
        current_char,
        current_line,
        active_hyperlink,
        vi_mode,
        hints_mode: mode_state.hints_mode,
        selection_range_char,
        selection_range_utf16,
        selected_text,
        summary_text: parts.join(separator),
    }
}

fn collect_new_output_lines(prev: &[(u64, String)], curr: &[(u64, String)]) -> Vec<String> {
    let mut delta = Vec::new();
    for (idx, (hash, line)) in curr.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let changed = match prev.get(idx) {
            Some((prev_hash, prev_line)) => prev_hash != hash && prev_line.trim() != trimmed,
            None => true,
        };
        if changed {
            delta.push(trimmed.to_string());
        }
    }
    delta
}

fn format_bounded_output_delta(
    locale: Locale,
    lines: &[String],
    max_lines: usize,
    max_chars: usize,
) -> String {
    let max_lines = max_lines.max(1);
    let max_chars = max_chars.max(16);
    if lines.len() <= max_lines {
        let joined = lines.join(" | ");
        return truncate_chars(&joined, max_chars);
    }
    let preview_budget = max_chars.saturating_sub(32).max(16);
    let preview = truncate_chars(lines.last().map_or("", String::as_str), preview_budget);
    let count_s = lines.len().to_string();
    a11y_format(
        locale,
        "announce.output_lines",
        &[("lines", &count_s), ("preview", &preview)],
    )
}

fn normalize_announcement(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_ws = true;
    for ch in raw.chars() {
        if ch.is_control() && !ch.is_whitespace() {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{
        CellExtra, CompactCell, NotificationProtocol, PackedColor, RowFlags, SelectionPoint,
        TerminalSize,
    };
    use std::sync::Arc;

    fn make_row(
        cols: usize,
        text: &str,
        hash: u64,
        hyperlink: Option<(usize, usize, &str)>,
    ) -> Arc<TerminalRow> {
        let mut cells = vec![CompactCell::blank(); cols];
        let mut extras: Vec<CellExtra> = Vec::new();
        let mut row_flags = RowFlags::empty();

        let link_extra_idx = hyperlink.map(|(_, _, uri)| {
            extras.push(CellExtra {
                underline_color: None,
                zerowidth: None,
                hyperlink: Some(HyperlinkSpec::new(uri)),
            });
            row_flags |= RowFlags::HAS_HYPERLINKS;
            0u16
        });

        let mut col = 0usize;
        let mut last_vis = None;
        for ch in text.chars() {
            if col >= cols {
                break;
            }
            let is_wide = !ch.is_ascii() && (ch as u32) >= 0x1100;
            let mut flags = CellFlags::empty();
            let mut extra_idx = CompactCell::NO_EXTRA;
            if is_wide {
                flags |= CellFlags::WIDE_CHAR;
                row_flags |= RowFlags::HAS_WIDE_OR_ICON;
            }
            if let Some((ls, le, _)) = hyperlink
                && col >= ls
                && col < le
                && let Some(idx) = link_extra_idx
            {
                flags |= CellFlags::HAS_HYPERLINK;
                extra_idx = idx;
            }
            cells[col] = CompactCell {
                ch,
                fg: PackedColor::DEFAULT_FG,
                bg: PackedColor::DEFAULT_BG,
                flags,
                extra_idx,
            };
            last_vis = Some(u16::try_from(col).unwrap());
            col += 1;
            if is_wide && col < cols {
                let mut spacer_flags = CellFlags::WIDE_CHAR_SPACER;
                let mut spacer_extra = CompactCell::NO_EXTRA;
                if let Some((ls, le, _)) = hyperlink
                    && col >= ls
                    && col < le
                    && let Some(idx) = link_extra_idx
                {
                    spacer_flags |= CellFlags::HAS_HYPERLINK;
                    spacer_extra = idx;
                }
                cells[col] = CompactCell {
                    ch: ' ',
                    fg: PackedColor::DEFAULT_FG,
                    bg: PackedColor::DEFAULT_BG,
                    flags: spacer_flags,
                    extra_idx: spacer_extra,
                };
                col += 1;
            }
        }

        Arc::new(TerminalRow {
            generation: hash,
            content_hash: hash,
            cells: cells.into_boxed_slice(),
            extras: if extras.is_empty() {
                None
            } else {
                Some(extras.into_boxed_slice())
            },
            last_visible_col: last_vis,
            row_flags,
            timestamp_unix_ms: 0,
        })
    }

    fn snapshot_with_rows(rows: Vec<Arc<TerminalRow>>, generation: u64) -> TerminalSnapshot {
        let mut snap =
            TerminalSnapshot::blank(TerminalSize::new(20, u16::try_from(rows.len()).unwrap()));
        snap.rows = Arc::from(rows);
        snap.generation = generation;
        snap
    }

    #[test]
    fn text_index_roundtrips_ascii_cjk_and_surrogate_pair_emoji_offsets() {
        let rows = vec![
            make_row(20, "hi世界!", 1, None),
            make_row(20, "😀ok", 2, None),
            make_row(20, "", 3, None),
        ];
        let snap = snapshot_with_rows(rows, 1);
        let index = TerminalA11yAdapter::extract_text_index(&snap);

        assert_eq!(index.text(), "hi世界!\n😀ok\n");
        assert_eq!(index.line_text(0), Some("hi世界!"));
        assert_eq!(index.line_text(1), Some("😀ok"));
        assert_eq!(index.line_text(2), Some(""));

        // Row 0: 'h'(0), 'i'(1), '世'(2..4), '界'(4..6), '!'(6)
        for col in [0usize, 1, 2, 4, 6] {
            let co = index.cell_to_char_offset(0, col).unwrap();
            assert_eq!(index.char_offset_to_cell(co), Some((0, col)));
            let u16o = index.cell_to_utf16_offset(0, col).unwrap();
            assert_eq!(index.utf16_offset_to_cell(u16o), Some((0, col)));
        }
        // Spacer column (3) snaps cleanly to its owning wide char cell (2)
        assert_eq!(
            index.cell_to_char_offset(0, 3),
            index.cell_to_char_offset(0, 2)
        );

        // Row 1: '😀' occupies 2 columns (0..2), 1 char, and 2 UTF-16 code units!
        let r1_emoji_char = index.cell_to_char_offset(1, 0).unwrap();
        let r1_o_char = index.cell_to_char_offset(1, 2).unwrap();
        assert_eq!(r1_o_char - r1_emoji_char, 1);

        let r1_emoji_u16 = index.cell_to_utf16_offset(1, 0).unwrap();
        let r1_o_u16 = index.cell_to_utf16_offset(1, 2).unwrap();
        assert_eq!(r1_o_u16 - r1_emoji_u16, 2);
        // Mid-surrogate UTF-16 offset resolves safely back to the emoji cell (1, 0)
        assert_eq!(index.utf16_offset_to_cell(r1_emoji_u16 + 1), Some((1, 0)));
        assert_eq!(index.utf16_offset_to_cell(r1_o_u16), Some((1, 2)));
    }

    #[test]
    fn cursor_selection_hyperlink_and_bilingual_mode_announcements_work() {
        let mut snap = snapshot_with_rows(
            vec![
                make_row(20, "open docs now", 1, Some((5, 9, "https://pawsh.dev"))),
                make_row(20, "second line", 2, None),
            ],
            1,
        );
        snap.cursor.row = 0;
        snap.cursor.col = 6; // inside "docs" hyperlink
        snap.selection = Some(TerminalSelection {
            start: SelectionPoint { line: 0, col: 5 },
            end: SelectionPoint { line: 0, col: 8 },
            block: false,
        });

        let mut adapter = TerminalA11yAdapter::new(Locale::En);
        let summary = adapter.sync_snapshot(&snap, &TerminalA11yModeState::default(), 100);
        assert_eq!(
            summary.active_hyperlink.as_deref(),
            Some("https://pawsh.dev")
        );
        assert_eq!(summary.selected_text.as_deref(), Some("docs"));
        assert!(summary.summary_text.contains("Row 1, column 7"));
        assert!(summary.summary_text.contains("https://pawsh.dev"));
        assert!(summary.summary_text.contains("docs"));

        // Enter Vi mode & Hints mode in zh-CN
        adapter.set_locale(Locale::ZhCn);
        let mode = TerminalA11yModeState {
            vi_mode: true,
            hints_mode: true,
            hints_count: 5,
            active_hyperlink: None,
            session_label: None,
        };
        let summary_zh = adapter.sync_snapshot(&snap, &mode, 200);
        assert!(summary_zh.vi_mode);
        assert!(summary_zh.hints_mode);
        assert!(summary_zh.summary_text.contains("第 1 行，第 7 列"));
        assert!(summary_zh.summary_text.contains("Vi 模式"));

        let events = adapter.drain_announcements();
        assert_eq!(events.len(), 2);
        assert!(events[0].message.contains("Vi 模式"));
        assert!(events[1].message.contains('5'));
    }

    #[test]
    fn live_announcement_queue_throttles_deduplicates_and_bounds_bursts() {
        let mut adapter = TerminalA11yAdapter::with_config(
            Locale::En,
            AnnouncementQueueConfig {
                throttle_ms: 200,
                dedup_window_ms: 1_000,
                max_queue_len: 4,
                max_output_delta_chars: 80,
                max_output_delta_lines: 2,
            },
        );

        // Polite throttling suppresses rapid duplicate/burst chatter within 200ms
        assert!(adapter.enqueue_announcement("Output A", A11yLivePoliteness::Polite, 1_000));
        assert!(!adapter.enqueue_announcement("Output B", A11yLivePoliteness::Polite, 1_050));
        // Assertive alerts bypass polite throttle immediately!
        assert!(adapter.enqueue_announcement(
            "Command exited with code 1",
            A11yLivePoliteness::Assertive,
            1_050,
        ));
        // Deduplication blocks identical message within dedup window even after throttle passes
        assert!(!adapter.enqueue_announcement("Output A", A11yLivePoliteness::Polite, 1_300));
        // Same message allowed again once dedup window expires
        assert!(adapter.enqueue_announcement("Output A", A11yLivePoliteness::Polite, 2_100));

        // Command exit, OSC notification, paste/danger confirmation
        assert!(adapter.announce_command_finished(Some("cargo test"), Some(101), 2_200));
        assert!(adapter.announce_notification(
            &TerminalNotification {
                protocol: NotificationProtocol::Osc777,
                id: None,
                title: Some("Build".to_string()),
                body: "Failed".to_string(),
                urgency: TerminalNotificationUrgency::Critical,
                occasion: None,
            },
            2_300,
        ));
        assert!(adapter.announce_paste_confirmation(12, 450, 2_400));
        assert!(adapter.announce_danger_confirmation("rm -rf /", 2_500));

        // Queue stays strictly bounded to max_queue_len (4) and keeps assertive alerts!
        let drained = adapter.drain_announcements();
        assert_eq!(drained.len(), 4);
        assert!(
            drained
                .iter()
                .all(|a| a.politeness == A11yLivePoliteness::Assertive)
        );
    }

    #[test]
    fn output_delta_summarizes_large_bursts_without_flooding() {
        let mut adapter = TerminalA11yAdapter::with_config(
            Locale::En,
            AnnouncementQueueConfig {
                throttle_ms: 50,
                dedup_window_ms: 500,
                max_queue_len: 8,
                max_output_delta_chars: 90,
                max_output_delta_lines: 2,
            },
        );

        let snap1 = snapshot_with_rows(vec![make_row(20, "$ ls", 1, None); 5], 1);
        adapter.sync_snapshot(&snap1, &TerminalA11yModeState::default(), 100);
        assert_eq!(adapter.pending_count(), 0); // initial sync is quiet

        let snap2 = snapshot_with_rows(
            vec![
                make_row(20, "line 1", 10, None),
                make_row(20, "line 2", 11, None),
                make_row(20, "line 3", 12, None),
                make_row(20, "final line", 13, None),
                make_row(20, "", 14, None),
            ],
            2,
        );
        adapter.sync_snapshot(&snap2, &TerminalA11yModeState::default(), 200);
        let events = adapter.drain_announcements();
        assert_eq!(events.len(), 1);
        assert!(events[0].message.contains("4 new lines"));
        assert!(events[0].message.contains("final line"));
    }
}
