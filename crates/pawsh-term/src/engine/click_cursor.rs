//! Click-to-move-cursor calculation and VT/xterm/Kitty arrow-key encoding.
//!
//! Translates a mouse click at viewport `(col, row)` into the exact sequence of arrow keys
//! needed to move the interactive cursor from its current cell to the clicked cell:
//! - Honors OSC 133 `B` prompt origins when available, falling back to exact byte-to-cell
//!   mapped heuristic prompt detection (`bash`, `zsh`, `fish`, PowerShell, `cmd.exe`, Starship,
//!   Oh-My-Zsh, Powerline).
//! - Counts logical characters across wide CJK/emoji cells (`WIDE_CHAR_SPACER` /
//!   `LEADING_WIDE_CHAR_SPACER`) and soft-wrapped (`WRAPLINE`) multi-row commands so cursor
//!   movement lands on the exact clicked character.
//! - Ignores right-aligned RPROMPT segments and clamps clicks past end-of-line to the end of
//!   the typed command.
//! - Encodes keys via [`TerminalEngine::encode_input`], automatically honoring DECCKM
//!   (`APP_CURSOR`) and Kitty Keyboard Protocol flags.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags as AlacFlags;
use pawsh_core::{KeyCode, Modifiers, TerminalInputEvent};

use super::{TerminalEngine, is_soft_wrapped_continuation, osc133, usize_to_i32_sat};

/// Safety cap on synthesized arrow-key steps emitted for a single mouse click.
pub const MAX_CLICK_CURSOR_STEPS: usize = 2_048;

/// Maximum soft-wrapped rows traversed in either direction when locating the active command line.
const MAX_WRAP_WALK_ROWS: u64 = 16;

/// Computed cursor movement delta for a mouse click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickCursorMove {
    /// Positive = Right, negative = Left.
    pub horizontal: i32,
    /// Positive = Down, negative = Up (only populated on explicit `Alt+Click` in alternate screen).
    pub vertical: i32,
}

impl ClickCursorMove {
    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.horizontal == 0 && self.vertical == 0
    }
}

