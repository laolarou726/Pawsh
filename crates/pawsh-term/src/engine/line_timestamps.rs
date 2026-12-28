//! Bounded per-line Unix millisecond timestamp store keyed by monotonic primary-screen
//! `abs_line` coordinates.
//!
//! Works uniformly across both local PTY and remote SSH transports because all terminal output
//! passes through [`crate::engine::TerminalEngine::process_bytes_with_timestamp`]. Memory stays
//! strictly bounded by the terminal's retained scrollback + viewport rows (`~80 KiB` for 10,000
//! lines), and alternate-screen TUIs (`vim`, `htop`, `less`) never touch primary-screen timestamps.

use std::collections::VecDeque;

/// Defensive maximum gap allowed for a single sparse prepend/append jump to prevent pathological
/// cursor-coordinate inputs from allocating excessive memory.
const MAX_SPARSE_GAP: usize = 65_536;

/// Bounded ring storage mapping monotonic primary-screen `abs_line` coordinates to Unix
/// millisecond timestamps (`0` = untouched / no output written yet).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineTimestampStore {
    base_abs_line: u64,
    timestamps: VecDeque<u64>,
}

impl LineTimestampStore {
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            base_abs_line: 0,
            timestamps: VecDeque::new(),
        }
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.timestamps.is_empty()
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        self.timestamps.clear();
        self.base_abs_line = 0;
    }

    /// Returns the Unix millisecond timestamp recorded for `abs_line`, or `0` if unset.
    #[inline]
    pub(crate) fn get(&self, abs_line: u64) -> u64 {
        if self.timestamps.is_empty() || abs_line < self.base_abs_line {
            return 0;
        }
        let Ok(idx) = usize::try_from(abs_line - self.base_abs_line) else {
            return 0;
        };
        self.timestamps.get(idx).copied().unwrap_or(0)
    }

    /// Records `unix_ms` for `abs_line`, overwriting any prior timestamp on that row.
    #[inline]
    pub(crate) fn stamp(&mut self, abs_line: u64, unix_ms: u64) {
        if unix_ms == 0 {
            return;
        }
        if self.timestamps.is_empty() {
            self.base_abs_line = abs_line;
            self.timestamps.push_back(unix_ms);
            return;
        }
        if abs_line < self.base_abs_line {
            let diff = self.base_abs_line - abs_line;
            if let Ok(gap) = usize::try_from(diff)
                && gap <= MAX_SPARSE_GAP
            {
                self.timestamps.reserve(gap);
                for _ in 0..gap {
                    self.timestamps.push_front(0);
                }
                self.base_abs_line = abs_line;
                self.timestamps[0] = unix_ms;
            } else {
                self.timestamps.clear();
                self.base_abs_line = abs_line;
                self.timestamps.push_back(unix_ms);
            }
            return;
        }

        let Ok(idx) = usize::try_from(abs_line - self.base_abs_line) else {
            self.timestamps.clear();
            self.base_abs_line = abs_line;
            self.timestamps.push_back(unix_ms);
            return;
        };
        if idx < self.timestamps.len() {
            self.timestamps[idx] = unix_ms;
        } else if idx - self.timestamps.len() <= MAX_SPARSE_GAP {
            self.timestamps.resize(idx + 1, 0);
            self.timestamps[idx] = unix_ms;
        } else {
            self.timestamps.clear();
            self.base_abs_line = abs_line;
            self.timestamps.push_back(unix_ms);
        }
    }

    /// Records `unix_ms` for `abs_line` only if no timestamp has been recorded on that row yet.
    /// Used on explicit `linefeed` / `newline` so blank output lines (`echo ""`) receive a
    /// timestamp while untouched rows below the cursor stay `0`.
    #[inline]
    pub(crate) fn stamp_if_unset(&mut self, abs_line: u64, unix_ms: u64) {
        if unix_ms == 0 || self.get(abs_line) != 0 {
            return;
        }
        self.stamp(abs_line, unix_ms);
    }

    /// Drops timestamps for rows strictly older than `oldest_retained_abs_line`, keeping memory
    /// strictly bounded by scrollback capacity.
    #[inline]
    pub(crate) fn prune_before(&mut self, oldest_retained_abs_line: u64) {
        if self.timestamps.is_empty() || oldest_retained_abs_line <= self.base_abs_line {
            return;
        }
        let drop_u64 = oldest_retained_abs_line - self.base_abs_line;
        if drop_u64 >= self.timestamps.len() as u64 {
            self.timestamps.clear();
        } else {
            let drop_n = usize::try_from(drop_u64).unwrap_or(self.timestamps.len());
            self.timestamps.drain(..drop_n);
        }
        self.base_abs_line = oldest_retained_abs_line;
    }

    /// Clears all timestamps at or below `from_abs_line` (`CSI 2 J`, `CSI 0 J`, `DECCOLM`).
    pub(crate) fn clear_from(&mut self, from_abs_line: u64) {
        if self.timestamps.is_empty() {
            return;
        }
        if from_abs_line <= self.base_abs_line {
            self.timestamps.clear();
            return;
        }
        if let Ok(keep) = usize::try_from(from_abs_line - self.base_abs_line)
            && keep < self.timestamps.len()
        {
            self.timestamps.truncate(keep);
        }
    }

    /// Clears timestamps in the half-open range `[start_abs .. end_abs_excl)` (`CSI 1 J`).
    pub(crate) fn clear_range(&mut self, start_abs: u64, end_abs_excl: u64) {
        if self.timestamps.is_empty() || end_abs_excl <= start_abs {
            return;
        }
        let store_end = self
            .base_abs_line
            .saturating_add(self.timestamps.len() as u64);
        let lo = start_abs.max(self.base_abs_line);
        let hi = end_abs_excl.min(store_end);
        if hi <= lo {
            return;
        }
        let Ok(start_idx) = usize::try_from(lo - self.base_abs_line) else {
            return;
        };
        let Ok(end_idx) = usize::try_from(hi - self.base_abs_line) else {
            return;
        };
        for idx in start_idx..end_idx.min(self.timestamps.len()) {
            self.timestamps[idx] = 0;
        }
    }

    /// Clears the timestamp for a single row (`CSI 2 K` or col-0 `CSI 0 K`).
    #[inline]
    pub(crate) fn clear_line(&mut self, abs_line: u64) {
        if self.timestamps.is_empty() || abs_line < self.base_abs_line {
            return;
        }
        if let Ok(idx) = usize::try_from(abs_line - self.base_abs_line)
            && idx < self.timestamps.len()
        {
            self.timestamps[idx] = 0;
        }
    }

    /// Shifts timestamps DOWN by `count` rows within `[top_abs .. bottom_abs_excl)`, filling the
    /// newly exposed top `count` rows with `0` (`scroll_down`, `insert_blank_lines`, `reverse_index`).
    pub(crate) fn shift_region_down(&mut self, top_abs: u64, bottom_abs_excl: u64, count: usize) {
        if self.timestamps.is_empty() || bottom_abs_excl <= top_abs || count == 0 {
            return;
        }
        let store_end = self
            .base_abs_line
            .saturating_add(self.timestamps.len() as u64);
        if bottom_abs_excl <= self.base_abs_line || top_abs >= store_end {
            return;
        }
        let Ok(region_len) = usize::try_from(bottom_abs_excl - top_abs) else {
            return;
        };
        if region_len > MAX_SPARSE_GAP {
            return;
        }
        let shift = count.min(region_len);
        for i in (0..region_len).rev() {
            let dst = top_abs.saturating_add(i as u64);
            let val = if i >= shift {
                self.get(top_abs.saturating_add((i - shift) as u64))
            } else {
                0
            };
            if val != 0 {
                self.stamp(dst, val);
            } else {
                self.clear_line(dst);
            }
        }
    }

    /// Shifts timestamps UP by `count` rows within `[top_abs .. bottom_abs_excl)`, filling the
    /// newly exposed bottom `count` rows with `0` (partial-region `scroll_up`, `delete_lines`).
    pub(crate) fn shift_region_up(&mut self, top_abs: u64, bottom_abs_excl: u64, count: usize) {
        if self.timestamps.is_empty() || bottom_abs_excl <= top_abs || count == 0 {
            return;
        }
        let store_end = self
            .base_abs_line
            .saturating_add(self.timestamps.len() as u64);
        if bottom_abs_excl <= self.base_abs_line || top_abs >= store_end {
            return;
        }
        let Ok(region_len) = usize::try_from(bottom_abs_excl - top_abs) else {
            return;
        };
        if region_len > MAX_SPARSE_GAP {
            return;
        }
        let shift = count.min(region_len);
        for i in 0..region_len {
            let dst = top_abs.saturating_add(i as u64);
            let val = if i + shift < region_len {
                self.get(top_abs.saturating_add((i + shift) as u64))
            } else {
                0
            };
            if val != 0 {
                self.stamp(dst, val);
            } else {
                self.clear_line(dst);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_get_stamp_if_unset_and_clear_semantics() {
        let mut store = LineTimestampStore::new();
        assert!(store.is_empty());
        assert_eq!(store.get(0), 0);

        store.stamp(2, 1_000);
        assert_eq!(store.get(0), 0);
        assert_eq!(store.get(1), 0);
        assert_eq!(store.get(2), 1_000);

        // Prepend earlier line cleanly.
        store.stamp(0, 500);
        assert_eq!(store.get(0), 500);
        assert_eq!(store.get(1), 0);
        assert_eq!(store.get(2), 1_000);

        // Overwrite existing line vs stamp_if_unset.
        store.stamp_if_unset(2, 9_999);
        assert_eq!(store.get(2), 1_000);
        store.stamp_if_unset(1, 750);
        assert_eq!(store.get(1), 750);
        store.stamp(2, 2_000);
        assert_eq!(store.get(2), 2_000);

        // Single-line, range, and tail clears.
        store.clear_line(1);
        assert_eq!(store.get(1), 0);
        assert_eq!(store.get(0), 500);
        assert_eq!(store.get(2), 2_000);

        store.stamp(3, 3_000);
        store.stamp(4, 4_000);
        store.clear_range(1, 4);
        assert_eq!(store.get(0), 500);
        assert_eq!(store.get(2), 0);
        assert_eq!(store.get(3), 0);
        assert_eq!(store.get(4), 4_000);

        store.clear_from(4);
        assert_eq!(store.get(4), 0);
        assert_eq!(store.get(0), 500);
    }

    #[test]
    fn prune_before_keeps_store_bounded_and_preserves_newer_lines() {
        let mut store = LineTimestampStore::new();
        for line in 0..100u64 {
            store.stamp(line, 10_000 + line * 100);
        }
        store.prune_before(40);
        assert_eq!(store.get(39), 0);
        assert_eq!(store.get(40), 14_000);
        assert_eq!(store.get(99), 19_900);
        assert_eq!(store.timestamps.len(), 60);

        store.prune_before(200);
        assert!(store.is_empty());
        assert_eq!(store.get(99), 0);
    }

    #[test]
    fn shift_region_down_and_up_preserve_exact_row_timestamps() {
        let mut store = LineTimestampStore::new();
        for line in 0..6u64 {
            store.stamp(line, (line + 1) * 1_000);
        }
        // Shift [1..5) down by 2: row 1,2 become 0; row 3 gets old row 1 (2000); row 4 gets old row 2 (3000).
        store.shift_region_down(1, 5, 2);
        assert_eq!(store.get(0), 1_000);
        assert_eq!(store.get(1), 0);
        assert_eq!(store.get(2), 0);
        assert_eq!(store.get(3), 2_000);
        assert_eq!(store.get(4), 3_000);
        assert_eq!(store.get(5), 6_000);

        // Shift [1..5) up by 1: row 2 gets old row 3 (2000), row 3 gets old row 4 (3000), row 4 becomes 0.
        store.shift_region_up(1, 5, 1);
        assert_eq!(store.get(0), 1_000);
        assert_eq!(store.get(1), 0);
        assert_eq!(store.get(2), 2_000);
        assert_eq!(store.get(3), 3_000);
        assert_eq!(store.get(4), 0);
        assert_eq!(store.get(5), 6_000);
    }
}
