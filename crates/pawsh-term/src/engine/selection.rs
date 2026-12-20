//! Text selection operations (simple, semantic word, logical line, rectangular block)
//! over the live grid and scrollback buffer.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::Flags as AlacFlags;
use pawsh_core::SelectionPoint;

use super::TerminalEngine;

impl TerminalEngine {
    /// Converts a viewport-relative `(col, row)` coordinate into a grid [`SelectionPoint`]
    /// accounting for the current scrollback `display_offset`.
    pub fn viewport_to_point(&self, col: usize, row: usize) -> SelectionPoint {
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let clamped_col = col.min(cols.saturating_sub(1));
        let clamped_row = row.min(rows.saturating_sub(1));
        let line = clamped_row as i32 - self.display_offset() as i32;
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
        self.term.selection = Some(Selection::new(
            SelectionType::Lines,
            alac_point,
            Side::Left,
        ));
        self.bump_generation();
    }

    /// Clears the active text selection.
    pub fn clear_selection(&mut self) {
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
            if cell.flags.contains(AlacFlags::WIDE_CHAR)
                && alac_point.column.0 + 1 < grid.columns()
            {
                return range.contains(Point::new(
                    alac_point.line,
                    Column(alac_point.column.0 + 1),
                ));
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
