//! Zero-allocation custom terminal row highlighting contracts shared between Core's
//! two-tier GPU canvas preparation engine and highlighter plugins (`pawsh.highlighter`).

use crate::color::RgbColor;
use serde::{Deserialize, Serialize};

/// Visual style overrides applied to a matched span of cells on a terminal row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct HighlightStyle {
    pub fg: Option<RgbColor>,
    pub bg: Option<RgbColor>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl HighlightStyle {
    /// Returns `true` when this style applies no color or text-attribute override.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.fg.is_none() && self.bg.is_none() && !self.bold && !self.italic && !self.underline
    }
}

/// Half-open terminal column span `[start_col, end_col)` matched by a [`RowHighlighter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start_col: u16,
    pub end_col: u16,
    pub style: HighlightStyle,
    /// Lower numeric priority wins ties when spans overlap (or higher depending on merge order;
    /// `0` is highest priority).
    pub priority: u16,
}

impl HighlightSpan {
    #[inline]
    pub const fn new(start_col: u16, end_col: u16, style: HighlightStyle, priority: u16) -> Self {
        Self {
            start_col,
            end_col,
            style,
            priority,
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.start_col >= self.end_col || self.style.is_empty()
    }
}

/// High-performance, thread-safe custom row highlighter evaluated ONLY on dirty/uncached rows.
///
/// Implementations (such as `pawsh.highlighter`'s Aho-Corasick + `RegexSet` matcher) must be
/// lock-free on [`Self::highlight_row`] and append into the caller's reusable `out` buffer so
/// steady-state rendering performs zero extra heap allocations.
pub trait RowHighlighter: Send + Sync {
    /// Monotonic generation bumped whenever highlight rules change (invalidates row caches).
    fn revision(&self) -> u64;

    /// Fast O(1) gate returning `false` when no rules are active.
    fn is_enabled(&self) -> bool;

    /// Appends matching [`HighlightSpan`]s for `row_text` into `out`.
    ///
    /// - For pure-ASCII Tier 1 rows, `col_map` is `None` (`byte_index == terminal_col`).
    /// - For UTF-8 / wide-char Tier 2 rows, `col_map` maps each byte offset in `row_text`
    ///   to its terminal column index.
    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ErrorHighlighter;

    impl RowHighlighter for ErrorHighlighter {
        fn revision(&self) -> u64 {
            1
        }

        fn is_enabled(&self) -> bool {
            true
        }

        fn highlight_row(
            &self,
            row_text: &str,
            _col_map: Option<&[u16]>,
            out: &mut Vec<HighlightSpan>,
        ) {
            if let Some(pos) = row_text.find("ERROR") {
                out.push(HighlightSpan::new(
                    u16::try_from(pos).unwrap_or(u16::MAX),
                    u16::try_from(pos.saturating_add(5)).unwrap_or(u16::MAX),
                    HighlightStyle {
                        fg: Some(RgbColor::new(248, 113, 113)),
                        bold: true,
                        ..Default::default()
                    },
                    0,
                ));
            }
        }
    }

    #[test]
    fn row_highlighter_appends_into_reused_buffer() {
        let hl = ErrorHighlighter;
        assert!(hl.is_enabled());
        assert_eq!(hl.revision(), 1);
        let mut out = Vec::with_capacity(8);
        hl.highlight_row("2026 ERROR boom", None, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].start_col, 5);
        assert_eq!(out[0].end_col, 10);
        assert!(out[0].style.bold);
        assert!(!out[0].is_empty());
    }
}
