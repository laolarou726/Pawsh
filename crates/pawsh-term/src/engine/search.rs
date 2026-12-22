//! High-performance scrollback & viewport search engine.
//!
//! Provides two complementary APIs:
//! - Legacy direct helpers [`TerminalEngine::search_text`] and
//!   [`TerminalEngine::search_text_with_options`] (kept 100% backward-compatible).
//! - Lazily materialized, chunked [`SearchIndex`] powering the console search plugin:
//!   - Partitioned into 512-line immutable `Arc<TextPage>` blocks anchored by monotonic
//!     `abs_line: u64` (never shifts when live PTY lines arrive or old lines evict).
//!   - Pure-ASCII pages map `byte_offset == column` with zero extra metadata; sparse
//!     per-row `RowColMap`s are allocated only for rows containing wide CJK/emoji or
//!     zero-width combining characters.
//!   - Cooperative bounded-slice extraction (`EXTRACT_SLICE_ROWS = 2_048`) yields between
//!     slices so VTE parsing and 120 Hz UI frames never stall, while search execution runs
//!     completely unlocked against resident `Arc<TextPage>` buffers.
//!   - SIMD-accelerated matching via `memchr::memmem`, `aho_corasick` (ASCII CI), and
//!     `regex::bytes` (regex & Unicode CI), with literal prefix-narrowing fast path and
//!     per-page atomic cancellation.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, Input};
use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use memchr::memmem;
use pawsh_core::{SearchMatch, SearchMatchSnapshot, SearchQuery, SessionScrollMetrics};
use regex::bytes::RegexBuilder;

use super::TerminalEngine;

/// Number of terminal lines grouped into each aligned [`TextPage`].
pub const SEARCH_PAGE_LINES: usize = 512;

/// Maximum number of matches materialized in a single [`SearchMatchSnapshot`].
/// When exceeded, `SearchMatchSnapshot::capped` is set to `true`.
pub const MAX_SEARCH_MATCHES: usize = 100_000;

/// Maximum number of grid rows extracted per engine mutex acquisition during cooperative sync.
pub const EXTRACT_SLICE_ROWS: usize = 2_048;

const WIDE_OR_SPACER: AlacFlags = AlacFlags::WIDE_CHAR
    .union(AlacFlags::WIDE_CHAR_SPACER)
    .union(AlacFlags::LEADING_WIDE_CHAR_SPACER);

// ---------------------------------------------------------------------------
// Engine scroll navigation & metrics helpers
// ---------------------------------------------------------------------------

impl TerminalEngine {
    /// Returns lightweight scrollback and absolute-line metrics for search and minimap UIs.
    pub fn scroll_metrics(&self) -> SessionScrollMetrics {
        let grid = self.term.grid();
        let display_offset = grid.display_offset();
        let history_size = grid.history_size();
        let screen_rows = grid.screen_lines();
        let total_lines = history_size.saturating_add(screen_rows);
        let abs_top_line = self
            .abs_tracker
            .abs_line_zero
            .saturating_sub(display_offset as u64);
        SessionScrollMetrics {
            display_offset,
            history_size,
            screen_rows,
            abs_top_line,
            total_lines,
            generation: self.generation,
        }
    }

    /// Sets the scrollback `display_offset` directly (`0` = live bottom, clamped to `history_len()`).
    /// Returns `true` if the viewport offset changed.
    pub fn set_display_offset(&mut self, target_offset: usize) -> bool {
        let history = self.term.grid().history_size();
        let clamped = target_offset.min(history);
        let current = self.term.grid().display_offset();
        if clamped == current {
            return false;
        }
        let delta =
            i64::try_from(clamped).unwrap_or(i64::MAX) - i64::try_from(current).unwrap_or(i64::MAX);
        let delta_i32 = i32::try_from(delta).unwrap_or(if delta < 0 { i32::MIN } else { i32::MAX });
        self.scroll_lines(delta_i32);
        self.term.grid().display_offset() != current
    }

    /// Ensures monotonic `abs_line` is visible in the viewport, vertically centering it when
    /// it currently lies outside the visible rows. Returns `true` if the viewport scrolled.
    pub fn scroll_to_abs_line(&mut self, abs_line: u64) -> bool {
        let grid = self.term.grid();
        let history = grid.history_size();
        let screen_rows = grid.screen_lines().max(1);
        let current_offset = grid.display_offset();
        let abs_line_zero = self.abs_tracker.abs_line_zero;
        let current_abs_top = abs_line_zero.saturating_sub(current_offset as u64);
        let current_abs_end = current_abs_top.saturating_add(screen_rows as u64);

        // Already visible inside the viewport: avoid jarring jumps when stepping across
        // consecutive matches on the same screen.
        if abs_line >= current_abs_top && abs_line < current_abs_end {
            return false;
        }

        let desired_top = abs_line.saturating_sub((screen_rows / 2) as u64);
        let target_offset = usize::try_from(abs_line_zero.saturating_sub(desired_top))
            .unwrap_or(usize::MAX)
            .min(history);
        self.set_display_offset(target_offset)
    }
}

// ---------------------------------------------------------------------------
// Chunked Immutable TextPage & High-Performance SearchIndex
// ---------------------------------------------------------------------------

/// Sparse byte-offset-to-column map stored ONLY for rows containing non-ASCII,
/// wide (CJK/emoji), or zero-width combining characters.
#[derive(Debug)]
struct RowColMap {
    /// Sorted `(rel_byte_offset_in_row, col_start, col_end)` entries per UTF-8 codepoint.
    entries: Box<[(u32, u16, u16)]>,
}