impl TerminalEngine {
    /// Computes the signed cursor arrow-key steps needed to move the terminal cursor to viewport
    /// cell `(col, row)`.
    ///
    /// When `explicit_alt` is `false` (plain left-click), movement is strictly restricted to the
    /// active interactive shell prompt's logical command line so clicking command output, blank
    /// lines, or running programs never emits stray escape sequences.
    ///
    /// When `explicit_alt` is `true` (`Alt+Click` / `Option+Click`), horizontal movement also
    /// works on unrecognized/REPL lines in primary screen, and 2D movement (Up/Down + Left/Right)
    /// is supported in non-mouse-reporting alternate-screen editors (such as `nano`).
    #[must_use]
    pub fn compute_click_cursor_move(
        &self,
        col: usize,
        row: usize,
        explicit_alt: bool,
    ) -> Option<ClickCursorMove> {
        let mode = *self.term.mode();
        if !mode.contains(TermMode::SHOW_CURSOR)
            || mode.contains(TermMode::VI)
            || mode.intersects(
                TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
            )
        {
            return None;
        }

        let grid = self.term.grid();
        if grid.display_offset() > 0 {
            return None;
        }

        let cols = grid.columns();
        let rows = grid.screen_lines();
        if cols == 0 || rows == 0 || row >= rows {
            return None;
        }

        let target_col = col.min(cols - 1);
        let cursor_point = grid.cursor.point;
        let cursor_row = usize::try_from(cursor_point.line.0).ok()?;
        if cursor_row >= rows {
            return None;
        }
        let cursor_col = if grid.cursor.input_needs_wrap {
            cols
        } else {
            cursor_point.column.0.min(cols)
        };

        // Alternate screen: never fire on plain click; allow explicit Alt+Click 2D navigation.
        if mode.contains(TermMode::ALT_SCREEN) {
            if !explicit_alt {
                return None;
            }
            let target_line = Line(usize_to_i32_sat(row));
            let vertical = usize_to_i32_sat(row) - usize_to_i32_sat(cursor_row);
            let horizontal = self.signed_non_spacer_delta_on_line(
                target_line,
                cursor_col.min(cols - 1),
                target_col,
            );
            let mv = clamp_click_move(ClickCursorMove {
                horizontal,
                vertical,
            });
            return (!mv.is_empty()).then_some(mv);
        }

        // Primary screen: locate the cursor's continuous soft-wrapped logical line.
        let cur_abs = self.abs_tracker.line_to_abs(cursor_point.line);
        let target_abs = self.abs_tracker.line_to_abs(Line(usize_to_i32_sat(row)));

        let mut logical_start_abs = cur_abs;
        let min_walk = cur_abs.saturating_sub(MAX_WRAP_WALK_ROWS);
        while logical_start_abs > min_walk
            && is_soft_wrapped_continuation(
                &self.term,
                &self.abs_tracker,
                logical_start_abs - 1,
                logical_start_abs,
            )
        {
            logical_start_abs -= 1;
        }

        let max_screen_abs = self.abs_tracker.abs_line_zero + rows.saturating_sub(1) as u64;
        let max_walk = cur_abs
            .saturating_add(MAX_WRAP_WALK_ROWS)
            .min(max_screen_abs);
        let mut logical_end_abs = cur_abs;
        while logical_end_abs < max_walk
            && is_soft_wrapped_continuation(
                &self.term,
                &self.abs_tracker,
                logical_end_abs,
                logical_end_abs + 1,
            )
        {
            logical_end_abs += 1;
        }

        // Only move along the cursor's active logical line (never emit Up/Down shell history).
        if target_abs < logical_start_abs || target_abs > logical_end_abs {
            return None;
        }

        let prompt_bound =
            self.resolve_click_prompt_origin(logical_start_abs, cur_abs, cursor_col, explicit_alt)?;
        let (min_abs, min_col) = match prompt_bound {
            ClickPromptBound::PromptStart(abs, col_idx) => (abs, col_idx),
            ClickPromptBound::UnpromptedAltLine => (logical_start_abs, 0),
        };

        // Ignore clicks inside the prompt prefix itself.
        if (target_abs, target_col) < (min_abs, min_col) {
            return None;
        }

        let (end_abs, end_col) = self.resolve_logical_command_end(
            logical_start_abs,
            logical_end_abs,
            (min_abs, min_col),
            (cur_abs, cursor_col),
        );

        let clamped_target = if (target_abs, target_col) > (end_abs, end_col) {
            (end_abs, end_col)
        } else {
            (target_abs, target_col)
        };

        let cursor_pos = (cur_abs, cursor_col);
        if clamped_target == cursor_pos {
            return None;
        }

        let (pos_a, pos_b, moving_right) = if clamped_target > cursor_pos {
            (cursor_pos, clamped_target, true)
        } else {
            (clamped_target, cursor_pos, false)
        };

        let steps = self.count_non_spacer_cells_between(pos_a, pos_b);
        if steps == 0 {
            return None;
        }
        let mag = usize_to_i32_sat(steps.min(MAX_CLICK_CURSOR_STEPS));
        let horizontal = if moving_right { mag } else { -mag };
        Some(ClickCursorMove {
            horizontal,
            vertical: 0,
        })
    }

    /// Computes and encodes the terminal wire bytes for a click-to-move-cursor gesture at
    /// viewport cell `(col, row)`, returning `None` when no movement should be sent.
    #[must_use]
    pub fn encode_click_cursor_move(
        &self,
        col: usize,
        row: usize,
        explicit_alt: bool,
    ) -> Option<Vec<u8>> {
        let mv = self.compute_click_cursor_move(col, row, explicit_alt)?;
        let mut out = Vec::new();

        if mv.vertical != 0 {
            let code = if mv.vertical < 0 {
                KeyCode::Up
            } else {
                KeyCode::Down
            };
            let seq = self.encode_input(&TerminalInputEvent::Key {
                code,
                modifiers: Modifiers::empty(),
            });
            let count = usize::try_from(mv.vertical.unsigned_abs())
                .unwrap_or(0)
                .min(MAX_CLICK_CURSOR_STEPS);
            out.reserve(seq.len().saturating_mul(count));
            for _ in 0..count {
                out.extend_from_slice(&seq);
            }
        }

        if mv.horizontal != 0 {
            let code = if mv.horizontal < 0 {
                KeyCode::Left
            } else {
                KeyCode::Right
            };
            let seq = self.encode_input(&TerminalInputEvent::Key {
                code,
                modifiers: Modifiers::empty(),
            });
            let count = usize::try_from(mv.horizontal.unsigned_abs())
                .unwrap_or(0)
                .min(MAX_CLICK_CURSOR_STEPS);
            out.reserve(seq.len().saturating_mul(count));
            for _ in 0..count {
                out.extend_from_slice(&seq);
            }
        }

        (!out.is_empty()).then_some(out)
    }

