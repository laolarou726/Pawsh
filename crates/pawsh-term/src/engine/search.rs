//! High-speed scrollback & viewport search with SIMD `memchr::memmem` ASCII fast path
//! and exact Unicode / wide-char / combining-mark fallback.

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags as AlacFlags, LineLength};
use memchr::memmem;

use super::TerminalEngine;

const WIDE_OR_SPACER: AlacFlags = AlacFlags::WIDE_CHAR
    .union(AlacFlags::WIDE_CHAR_SPACER)
    .union(AlacFlags::LEADING_WIDE_CHAR_SPACER);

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
    ///
    /// Pure-ASCII rows map 1:1 from byte offset to terminal column and scan via a single
    /// prebuilt `memchr::memmem::Finder` over a reused scratch buffer. Any individual row
    /// containing wide CJK/emoji or zero-width combining marks seamlessly falls back to
    /// exact column-tracked Unicode matching so wide-char spans remain 100% accurate.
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
                let needle = unicode_needle.get_or_insert_with(|| {
                    needle_bytes.iter().map(|&b| b as char).collect()
                });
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
            query.chars().flat_map(|c| c.to_lowercase()).collect()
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