/// Immutable aligned block of up to [`SEARCH_PAGE_LINES`] contiguous UTF-8 terminal rows.
#[derive(Debug)]
pub struct TextPage {
    abs_start: u64,
    row_count: u16,
    is_ascii: bool,
    /// True once every row in this page sits strictly in scrollback (`abs_end < abs_line_zero`),
    /// making it permanently immutable until terminal resize, reset, or ring eviction.
    sealed: bool,
    /// Contiguous UTF-8 bytes of all rows, each terminated by `\n`.
    bytes: Box<[u8]>,
    /// Start byte offset of each row (`len == row_count + 1`).
    /// Row `r` spans `bytes[line_offsets[r] .. line_offsets[r + 1] - 1]`.
    line_offsets: Box<[u32]>,
    /// Sparse `(row_idx_in_page, RowColMap)` sorted by `row_idx_in_page` (empty when `is_ascii`).
    non_ascii_rows: Box<[(u16, RowColMap)]>,
}

impl TextPage {
    #[inline]
    fn abs_end(&self) -> u64 {
        self.abs_start
            .saturating_add(u64::from(self.row_count).saturating_sub(1))
    }

    /// Maps a byte span `[rel_start, rel_end)` inside `row_idx` to half-open terminal columns.
    #[inline]
    fn byte_span_to_cols(&self, row_idx: u16, rel_start: usize, rel_end: usize) -> (u16, u16) {
        if self.is_ascii {
            return (
                super::usize_to_u16_sat(rel_start),
                super::usize_to_u16_sat(rel_end),
            );
        }
        let Ok(map_idx) = self
            .non_ascii_rows
            .binary_search_by_key(&row_idx, |&(r, _)| r)
        else {
            return (
                super::usize_to_u16_sat(rel_start),
                super::usize_to_u16_sat(rel_end),
            );
        };

        let entries = &self.non_ascii_rows[map_idx].1.entries;
        if entries.is_empty() {
            return (0, 0);
        }
        let start_u32 = u32::try_from(rel_start).unwrap_or(u32::MAX);
        let end_u32 = u32::try_from(rel_end).unwrap_or(u32::MAX);

        let s_pos = entries.partition_point(|&(b, _, _)| b < start_u32);
        let start_col = if s_pos < entries.len() && entries[s_pos].0 == start_u32 {
            entries[s_pos].1
        } else {
            entries[s_pos.saturating_sub(1)].1
        };

        let e_pos = entries.partition_point(|&(b, _, _)| b < end_u32);
        let end_col = if e_pos > 0 {
            entries[e_pos - 1].2
        } else {
            start_col.saturating_add(1)
        };
        (start_col, end_col.max(start_col))
    }
}

/// Reusable temporary buffers used while building [`TextPage`] blocks.
#[derive(Default)]
struct PageExtractScratch {
    bytes: Vec<u8>,
    offsets: Vec<u32>,
    non_ascii: Vec<(u16, RowColMap)>,
    col_entries: Vec<(u32, u16, u16)>,
}

/// Extracts `[abs_start ..= abs_start + row_count - 1]` from `engine` into a compact [`TextPage`].
fn extract_text_page(
    engine: &TerminalEngine,
    abs_start: u64,
    row_count: u16,
    sealed: bool,
    scratch: &mut PageExtractScratch,
) -> TextPage {
    let grid = engine.term.grid();
    let cols = grid.columns();
    let min_line = grid.topmost_line().0;
    let max_line = grid.bottommost_line().0;

    scratch.bytes.clear();
    scratch.offsets.clear();
    scratch.non_ascii.clear();

    let count_usize = usize::from(row_count);
    scratch
        .bytes
        .reserve(count_usize.saturating_mul(cols.min(96)));
    scratch.offsets.reserve(count_usize + 1);
    scratch.offsets.push(0);

    let mut page_is_ascii = true;
    let mut utf8_buf = [0u8; 4];

    for r in 0..row_count {
        let abs_line = abs_start.saturating_add(u64::from(r));
        let row_start_byte = scratch.bytes.len();

        if let Some(grid_line) = engine.abs_tracker.abs_to_line(abs_line)
            && grid_line.0 >= min_line
            && grid_line.0 <= max_line
        {
            let row = &grid[grid_line];
            let occupied = row.line_length().0.min(cols);

            if occupied > 0 {
                // Fast path: assume pure single-width ASCII with no combining marks.
                let mut row_is_ascii = true;
                for col in 0..occupied {
                    let cell = &row[Column(col)];
                    let ch = cell.c;
                    if (ch as u32) < 0x80
                        && !cell.flags.intersects(WIDE_OR_SPACER)
                        && cell.zerowidth().is_none()
                    {
                        let byte = ch as u8;
                        scratch.bytes.push(if byte == b'\n' { b' ' } else { byte });
                    } else {
                        row_is_ascii = false;
                        break;
                    }
                }

                if !row_is_ascii {
                    page_is_ascii = false;
                    scratch.bytes.truncate(row_start_byte);
                    scratch.col_entries.clear();

                    for col in 0..occupied {
                        let cell = &row[Column(col)];
                        if cell.flags.intersects(
                            AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER,
                        ) {
                            continue;
                        }
                        let col_start = super::usize_to_u16_sat(col);
                        let span = if cell.flags.contains(AlacFlags::WIDE_CHAR) {
                            2u16
                        } else {
                            1u16
                        };
                        let col_end = col_start.saturating_add(span);

                        let ch = if cell.c == '\n' { ' ' } else { cell.c };
                        let rel_byte =
                            u32::try_from(scratch.bytes.len() - row_start_byte).unwrap_or(u32::MAX);
                        scratch.col_entries.push((rel_byte, col_start, col_end));
                        let encoded = ch.encode_utf8(&mut utf8_buf);
                        scratch.bytes.extend_from_slice(encoded.as_bytes());

                        if let Some(zw) = cell.zerowidth() {
                            for &zc in zw {
                                let zc_safe = if zc == '\n' { ' ' } else { zc };
                                let z_rel = u32::try_from(scratch.bytes.len() - row_start_byte)
                                    .unwrap_or(u32::MAX);
                                scratch.col_entries.push((z_rel, col_start, col_end));
                                let z_enc = zc_safe.encode_utf8(&mut utf8_buf);
                                scratch.bytes.extend_from_slice(z_enc.as_bytes());
                            }
                        }
                    }

                    scratch.non_ascii.push((
                        r,
                        RowColMap {
                            entries: scratch.col_entries.as_slice().into(),
                        },
                    ));
                }
            }
        }

        scratch.bytes.push(b'\n');
        scratch
            .offsets
            .push(u32::try_from(scratch.bytes.len()).unwrap_or(u32::MAX));
    }

    TextPage {
        abs_start,
        row_count,
        is_ascii: page_is_ascii,
        sealed,
        bytes: scratch.bytes.as_slice().into(),
        line_offsets: scratch.offsets.as_slice().into(),
        non_ascii_rows: std::mem::take(&mut scratch.non_ascii).into_boxed_slice(),
    }
}