    fn resolve_click_prompt_origin(
        &self,
        logical_start_abs: u64,
        cur_abs: u64,
        cursor_col: usize,
        explicit_alt: bool,
    ) -> Option<ClickPromptBound> {
        let try_heuristic = || -> Option<ClickPromptBound> {
            self.find_heuristic_prompt_origin_cell(logical_start_abs, cur_abs, cursor_col)
                .map(|(abs, col)| ClickPromptBound::PromptStart(abs, col))
        };

        if self.blocks.has_osc133() {
            let Some(prompt_block) = self.blocks.active_prompt_block() else {
                if self
                    .running_command()
                    .is_some_and(osc133::is_interactive_subshell_command)
                    && let Some(bound) = try_heuristic()
                {
                    return Some(bound);
                }
                return explicit_alt.then_some(ClickPromptBound::UnpromptedAltLine);
            };

            if self.blocks.active_prompt_has_command_start() {
                let start_abs = prompt_block.command_start_abs_line;
                let start_col = usize::from(prompt_block.command_start_col);
                let valid_range = (cur_abs == start_abs && cursor_col >= start_col)
                    || (cur_abs > start_abs
                        && is_soft_wrapped_continuation(
                            &self.term,
                            &self.abs_tracker,
                            start_abs,
                            cur_abs,
                        ));
                if valid_range {
                    return Some(ClickPromptBound::PromptStart(start_abs, start_col));
                }
                if cur_abs < start_abs || (cur_abs == start_abs && cursor_col < start_col) {
                    return try_heuristic()
                        .or_else(|| explicit_alt.then_some(ClickPromptBound::UnpromptedAltLine));
                }
                return explicit_alt.then_some(ClickPromptBound::UnpromptedAltLine);
            }

            return try_heuristic()
                .or_else(|| explicit_alt.then_some(ClickPromptBound::UnpromptedAltLine));
        }

        try_heuristic().or_else(|| explicit_alt.then_some(ClickPromptBound::UnpromptedAltLine))
    }

    /// Scans the logical line from `(logical_start_abs, 0)` up to `(cur_abs, cursor_col)` and
    /// maps [`osc133::find_heuristic_prompt_split`]'s byte offset back to the exact `(abs_line, col)`
    /// grid cell (handling multi-byte UTF-8, wide CJK/emoji cells, combining marks, and wrapping).
    fn find_heuristic_prompt_origin_cell(
        &self,
        logical_start_abs: u64,
        cur_abs: u64,
        cursor_col: usize,
    ) -> Option<(u64, usize)> {
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 || cur_abs < logical_start_abs {
            return None;
        }
        let min_line = -usize_to_i32_sat(grid.history_size());
        let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;

        let mut raw = String::new();
        let mut cell_offsets: Vec<(usize, u64, usize)> = Vec::new();

        for abs_line in logical_start_abs..=cur_abs {
            let grid_line = self.abs_tracker.abs_to_line(abs_line)?;
            if grid_line.0 < min_line || grid_line.0 > max_line {
                return None;
            }
            let row = &grid[grid_line];
            let col_limit = if abs_line == cur_abs {
                cursor_col.min(cols)
            } else {
                cols
            };
            for col in 0..col_limit {
                let cell = &row[Column(col)];
                if cell
                    .flags
                    .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                cell_offsets.push((raw.len(), abs_line, col));
                raw.push(cell.c);
                if let Some(zw) = cell.zerowidth() {
                    for &ch in zw {
                        raw.push(ch);
                    }
                }
            }
        }

        let (_delim_byte, after_byte) = osc133::find_heuristic_prompt_split(&raw)?;
        if after_byte >= raw.len() {
            return Some((cur_abs, cursor_col));
        }

        match cell_offsets.binary_search_by_key(&after_byte, |&(byte_pos, _, _)| byte_pos) {
            Ok(idx) => {
                let (_, abs_line, col) = cell_offsets[idx];
                Some((abs_line, col))
            }
            Err(idx) => {
                if let Some(&(_, abs_line, col)) = cell_offsets.get(idx) {
                    Some((abs_line, col))
                } else {
                    Some((cur_abs, cursor_col))
                }
            }
        }
    }

