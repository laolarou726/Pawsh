//! Text selection operations (simple, semantic word, logical line, rectangular block)
//! over the live grid and scrollback buffer.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Flags as AlacFlags, LineLength};
use pawsh_core::SelectionPoint;

use super::{SelectOutputOutcome, TerminalEngine};

impl TerminalEngine {
    /// Converts a viewport-relative `(col, row)` coordinate into a grid [`SelectionPoint`]
    /// accounting for the current scrollback `display_offset`.
    pub fn viewport_to_point(&self, col: usize, row: usize) -> SelectionPoint {
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let line =
            super::usize_to_i32_sat(clamped_row) - super::usize_to_i32_sat(self.display_offset());
        SelectionPoint {
            line,
            col: clamped_col,
        }
    }

    /// Begins a new text selection at grid coordinate `point`.
    pub fn start_selection(&mut self, point: SelectionPoint, block: bool) {
        let alac_point = self.clamp_selection_point(point);
        let ty = if block {
            SelectionType::Block
        } else {
            SelectionType::Simple
        };
        self.term.selection = Some(Selection::new(ty, alac_point, Side::Left));
        self.bump_generation();
    }

    /// Begins a normal text selection at viewport cell `(col, row)`.
    pub fn start_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.start_selection(point, false);
    }

    /// Begins a rectangular block text selection at viewport cell `(col, row)`.
    pub fn start_block_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.start_selection(point, true);
    }

    /// Extends the active text selection endpoint to grid coordinate `point`.
    pub fn update_selection(&mut self, point: SelectionPoint) {
        let alac_point = self.clamp_selection_point(point);
        if let Some(selection) = &mut self.term.selection {
            selection.update(alac_point, Side::Right);
            selection.include_all();
            self.bump_generation();
        }
    }

    /// Extends the active text selection endpoint to viewport cell `(col, row)`.
    pub fn update_selection_at(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        self.update_selection(point);
    }

    /// Selects the semantic word (or matching bracket expression) at viewport cell `(col, row)`.
    pub fn select_word(&mut self, col: usize, row: usize) {
        let point = self.viewport_to_point(col, row);
        let alac_point = self.clamp_selection_point(point);
        self.term.selection = Some(Selection::new(
            SelectionType::Semantic,
            alac_point,
            Side::Left,
        ));
        self.bump_generation();
    }

    /// Selects the entire logical line (including soft-wrapped continuation lines) at viewport `row`.
    pub fn select_line(&mut self, row: usize) {
        let point = self.viewport_to_point(0, row);
        let alac_point = self.clamp_selection_point(point);
        self.term.selection = Some(Selection::new(SelectionType::Lines, alac_point, Side::Left));
        self.bump_generation();
    }

    /// Selects all retained scrollback history and visible screen lines.
    pub fn select_all(&mut self) {
        let grid = self.term.grid();
        let topmost = grid.topmost_line();
        let bottommost = grid.bottommost_line();
        let last_col = Column(grid.columns().saturating_sub(1));
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(topmost, Column(0)),
            Side::Left,
        );
        selection.update(Point::new(bottommost, last_col), Side::Right);
        selection.include_all();
        self.term.selection = Some(selection);
        self.bump_generation();
    }

    /// Selects the output text range (`C..D` mark span) of the last completed OSC 133 command
    /// block inside the retained terminal grid.
    ///
    /// Automatically expands the block if it was collapsed and scrolls its start row into view
    /// if currently off-screen.
    pub fn select_last_output(&mut self) -> SelectOutputOutcome {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return SelectOutputOutcome::NoCompletedCommand;
        }
        let Some(block) = self.blocks.last_completed_block() else {
            return SelectOutputOutcome::NoCompletedCommand;
        };
        let block_id = block.id;
        let was_collapsed = block.collapsed;
        let Some(out_start) = block.output_start_abs_line else {
            return SelectOutputOutcome::EmptyOutput { block_id };
        };
        let Some(out_end) = block.end_abs_line else {
            return SelectOutputOutcome::EmptyOutput { block_id };
        };
        if out_end < out_start {
            return SelectOutputOutcome::EmptyOutput { block_id };
        }

        let (history, screen_rows, cols) = {
            let grid = self.term.grid();
            (grid.history_size(), grid.screen_lines(), grid.columns())
        };
        if cols == 0 || screen_rows == 0 {
            return SelectOutputOutcome::EmptyOutput { block_id };
        }

        let oldest = self.abs_tracker.oldest_retained_abs_line(history);
        let max_abs = self
            .abs_tracker
            .abs_line_zero
            .saturating_add(screen_rows.saturating_sub(1) as u64);
        let clamped_start = out_start.max(oldest);
        let clamped_end = out_end.min(max_abs);
        if clamped_end < clamped_start {
            return SelectOutputOutcome::EmptyOutput { block_id };
        }

        let (Some(start_line), Some(end_line)) = (
            self.abs_tracker.abs_to_line(clamped_start),
            self.abs_tracker.abs_to_line(clamped_end),
        ) else {
            return SelectOutputOutcome::EmptyOutput { block_id };
        };

        let min_line = -super::usize_to_i32_sat(history);
        let max_line = super::usize_to_i32_sat(screen_rows) - 1;
        if start_line.0 < min_line || end_line.0 > max_line {
            return SelectOutputOutcome::EmptyOutput { block_id };
        }

        if was_collapsed {
            self.blocks.set_collapsed(block_id, false);
            self.force_full_damage = true;
            self.mark_grid_mutated();
        }

        let end_col = {
            let grid = self.term.grid();
            let row = &grid[end_line];
            let occupied = row.line_length().0.min(cols);
            if occupied > 0 { occupied - 1 } else { 0 }
        };

        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(start_line, Column(0)),
            Side::Left,
        );
        selection.update(Point::new(end_line, Column(end_col)), Side::Right);
        selection.include_all();
        self.term.selection = Some(selection);
        let _ = self.scroll_to_abs_line(clamped_start);
        self.bump_generation();

        SelectOutputOutcome::Selected {
            block_id,
            start_abs_line: clamped_start,
            end_abs_line: clamped_end,
        }
    }

    /// Returns `true` if a non-empty text selection is currently active.
    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    /// Clears the active text selection.
    pub fn clear_selection(&mut self) {
        self.vi.clear_selection();
        if self.term.selection.take().is_some() {
            self.bump_generation();
        }
    }

    /// Returns the currently selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    /// Returns `true` if viewport cell `(col, row)` is inside the active selection.
    pub fn is_viewport_cell_selected(&self, col: usize, row: usize) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        let point = self.viewport_to_point(col, row);
        let alac_point = Point::new(Line(point.line), Column(point.col));
        if range.contains(alac_point) {
            return true;
        }
        // Highlight leading wide character cell if its trailing spacer is selected.
        let grid = self.term.grid();
        if alac_point.line >= grid.topmost_line()
            && alac_point.line <= grid.bottommost_line()
            && alac_point.column.0 < grid.columns()
        {
            let cell = &grid[alac_point.line][alac_point.column];
            if cell.flags.contains(AlacFlags::WIDE_CHAR) && alac_point.column.0 + 1 < grid.columns()
            {
                return range
                    .contains(Point::new(alac_point.line, Column(alac_point.column.0 + 1)));
            }
        }
        false
    }

    pub(crate) fn selection_range(&self) -> Option<SelectionRange> {
        self.term
            .selection
            .as_ref()
            .and_then(|sel| sel.to_range(&self.term))
    }

    pub(crate) fn clamp_selection_point(&self, point: SelectionPoint) -> Point {
        let grid = self.term.grid();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;
        let clamped_line = point.line.clamp(topmost, bottommost);
        let clamped_col = point.col.min(grid.columns().saturating_sub(1));
        Point::new(Line(clamped_line), Column(clamped_col))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;

    #[test]
    fn select_all_covers_scrollback_and_live_screen() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
        for i in 0..8 {
            engine.process_bytes(format!("line_{i:02}\r\n").as_bytes());
        }
        assert!(!engine.has_selection());

        engine.select_all();
        assert!(engine.has_selection());
        let selected = engine
            .selected_text()
            .expect("expected non-empty selection");
        assert!(
            selected.contains("line_00"),
            "missing scrollback line: {selected:?}"
        );
        assert!(
            selected.contains("line_07"),
            "missing bottom line: {selected:?}"
        );

        engine.clear_selection();
        assert!(!engine.has_selection());
        assert!(engine.selected_text().is_none());
    }

    #[test]
    fn word_and_line_selection_extend_cleanly_on_drag() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 6), 100);
        engine.process_bytes(b"alpha beta gamma\r\nsecond line here\r\n");

        // Double-click word "alpha" then drag onto "beta"
        engine.select_word(1, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("alpha"));
        engine.update_selection_at(7, 0);
        assert_eq!(engine.selected_text().as_deref(), Some("alpha beta"));

        // Triple-click first line then drag onto second line (Lines selection includes `\n`).
        engine.select_line(0);
        assert_eq!(
            engine.selected_text().as_deref(),
            Some("alpha beta gamma\n")
        );
        engine.update_selection_at(3, 1);
        assert_eq!(
            engine.selected_text().as_deref(),
            Some("alpha beta gamma\nsecond line here\n")
        );
    }
}