/// Per-session lazily materialized chunked scrollback search cache.
///
/// Created only while console search is open and dropped immediately on close so normal
/// terminal operation incurs zero memory or CPU overhead.
#[derive(Default)]
pub struct SearchIndex {
    cols: usize,
    layout_epoch: u64,
    synced_generation: u64,
    is_complete: bool,
    in_progress_gen: Option<u64>,
    sync_next_abs: u64,
    /// Resident pages ordered by ascending `abs_start`.
    pages: Vec<Arc<TextPage>>,
    /// Sealed historical pages carried across an in-progress incremental sync pass.
    retained_sealed: VecDeque<Arc<TextPage>>,

    // Prefix-narrowing state for consecutive literal queries at unchanged generation.
    last_query: Option<SearchQuery>,
    last_query_gen: u64,
    last_query_capped: bool,
    last_matching_pages: Vec<usize>,

    // Diagnostics for tests & benchmarks.
    last_sync_reused_pages: usize,
    last_sync_extracted_pages: usize,

    // Reusable extraction scratch buffers (cleared between pages, never retained huge).
    scratch: PageExtractScratch,
}

impl SearchIndex {
    /// Creates an empty [`SearchIndex`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates a [`SearchQuery`] upfront (e.g. regex syntax) before locking or indexing.
    pub fn validate_query(query: &SearchQuery) -> Result<(), String> {
        if query.is_empty() {
            return Ok(());
        }
        CompiledMatcher::compile(query).map(|_| ())
    }

    /// Returns the number of cached pages currently resident in this index.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Returns how many sealed pages were reused without extraction during the last sync.
    pub fn last_sync_reused_pages(&self) -> usize {
        self.last_sync_reused_pages
    }

    /// Returns how many pages were freshly extracted during the last sync.
    pub fn last_sync_extracted_pages(&self) -> usize {
        self.last_sync_extracted_pages
    }

    /// Returns the engine generation this index is currently synced to.
    pub fn synced_generation(&self) -> u64 {
        self.synced_generation
    }

    /// Synchronizes all pages from `engine` in one shot (convenience wrapper for tests/benches).
    pub fn sync_from_engine(&mut self, engine: &TerminalEngine) {
        while !self.sync_slice_from_engine(engine, usize::MAX) {}
    }