    /// Resolves the exclusive logical end `(end_abs, end_col)` of the editable command line,
    /// stripping trailing spaces and any right-aligned RPROMPT while never clamping before
    /// `cursor_pos` or `min_pos`.
    fn resolve_logical_command_end(
        &self,
        logical_start_abs: u64,
        logical_end_abs: u64,
        min_pos: (u64, usize),
        cursor_pos: (u64, usize),
    ) -> (u64, usize) {
        let grid = self.term.grid();
        let cols = grid.columns();
        let floor_pos = cursor_pos.max(min_pos);
        if cols == 0 {
            return floor_pos;
        }
        let min_line = -usize_to_i32_sat(grid.history_size());
        let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;

        let Some(end_grid_line) = self.abs_tracker.abs_to_line(logical_end_abs) else {
            return floor_pos;
        };
        if end_grid_line.0 < min_line || end_grid_line.0 > max_line {
            return floor_pos;
        }

        let row = &grid[end_grid_line];
        let row_min_col = if logical_end_abs == min_pos.0 {
            min_pos.1.min(cols)
        } else {
            0
        };

        // Detect right-aligned RPROMPT on single non-wrapped rows: non-blank text flush within
        // 1 cell of the right margin, separated from earlier content by >= 4 consecutive spaces.
        let mut scan_limit = cols;
        if logical_start_abs == logical_end_abs {
            let mut last_visual_end = row_min_col;
            for col in (row_min_col..cols).rev() {
                let cell = &row[Column(col)];
                if !is_blank_cell(cell) {
                    last_visual_end = cell_end_col(cell, col, cols);
                    break;
                }
            }
            if last_visual_end + 1 >= cols {
                let rprompt_floor = floor_pos.1.min(cols);
                let mut blank_run = 0usize;
                for col in (rprompt_floor..last_visual_end).rev() {
                    let cell = &row[Column(col)];
                    if is_blank_cell(cell) {
                        blank_run += 1;
                        if blank_run >= 4 {
                            // Everything to the right of this >= 4-space gap is RPROMPT.
                            scan_limit = col;
                            break;
                        }
                    } else {
                        blank_run = 0;
                    }
                }
            }
        }

        let mut content_end_col = row_min_col;
        for col in (row_min_col..scan_limit).rev() {
            let cell = &row[Column(col)];
            if !is_blank_cell(cell) {
                content_end_col = cell_end_col(cell, col, cols);
                break;
            }
        }

        (logical_end_abs, content_end_col).max(floor_pos)
    }