    /// Synchronizes up to `max_rows` dirty/missing rows from `engine` into aligned 512-line
    /// immutable [`TextPage`]s, reusing all unchanged sealed historical pages verbatim.
    ///
    /// Returns `true` when the index is completely synced to `engine.generation()`, or `false`
    /// if the `max_rows` cooperative budget was reached and the caller should release the lock,
    /// check cancellation/`ui_waiting`, and invoke again.
    pub fn sync_slice_from_engine(&mut self, engine: &TerminalEngine, max_rows: usize) -> bool {
        let generation = engine.generation();
        let layout_epoch = engine.layout_epoch;
        let grid = engine.term.grid();
        let cols = grid.columns();
        let history_size = grid.history_size();
        let screen_rows = grid.screen_lines();

        if self.is_complete
            && self.synced_generation == generation
            && self.layout_epoch == layout_epoch
            && self.cols == cols
        {
            self.last_sync_reused_pages = self.pages.len();
            self.last_sync_extracted_pages = 0;
            return true;
        }

        let abs_line_zero = engine.abs_tracker.abs_line_zero;
        let oldest_abs = engine.abs_tracker.oldest_retained_abs_line(history_size);
        let total_lines = history_size.saturating_add(screen_rows);

        if total_lines == 0 {
            self.pages.clear();
            self.retained_sealed.clear();
            self.cols = cols;
            self.layout_epoch = layout_epoch;
            self.synced_generation = generation;
            self.is_complete = true;
            self.in_progress_gen = None;
            self.last_query = None;
            self.last_matching_pages.clear();
            return true;
        }

        let bottom_abs = oldest_abs.saturating_add(total_lines.saturating_sub(1) as u64);

        if self.cols != cols || self.layout_epoch != layout_epoch {
            self.pages.clear();
            self.retained_sealed.clear();
            self.cols = cols;
            self.layout_epoch = layout_epoch;
            self.synced_generation = 0;
            self.is_complete = false;
            self.in_progress_gen = None;
            self.last_query = None;
            self.last_matching_pages.clear();
        }

        // Begin a new incremental sync pass whenever engine generation advanced since the
        // previous slice (or since the last completed sync). Any sealed pages already in
        // `self.pages` or `self.retained_sealed` that still lie strictly inside scrollback
        // are merged and preserved with zero wasted extraction work.
        if self.in_progress_gen != Some(generation) {
            let mut merged: Vec<Arc<TextPage>> =
                Vec::with_capacity(self.pages.len() + self.retained_sealed.len());
            for page in self.pages.drain(..) {
                if page.sealed && page.abs_start >= oldest_abs && page.abs_end() < abs_line_zero {
                    merged.push(page);
                }
            }
            for page in self.retained_sealed.drain(..) {
                if page.sealed && page.abs_start >= oldest_abs && page.abs_end() < abs_line_zero {
                    merged.push(page);
                }
            }
            // Merge is normally already sorted; sorting handles mid-sync generation bumps cleanly.
            merged.sort_unstable_by_key(|p| p.abs_start);
            merged.dedup_by_key(|p| p.abs_start);
            self.retained_sealed = VecDeque::from(merged);
            self.sync_next_abs = oldest_abs;
            self.in_progress_gen = Some(generation);
            self.is_complete = false;
            self.last_sync_reused_pages = 0;
            self.last_sync_extracted_pages = 0;
            self.last_query = None;
            self.last_matching_pages.clear();
        }

        let budget = max_rows.max(SEARCH_PAGE_LINES);
        let mut rows_extracted = 0usize;
        let page_stride = SEARCH_PAGE_LINES as u64;

        while self.sync_next_abs <= bottom_abs {
            let expected_start = self.sync_next_abs;
            let page_id = expected_start / page_stride;
            let page_boundary_end = (page_id + 1).saturating_mul(page_stride).saturating_sub(1);
            let expected_end = page_boundary_end.min(bottom_abs);
            let expected_count =
                u16::try_from(expected_end - expected_start + 1).unwrap_or(u16::MAX);
            let should_seal = expected_end < abs_line_zero;

            while let Some(front) = self.retained_sealed.front() {
                if front.abs_start < expected_start {
                    self.retained_sealed.pop_front();
                } else {
                    break;
                }
            }

            let reused = if let Some(front) = self.retained_sealed.front()
                && front.abs_start == expected_start
                && front.row_count == expected_count
                && front.sealed
                && should_seal
            {
                self.retained_sealed.pop_front()
            } else {
                None
            };

            if let Some(page) = reused {
                self.pages.push(page);
                self.last_sync_reused_pages += 1;
            } else {
                let page = extract_text_page(
                    engine,
                    expected_start,
                    expected_count,
                    should_seal,
                    &mut self.scratch,
                );
                self.pages.push(Arc::new(page));
                self.last_sync_extracted_pages += 1;
                rows_extracted = rows_extracted.saturating_add(usize::from(expected_count));
            }

            self.sync_next_abs = expected_end.saturating_add(1);

            if self.sync_next_abs > bottom_abs {
                self.synced_generation = generation;
                self.is_complete = true;
                self.in_progress_gen = None;
                self.retained_sealed.clear();
                return true;
            }

            if rows_extracted >= budget {
                return false;
            }
        }

        self.synced_generation = generation;
        self.is_complete = true;
        self.in_progress_gen = None;
        self.retained_sealed.clear();
        true
    }

    /// Executes `query` across resident [`TextPage`]s with zero engine locks, literal
    /// prefix-narrowing, and per-page atomic cancellation.
    ///
    /// Returns `None` if cancelled (`cancel.load(Relaxed) != cancel_seq`).
    pub fn execute_query(
        &mut self,
        query: &SearchQuery,
        cancel: &AtomicU64,
        cancel_seq: u64,
    ) -> Option<SearchMatchSnapshot> {
        if cancel.load(Ordering::Relaxed) != cancel_seq {
            return None;
        }
        if query.is_empty() {
            return Some(SearchMatchSnapshot::empty(
                query.clone(),
                self.synced_generation,
            ));
        }

        let matcher = match CompiledMatcher::compile(query) {
            Ok(m) => m,
            Err(err) => {
                return Some(SearchMatchSnapshot {
                    query: query.clone(),
                    matches: Arc::from([]),
                    active_index: None,
                    capped: false,
                    generation: self.synced_generation,
                    error: Some(err),
                });
            }
        };

        let can_narrow = self.can_narrow_from_last(query);
        let mut matches = Vec::new();
        let mut matching_pages = Vec::new();
        let mut capped = false;

        if can_narrow {
            for &page_idx in &self.last_matching_pages {
                if cancel.load(Ordering::Relaxed) != cancel_seq {
                    return None;
                }
                let Some(page) = self.pages.get(page_idx) else {
                    continue;
                };
                let before = matches.len();
                if scan_page(
                    page,
                    &matcher,
                    query.whole_word,
                    MAX_SEARCH_MATCHES,
                    &mut matches,
                ) {
                    capped = true;
                }
                if matches.len() > before {
                    matching_pages.push(page_idx);
                }
                if capped {
                    break;
                }
            }
        } else {
            for (page_idx, page) in self.pages.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) != cancel_seq {
                    return None;
                }
                let before = matches.len();
                if scan_page(
                    page,
                    &matcher,
                    query.whole_word,
                    MAX_SEARCH_MATCHES,
                    &mut matches,
                ) {
                    capped = true;
                }
                if matches.len() > before {
                    matching_pages.push(page_idx);
                }
                if capped {
                    break;
                }
            }
        }

        if !query.use_regex {
            self.last_query = Some(query.clone());
            self.last_query_gen = self.synced_generation;
            self.last_query_capped = capped;
            self.last_matching_pages = matching_pages;
        }

        let active_index = (!matches.is_empty()).then_some(0);
        Some(SearchMatchSnapshot {
            query: query.clone(),
            matches: Arc::from(matches),
            active_index,
            capped,
            generation: self.synced_generation,
            error: None,
        })
    }

    /// Returns `true` when `query` is strictly narrower than `self.last_query` on the exact
    /// same synced buffer generation, allowing us to skip every non-matching page.
    fn can_narrow_from_last(&self, query: &SearchQuery) -> bool {
        if query.use_regex
            || self.last_query_capped
            || self.last_query_gen != self.synced_generation
        {
            return false;
        }
        let Some(prev) = &self.last_query else {
            return false;
        };
        if prev.use_regex || prev.whole_word || prev.pattern.is_empty() {
            return false;
        }
        // A case-sensitive query is always a subset of a case-insensitive query, never vice versa.
        if prev.case_sensitive && !query.case_sensitive {
            return false;
        }
        if prev.case_sensitive {
            query.pattern.contains(prev.pattern.as_str())
        } else if prev.pattern.is_ascii() && query.pattern.is_ascii() {
            contains_ascii_case_insensitive(query.pattern.as_bytes(), prev.pattern.as_bytes())
        } else {
            query
                .pattern
                .to_lowercase()
                .contains(&prev.pattern.to_lowercase())
        }
    }
}

/// Finds the index of the match in sorted `matches` nearest to `target_abs_line`.
pub fn nearest_match_index(matches: &[SearchMatch], target_abs_line: u64) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let idx = matches.partition_point(|m| m.abs_line < target_abs_line);
    if idx < matches.len() {
        Some(idx)
    } else {
        Some(matches.len() - 1)
    }
}

#[inline]
fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[inline]
fn pattern_has_case_variants(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_alphabetic() && !c.to_lowercase().eq(c.to_uppercase()))
}

enum CompiledMatcher {
    ExactBytes {
        finder: Box<memmem::Finder<'static>>,
        needle_len: usize,
    },
    AsciiCaseInsensitive(AhoCorasick),
    Regex(regex::bytes::Regex),
}

impl CompiledMatcher {
    fn compile(query: &SearchQuery) -> Result<Self, String> {
        if query.use_regex {
            let re = RegexBuilder::new(&query.pattern)
                .case_insensitive(!query.case_sensitive)
                .multi_line(true)
                .unicode(true)
                .build()
                .map_err(|e| e.to_string())?;
            return Ok(Self::Regex(re));
        }

        if query.case_sensitive || !pattern_has_case_variants(&query.pattern) {
            let bytes = query.pattern.as_bytes();
            return Ok(Self::ExactBytes {
                finder: Box::new(memmem::Finder::new(bytes).into_owned()),
                needle_len: bytes.len(),
            });
        }

        if query.pattern.is_ascii() {
            let ac = AhoCorasickBuilder::new()
                .ascii_case_insensitive(true)
                .build([query.pattern.as_str()])
                .map_err(|e| e.to_string())?;
            return Ok(Self::AsciiCaseInsensitive(ac));
        }

        // General Unicode case-insensitive literal (e.g. Cyrillic, Greek, accented Latin).
        let escaped = regex::escape(&query.pattern);
        let re = RegexBuilder::new(&escaped)
            .case_insensitive(true)
            .multi_line(true)
            .unicode(true)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self::Regex(re))
    }

    #[inline]
    fn find_at(&self, bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
        if pos >= bytes.len() {
            return None;
        }
        match self {
            Self::ExactBytes { finder, needle_len } => finder
                .find(&bytes[pos..])
                .map(|rel| (pos + rel, pos + rel + *needle_len)),
            Self::AsciiCaseInsensitive(ac) => {
                let input = Input::new(bytes).span(pos..bytes.len());
                ac.find(input).map(|m| (m.start(), m.end()))
            }
            Self::Regex(re) => re.find_at(bytes, pos).map(|m| (m.start(), m.end())),
        }
    }
}

/// Scans a single contiguous [`TextPage`] using `matcher`, pushing all matches into `out`.
/// Returns `true` if `max_matches` was hit (caller should set `capped = true` and stop).
fn scan_page(
    page: &TextPage,
    matcher: &CompiledMatcher,
    whole_word: bool,
    max_matches: usize,
    out: &mut Vec<SearchMatch>,
) -> bool {
    let bytes = &page.bytes;
    if bytes.is_empty() {
        return false;
    }

    let offsets = &page.line_offsets;
    let row_count = usize::from(page.row_count);
    let mut cur_row: usize = 0;
    let mut pos: usize = 0;

    while let Some((m_start, m_end)) = matcher.find_at(bytes, pos) {
        // Ignore zero-length regex matches (e.g. `^`, `a*`) and advance cleanly.
        if m_end <= m_start {
            pos = next_utf8_boundary(bytes, m_start);
            continue;
        }

        // Locate row containing `m_start` using amortized O(1) cursor + binary-search fallback.
        if cur_row < row_count && m_start >= offsets[cur_row + 1] as usize {
            if cur_row + 1 < row_count && m_start < offsets[cur_row + 2] as usize {
                cur_row += 1;
            } else {
                let rel = offsets[cur_row + 1..].partition_point(|&off| (off as usize) <= m_start);
                cur_row = (cur_row + rel).min(row_count.saturating_sub(1));
            }
        }

        let row_start = offsets[cur_row] as usize;
        // Exclude trailing `\n` delimiter at `offsets[cur_row + 1] - 1`.
        let row_end = (offsets[cur_row + 1] as usize).saturating_sub(1);

        // Reject matches crossing a `\n` row boundary (e.g. regex matching `\n` or `\s+`).
        if m_start >= row_end || m_end > row_end {
            pos = next_utf8_boundary(bytes, m_start);
            continue;
        }

        if whole_word && !is_whole_word_match(bytes, row_start, row_end, m_start, m_end) {
            pos = next_utf8_boundary(bytes, m_start);
            continue;
        }

        if out.len() >= max_matches {
            return true;
        }

        let (start_col, end_col) = page.byte_span_to_cols(
            super::usize_to_u16_sat(cur_row),
            m_start - row_start,
            m_end - row_start,
        );
        out.push(SearchMatch {
            abs_line: page.abs_start.saturating_add(cur_row as u64),
            start_col,
            end_col,
        });
        pos = m_end;
    }

    false
}