    fn count_non_spacer_cells_between(&self, pos_a: (u64, usize), pos_b: (u64, usize)) -> usize {
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 || pos_a >= pos_b {
            return 0;
        }
        let min_line = -usize_to_i32_sat(grid.history_size());
        let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;

        let mut steps = 0usize;
        let mut line_abs = pos_a.0;
        let mut col = pos_a.1;
        while (line_abs, col) < pos_b && steps < MAX_CLICK_CURSOR_STEPS {
            if col >= cols {
                line_abs += 1;
                col = 0;
                continue;
            }
            let Some(grid_line) = self.abs_tracker.abs_to_line(line_abs) else {
                break;
            };
            if grid_line.0 < min_line || grid_line.0 > max_line {
                break;
            }
            let cell = &grid[grid_line][Column(col)];
            if !cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                steps += 1;
            }
            col += 1;
        }
        steps
    }

    fn signed_non_spacer_delta_on_line(
        &self,
        grid_line: Line,
        from_col: usize,
        to_col: usize,
    ) -> i32 {
        if from_col == to_col {
            return 0;
        }
        let grid = self.term.grid();
        let cols = grid.columns();
        if cols == 0 {
            return 0;
        }
        let min_line = -usize_to_i32_sat(grid.history_size());
        let max_line = usize_to_i32_sat(grid.screen_lines()) - 1;
        if grid_line.0 < min_line || grid_line.0 > max_line {
            return 0;
        }
        let row = &grid[grid_line];
        let (start, end, right) = if to_col > from_col {
            (from_col.min(cols), to_col.min(cols), true)
        } else {
            (to_col.min(cols), from_col.min(cols), false)
        };
        let mut steps = 0usize;
        for col in start..end {
            let cell = &row[Column(col)];
            if !cell
                .flags
                .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
            {
                steps += 1;
            }
        }
        let mag = usize_to_i32_sat(steps.min(MAX_CLICK_CURSOR_STEPS));
        if right { mag } else { -mag }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClickPromptBound {
    PromptStart(u64, usize),
    UnpromptedAltLine,
}

#[inline]
fn is_blank_cell(cell: &alacritty_terminal::term::cell::Cell) -> bool {
    cell.c == ' '
        && !cell
            .flags
            .intersects(AlacFlags::WIDE_CHAR_SPACER | AlacFlags::LEADING_WIDE_CHAR_SPACER)
}

#[inline]
fn cell_end_col(cell: &alacritty_terminal::term::cell::Cell, col: usize, cols: usize) -> usize {
    if cell.flags.contains(AlacFlags::WIDE_CHAR) {
        (col + 2).min(cols)
    } else {
        (col + 1).min(cols)
    }
}

#[inline]
fn clamp_click_move(mv: ClickCursorMove) -> ClickCursorMove {
    let cap = usize_to_i32_sat(MAX_CLICK_CURSOR_STEPS);
    ClickCursorMove {
        horizontal: mv.horizontal.clamp(-cap, cap),
        vertical: mv.vertical.clamp(-cap, cap),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::TerminalSize;

    #[test]
    fn plain_click_moves_left_right_clamps_eol_and_ignores_prompt_and_output() {
        let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 100);
        engine.process_bytes(b"previous output line\r\nuser@host:~/proj$ echo hello world");

        // Prompt `"user@host:~/proj$ "` is 18 cols (0..18). Command `"echo hello world"` is 18..34.
        // Cursor is at row 1, col 34.
        assert_eq!(
            engine.compute_click_cursor_move(23, 1, false),
            Some(ClickCursorMove {
                horizontal: -11,
                vertical: 0,
            })
        );
        assert_eq!(
            engine.encode_click_cursor_move(23, 1, false),
            Some(b"\x1b[D".repeat(11))
        );

        // Clicking past end of line when already at EOL emits nothing.
        assert_eq!(engine.compute_click_cursor_move(50, 1, false), None);

        // Move cursor left to 'e' of "echo" (col 18), then click past EOL -> moves right to col 34.
        engine.process_bytes(b"\x1b[16D");
        assert_eq!(
            engine.compute_click_cursor_move(50, 1, false),
            Some(ClickCursorMove {
                horizontal: 16,
                vertical: 0,
            })
        );
        assert_eq!(
            engine.encode_click_cursor_move(50, 1, false),
            Some(b"\x1b[C".repeat(16))
        );

        // Clicking inside the prompt prefix is ignored.
        assert_eq!(engine.compute_click_cursor_move(4, 1, false), None);

        // Clicking on previous output row or empty row below is ignored.
        assert_eq!(engine.compute_click_cursor_move(5, 0, false), None);
        assert_eq!(engine.compute_click_cursor_move(5, 4, false), None);
    }

    #[test]
    fn cjk_wide_characters_count_as_single_character_steps() {
        let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 100);
        // "PS E:\\项目> echo 你好世界"
        // Cols: P(0) S(1) ' '(2) E(3) :(4) \(5) 项(6,7) 目(8,9) >(10) ' '(11)
        //       e(12) c(13) h(14) o(15) ' '(16) 你(17,18) 好(19,20) 世(21,22) 界(23,24), cursor=25
        engine.process_bytes("PS E:\\项目> echo 你好世界".as_bytes());

        // Click left half of '你' (col 17) from col 25: 4 CJK chars -> 4 Left arrows.
        assert_eq!(
            engine.compute_click_cursor_move(17, 0, false),
            Some(ClickCursorMove {
                horizontal: -4,
                vertical: 0,
            })
        );

        // Click right half spacer of '你' (col 18) from col 25: 3 CJK chars -> lands right after '你'.
        assert_eq!(
            engine.compute_click_cursor_move(18, 0, false),
            Some(ClickCursorMove {
                horizontal: -3,
                vertical: 0,
            })
        );

        // Click on 'e' of "echo" (col 12): 5 ASCII ("echo ") + 4 CJK = 9 Left arrows.
        assert_eq!(
            engine.compute_click_cursor_move(12, 0, false),
            Some(ClickCursorMove {
                horizontal: -9,
                vertical: 0,
            })
        );

        // Clicking inside CJK prompt path (col 8) is ignored.
        assert_eq!(engine.compute_click_cursor_move(8, 0, false), None);
    }

    #[test]
    fn soft_wrapped_multiline_command_moves_across_wrap_boundaries() {
        let mut engine = TerminalEngine::new(TerminalSize::new(12, 8), 100);
        // Row 0 (WRAPLINE): "$ 0123456789" (12 cols)
        // Row 1:            "abcdef" (6 cols, cursor at row 1, col 6)
        engine.process_bytes(b"$ 0123456789abcdef");

        // Click '5' on row 0 col 7 -> remaining on row 0: '5','6','7','8','9' (5) + row 1: 'a'..'f' (6) = 11 Left.
        assert_eq!(
            engine.compute_click_cursor_move(7, 0, false),
            Some(ClickCursorMove {
                horizontal: -11,
                vertical: 0,
            })
        );

        // Move cursor to row 0 col 2 ('0') via CUP, then click 'c' on row 1 col 2 -> 10 + 2 = 12 Right.
        engine.process_bytes(b"\x1b[1;3H");
        assert_eq!(
            engine.compute_click_cursor_move(2, 1, false),
            Some(ClickCursorMove {
                horizontal: 12,
                vertical: 0,
            })
        );
    }

    #[test]
    fn osc133_prompt_and_running_command_gating_and_decckm_encoding() {
        let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 100);
        // Emit OSC 133 A (prompt start), prompt text, OSC 133 B (command start), command text.
        engine.process_bytes(b"\x1b]133;A\x07custom-prompt> \x1b]133;B\x07git status");
        // Enable DECCKM application cursor mode (`\x1b[?1h`).
        engine.process_bytes(b"\x1b[?1h");

        // Click on 's' of "status" (col 19) from col 25 -> 6 Left arrows in SS3 format (`\x1bOD`).
        assert_eq!(
            engine.encode_click_cursor_move(19, 0, false),
            Some(b"\x1bOD".repeat(6))
        );

        // Emit OSC 133 C (command running) -> plain click MUST NOT emit arrow keys!
        engine.process_bytes(b"\x1b]133;C\x07\r\nrunning output");
        assert_eq!(engine.compute_click_cursor_move(3, 1, false), None);

        // Explicit Alt+Click on the cursor's current line still works during interactive stdin.
        assert_eq!(
            engine.compute_click_cursor_move(3, 1, true),
            Some(ClickCursorMove {
                horizontal: -11,
                vertical: 0,
            })
        );
    }

    #[test]
    fn rprompt_is_excluded_from_command_end_clamping() {
        let mut engine = TerminalEngine::new(TerminalSize::new(50, 6), 100);
        // Prompt "$ echo hi" + right-aligned RPROMPT "12:34:56" at cols 42..50, cursor at col 5 ('h' of echo? 'o' of echo).
        engine.process_bytes(b"$ echo hi\x1b[1;43H12:34:56\x1b[1;6H");

        // Clicking blank gap at col 30 clamps to end of "echo hi" (col 9), NOT col 30 or col 50!
        assert_eq!(
            engine.compute_click_cursor_move(30, 0, false),
            Some(ClickCursorMove {
                horizontal: 4,
                vertical: 0,
            })
        );
    }

    #[test]
    fn guards_block_alt_screen_plain_click_mouse_reporting_scrollback_hidden_cursor_and_vi_mode() {
        let mut engine = TerminalEngine::new(TerminalSize::new(40, 10), 100);
        engine.process_bytes(b"$ echo hello");

        // Hidden cursor (DECTCEM off): blocked for both plain and Alt+Click.
        engine.process_bytes(b"\x1b[?25l");
        assert_eq!(engine.compute_click_cursor_move(4, 0, false), None);
        assert_eq!(engine.compute_click_cursor_move(4, 0, true), None);
        engine.process_bytes(b"\x1b[?25h");

        // Mouse reporting active: blocked.
        engine.process_bytes(b"\x1b[?1000h");
        assert_eq!(engine.compute_click_cursor_move(4, 0, false), None);
        assert_eq!(engine.compute_click_cursor_move(4, 0, true), None);
        engine.process_bytes(b"\x1b[?1000l");

        // Vi mode active: blocked.
        engine.enter_vi_mode();
        assert_eq!(engine.compute_click_cursor_move(4, 0, false), None);
        engine.exit_vi_mode();

        // Alt-screen: plain click blocked, explicit Alt+Click produces 2D movement.
        engine.process_bytes(b"\x1b[?1049h\x1b[3;6Hhello");
        // Cursor is at row 2, col 10 (1-based row 3, col 11).
        assert_eq!(engine.compute_click_cursor_move(4, 0, false), None);
        assert_eq!(
            engine.compute_click_cursor_move(4, 0, true),
            Some(ClickCursorMove {
                horizontal: -6,
                vertical: -2,
            })
        );
        assert_eq!(
            engine.encode_click_cursor_move(4, 0, true),
            Some([b"\x1b[A".repeat(2), b"\x1b[D".repeat(6)].concat())
        );
    }
}