#[inline]
fn next_utf8_boundary(bytes: &[u8], pos: usize) -> usize {
    let mut next = pos.saturating_add(1);
    while next < bytes.len() && (bytes[next] & 0xC0) == 0x80 {
        next += 1;
    }
    next
}

#[inline]
fn is_ascii_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_unicode_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[inline]
fn is_whole_word_match(
    bytes: &[u8],
    row_start: usize,
    row_end: usize,
    m_start: usize,
    m_end: usize,
) -> bool {
    let left_ok = if m_start <= row_start {
        true
    } else if bytes[m_start - 1] < 0x80 {
        !is_ascii_word(bytes[m_start - 1])
    } else {
        std::str::from_utf8(&bytes[row_start..m_start])
            .ok()
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !is_unicode_word(c))
    };

    if !left_ok {
        return false;
    }

    if m_end >= row_end {
        true
    } else if bytes[m_end] < 0x80 {
        !is_ascii_word(bytes[m_end])
    } else {
        std::str::from_utf8(&bytes[m_end..row_end])
            .ok()
            .and_then(|s| s.chars().next())
            .is_none_or(|c| !is_unicode_word(c))
    }
}

// ---------------------------------------------------------------------------
// Backward-compatible direct TerminalEngine search helpers
// ---------------------------------------------------------------------------

impl TerminalEngine {
    /// Searches scrollback history and visible screen for `query` (case-insensitive).
    ///
    /// Returns matches as `(line, start_col, end_col)` where `line == 0` is the top row
    /// of the live grid, negative `line` values index scrollback history, and `start_col..end_col`
    /// is the half-open column range covering the match.
    pub fn search_text(&self, query: &str) -> Vec<(i32, usize, usize)> {
        self.search_text_with_options(query, false)
    }

    /// Searches scrollback history and visible screen for `query` with configurable case sensitivity.
    pub fn search_text_with_options(
        &self,
        query: &str,
        case_sensitive: bool,
    ) -> Vec<(i32, usize, usize)> {
        if query.is_empty() {
            return Vec::new();
        }

        if query.is_ascii() {
            return self.search_ascii_fast(query, case_sensitive);
        }

        self.search_unicode_full(query, case_sensitive)
    }

    /// Fast SIMD-accelerated search path for ASCII queries (covers >99% of log/code searches).
    fn search_ascii_fast(&self, query: &str, case_sensitive: bool) -> Vec<(i32, usize, usize)> {
        let needle_bytes: Vec<u8> = if case_sensitive {
            query.as_bytes().to_vec()
        } else {
            query.bytes().map(|b| b.to_ascii_lowercase()).collect()
        };
        let needle_len = needle_bytes.len();
        let finder = memmem::Finder::new(&needle_bytes);
        let mut unicode_needle: Option<Vec<char>> = None;

        let grid = self.term.grid();
        let cols = grid.columns();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;

        let mut results = Vec::new();
        let mut line_bytes: Vec<u8> = Vec::with_capacity(cols);
        let mut line_chars: Vec<(char, usize, usize)> = Vec::new();

        for line_idx in topmost..=bottommost {
            let row = &grid[Line(line_idx)];
            let occupied = row.line_length().0;
            if occupied == 0 {
                continue;
            }

            line_bytes.clear();
            let mut simple_ascii = true;

            if case_sensitive {
                for col in 0..occupied {
                    let cell = &row[Column(col)];
                    let ch = cell.c;
                    if (ch as u32) < 0x80
                        && !cell.flags.intersects(WIDE_OR_SPACER)
                        && cell.zerowidth().is_none()
                    {
                        line_bytes.push(ch as u8);
                    } else {
                        simple_ascii = false;
                        break;
                    }
                }
            } else {
                for col in 0..occupied {
                    let cell = &row[Column(col)];
                    let ch = cell.c;
                    if (ch as u32) < 0x80
                        && !cell.flags.intersects(WIDE_OR_SPACER)
                        && cell.zerowidth().is_none()
                    {
                        line_bytes.push((ch as u8).to_ascii_lowercase());
                    } else {
                        simple_ascii = false;
                        break;
                    }
                }
            }

            if simple_ascii {
                if line_bytes.len() < needle_len {
                    continue;
                }
                let mut pos = 0;
                while pos + needle_len <= line_bytes.len() {
                    if let Some(rel) = finder.find(&line_bytes[pos..]) {
                        let start_col = pos + rel;
                        let end_col = start_col + needle_len;
                        results.push((line_idx, start_col, end_col));
                        pos = end_col;
                    } else {
                        break;
                    }
                }
            } else {
                let needle = unicode_needle
                    .get_or_insert_with(|| needle_bytes.iter().map(|&b| b as char).collect());
                scan_unicode_row(
                    row,
                    occupied,
                    line_idx,
                    needle,
                    case_sensitive,
                    &mut line_chars,
                    &mut results,
                );
            }
        }

        results
    }

    fn search_unicode_full(&self, query: &str, case_sensitive: bool) -> Vec<(i32, usize, usize)> {
        let needle: Vec<char> = if case_sensitive {
            query.chars().collect()
        } else {
            query.chars().flat_map(char::to_lowercase).collect()
        };
        if needle.is_empty() {
            return Vec::new();
        }

        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let mut results = Vec::new();
        let mut line_chars: Vec<(char, usize, usize)> = Vec::new();

        for line_idx in topmost..=bottommost {
            let row = &grid[Line(line_idx)];
            let occupied = row.line_length().0;
            if occupied == 0 {
                continue;
            }
            scan_unicode_row(
                row,
                occupied,
                line_idx,
                &needle,
                case_sensitive,
                &mut line_chars,
                &mut results,
            );
        }

        results
    }
}

fn scan_unicode_row(
    row: &Row<Cell>,
    occupied_cols: usize,
    line_idx: i32,
    needle: &[char],
    case_sensitive: bool,
    line_chars: &mut Vec<(char, usize, usize)>,
    results: &mut Vec<(i32, usize, usize)>,
) {
    line_chars.clear();
    for col in 0..occupied_cols {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let span = if cell.flags.contains(AlacFlags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let col_end = col + span;
        push_search_char(line_chars, cell.c, col, col_end, case_sensitive);
        if let Some(zw) = cell.zerowidth() {
            for &zc in zw {
                push_search_char(line_chars, zc, col, col_end, case_sensitive);
            }
        }
    }

    if line_chars.len() < needle.len() {
        return;
    }

    let first = needle[0];
    let mut idx = 0;
    let max_start = line_chars.len() - needle.len();
    while idx <= max_start {
        if line_chars[idx].0 != first {
            idx += 1;
            continue;
        }
        let matched = needle[1..]
            .iter()
            .enumerate()
            .all(|(offset, &expected)| line_chars[idx + 1 + offset].0 == expected);
        if matched {
            let start_col = line_chars[idx].1;
            let end_col = line_chars[idx + needle.len() - 1].2;
            results.push((line_idx, start_col, end_col));
            idx += needle.len();
        } else {
            idx += 1;
        }
    }
}

#[inline]
fn push_search_char(
    out: &mut Vec<(char, usize, usize)>,
    ch: char,
    col_start: usize,
    col_end: usize,
    case_sensitive: bool,
) {
    if case_sensitive {
        out.push((ch, col_start, col_end));
    } else if ch.is_ascii() {
        out.push((ch.to_ascii_lowercase(), col_start, col_end));
    } else {
        for lower in ch.to_lowercase() {
            out.push((lower, col_start, col_end));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;
    use std::fmt::Write as _;

    fn lit(pattern: &str, case_sensitive: bool, whole_word: bool) -> SearchQuery {
        SearchQuery {
            pattern: pattern.to_string(),
            case_sensitive,
            whole_word,
            use_regex: false,
        }
    }

    #[test]
    fn chunked_search_ascii_ci_cs_whole_word_and_regex() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 1_000);
        engine.process_bytes(
            b"Error: foobar failed\r\nfoo is valid, FOO_bar is not, [foo] ok\r\nport=8080 host=10.0.0.1\r\n",
        );

        let cancel = AtomicU64::new(1);
        let mut index = SearchIndex::new();
        index.sync_from_engine(&engine);

        // Case-insensitive literal
        let snap_ci = index
            .execute_query(&lit("foo", false, false), &cancel, 1)
            .unwrap();
        assert_eq!(snap_ci.error, None);
        assert_eq!(snap_ci.matches.len(), 4);
        assert_eq!(
            snap_ci.matches[0],
            SearchMatch {
                abs_line: 0,
                start_col: 7,
                end_col: 10
            }
        );

        // Whole-word literal skips "foobar" and "FOO_bar" but keeps "foo" and "[foo]"
        // `"foo is valid, FOO_bar is not, [foo] ok"` -> "foo" at 0..3 and 31..34.
        let snap_ww = index
            .execute_query(&lit("foo", false, true), &cancel, 1)
            .unwrap();
        assert_eq!(snap_ww.matches.len(), 2);
        assert_eq!(snap_ww.matches[0].start_col, 0);
        assert_eq!(snap_ww.matches[0].end_col, 3);
        assert_eq!(snap_ww.matches[1].start_col, 31);
        assert_eq!(snap_ww.matches[1].end_col, 34);

        // Case-sensitive literal
        let snap_cs = index
            .execute_query(&lit("FOO", true, false), &cancel, 1)
            .unwrap();
        assert_eq!(snap_cs.matches.len(), 1);
        assert_eq!(snap_cs.matches[0].abs_line, 1);

        // Regex search
        let regex_q = SearchQuery {
            pattern: r"\d+\.\d+\.\d+\.\d+".to_string(),
            case_sensitive: false,
            whole_word: false,
            use_regex: true,
        };
        let snap_re = index.execute_query(&regex_q, &cancel, 1).unwrap();
        assert_eq!(snap_re.matches.len(), 1);
        assert_eq!(snap_re.matches[0].abs_line, 2);
        assert_eq!(snap_re.matches[0].start_col, 15);
        assert_eq!(snap_re.matches[0].end_col, 23);

        // Invalid regex returns structured error without panicking
        let bad_re = SearchQuery {
            pattern: "[unclosed".to_string(),
            case_sensitive: false,
            whole_word: false,
            use_regex: true,
        };
        let snap_err = index.execute_query(&bad_re, &cancel, 1).unwrap();
        assert!(snap_err.error.is_some());
        assert!(snap_err.matches.is_empty());
    }

    #[test]
    fn chunked_search_maps_wide_cjk_emoji_and_combining_columns_accurately() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 6), 100);
        // "a中b" -> a: 0..1, 中: 1..3, b: 3..4
        // "🔥终端OK" -> 🔥: 0..2, 终: 2..4, 端: 4..6, O: 6..7, K: 7..8
        // "re\u{0301}sume\u{0301} end" -> r:0, e+combining:1, s:2, u:3, m:4, e+combining:5, ' ':6, e:7, n:8, d:9
        engine.process_bytes("a中b\r\n🔥终端OK\r\nre\u{0301}sume\u{0301} end\r\n".as_bytes());

        let cancel = AtomicU64::new(1);
        let mut index = SearchIndex::new();
        index.sync_from_engine(&engine);

        let cjk = index
            .execute_query(&lit("终端", false, false), &cancel, 1)
            .unwrap();
        assert_eq!(
            cjk.matches.as_ref(),
            &[SearchMatch {
                abs_line: 1,
                start_col: 2,
                end_col: 6
            }]
        );

        let after_cjk = index
            .execute_query(&lit("ok", false, false), &cancel, 1)
            .unwrap();
        assert_eq!(
            after_cjk.matches.as_ref(),
            &[SearchMatch {
                abs_line: 1,
                start_col: 6,
                end_col: 8
            }]
        );

        let after_comb = index
            .execute_query(&lit("end", true, true), &cancel, 1)
            .unwrap();
        assert_eq!(
            after_comb.matches.as_ref(),
            &[SearchMatch {
                abs_line: 2,
                start_col: 7,
                end_col: 10
            }]
        );
    }

    #[test]
    fn incremental_sync_reuses_sealed_pages_and_survives_ring_eviction() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 20), 2_000);
        let mut chunk = String::new();
        for i in 0..1_600 {
            let tag = if i == 600 || i == 1_200 {
                " TARGET_NEEDLE"
            } else {
                ""
            };
            let _ = write!(chunk, "row_{i:05}{tag}\r\n");
        }
        engine.process_bytes(chunk.as_bytes());

        let cancel = AtomicU64::new(1);
        let mut index = SearchIndex::new();
        index.sync_from_engine(&engine);
        assert!(index.page_count() >= 3);

        let snap1 = index
            .execute_query(&lit("TARGET_NEEDLE", true, false), &cancel, 1)
            .unwrap();
        assert_eq!(snap1.matches.len(), 2);
        let first_abs = snap1.matches[0].abs_line;
        let second_abs = snap1.matches[1].abs_line;

        // Append 10 more lines: sealed historical pages MUST be reused without re-extraction.
        for i in 1_600..1_610 {
            engine.process_bytes(format!("row_{i:05}\r\n").as_bytes());
        }
        index.sync_from_engine(&engine);
        assert!(
            index.last_sync_reused_pages() >= 2,
            "expected sealed pages to be reused, got {}",
            index.last_sync_reused_pages()
        );
        assert!(
            index.last_sync_extracted_pages() <= 2,
            "expected only tail pages extracted, got {}",
            index.last_sync_extracted_pages()
        );

        let snap2 = index
            .execute_query(&lit("TARGET_NEEDLE", true, false), &cancel, 1)
            .unwrap();
        assert_eq!(snap2.matches.len(), 2);
        // Monotonic abs_line coordinates remain completely stable after appending lines!
        assert_eq!(snap2.matches[0].abs_line, first_abs);
        assert_eq!(snap2.matches[1].abs_line, second_abs);

        // Push enough lines to evict row 600 (cap is 2,000) while keeping row 1,200.
        let mut more = String::new();
        for i in 1_610..2_800 {
            let _ = write!(more, "evict_{i:05}\r\n");
        }
        engine.process_bytes(more.as_bytes());
        index.sync_from_engine(&engine);

        let snap3 = index
            .execute_query(&lit("TARGET_NEEDLE", true, false), &cancel, 1)
            .unwrap();
        assert_eq!(snap3.matches.len(), 1);
        assert_eq!(snap3.matches[0].abs_line, second_abs);
    }

    #[test]
    fn prefix_narrowing_cancellation_and_scroll_to_abs_line() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 2_000);
        let mut payload = String::new();
        for i in 0..1_200 {
            if i == 150 {
                let _ = write!(payload, "line {i}: alpha_beta_gamma\r\n");
            } else if i == 700 {
                let _ = write!(payload, "line {i}: alpha_only\r\n");
            } else {
                let _ = write!(payload, "line {i}: plain output\r\n");
            }
        }
        engine.process_bytes(payload.as_bytes());

        let cancel = AtomicU64::new(5);
        let mut index = SearchIndex::new();
        index.sync_from_engine(&engine);

        let s1 = index
            .execute_query(&lit("alpha", false, false), &cancel, 5)
            .unwrap();
        assert_eq!(s1.matches.len(), 2);

        // Narrowed literal query reuses candidate page list and produces exact subset.
        let s2 = index
            .execute_query(&lit("alpha_beta", false, false), &cancel, 5)
            .unwrap();
        assert_eq!(s2.matches.len(), 1);
        let target_abs = s2.matches[0].abs_line;

        // Superseded cancel token aborts immediately.
        cancel.store(6, Ordering::Relaxed);
        assert!(
            index
                .execute_query(&lit("alpha", false, false), &cancel, 5)
                .is_none()
        );

        // scroll_to_abs_line centers the match in scrollback and avoids jumping once visible.
        assert_eq!(engine.display_offset(), 0);
        assert!(engine.scroll_to_abs_line(target_abs));
        let metrics = engine.scroll_metrics();
        assert!(
            target_abs >= metrics.abs_top_line
                && target_abs < metrics.abs_top_line + metrics.screen_rows as u64
        );
        // Calling again when already visible is a no-op.
        assert!(!engine.scroll_to_abs_line(target_abs));
    }
}
