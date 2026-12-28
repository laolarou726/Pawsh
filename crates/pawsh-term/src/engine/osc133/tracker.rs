use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pawsh_core::{
    CommandBlock, CommandBlockId, CommandBlockState, Osc133Marker, PromptMark, PromptMarkStatus,
    empty_prompt_marks,
};

use super::MAX_COMMAND_BLOCKS;

#[inline]
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Tracks semantic shell [`CommandBlock`]s from OSC 133 A/B/C/D markers with a bounded
/// [`MAX_COMMAND_BLOCKS`] ring, collapse/expand counts, cached prompt mark coordinates,
/// and pending control events.
pub(crate) struct CommandBlockTracker {
    blocks: Vec<CommandBlock>,
    next_id: u64,
    collapsed_count: usize,
    pending_events: Vec<(CommandBlockId, Osc133Marker)>,
    leading_space_blocks: Vec<CommandBlockId>,
    /// Preserves the ID of a `Running` block whose rows were erased in place (e.g. ConPTY `cls`
    /// via `CSI H + CSI 0 J`) so its subsequent `OSC 133;D` still emits a completion event
    /// without resurrecting a phantom block on an erased row.
    erased_running_id: Option<CommandBlockId>,
    cwd: Option<Arc<str>>,
    cwd_dirty: bool,
    active_prompt_has_b: bool,
    cached_prompt_marks: Arc<[PromptMark]>,
    prompt_marks_revision: u64,
    prompt_marks_dirty: bool,
}

impl Default for CommandBlockTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandBlockTracker {
    pub(crate) fn new() -> Self {
        Self {
            blocks: Vec::new(),
            next_id: 1,
            collapsed_count: 0,
            pending_events: Vec::new(),
            leading_space_blocks: Vec::new(),
            erased_running_id: None,
            cwd: None,
            cwd_dirty: false,
            active_prompt_has_b: false,
            cached_prompt_marks: empty_prompt_marks(),
            prompt_marks_revision: 0,
            prompt_marks_dirty: false,
        }
    }

    #[inline]
    fn mark_prompt_marks_dirty(&mut self) {
        self.prompt_marks_dirty = true;
        self.prompt_marks_revision = self.prompt_marks_revision.saturating_add(1);
    }

    pub(crate) fn clear(&mut self) {
        let had_blocks = !self.blocks.is_empty();
        self.blocks.clear();
        self.collapsed_count = 0;
        self.pending_events.clear();
        self.leading_space_blocks.clear();
        self.erased_running_id = None;
        self.active_prompt_has_b = false;
        self.cached_prompt_marks = empty_prompt_marks();
        self.prompt_marks_dirty = false;
        if had_blocks {
            self.prompt_marks_revision = self.prompt_marks_revision.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn blocks(&self) -> &[CommandBlock] {
        &self.blocks
    }

    #[inline]
    pub(crate) fn collapsed_count(&self) -> usize {
        self.collapsed_count
    }

    #[inline]
    pub(crate) fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    #[inline]
    pub(crate) fn cwd_arc(&self) -> Option<Arc<str>> {
        self.cwd.clone()
    }

    pub(crate) fn update_cwd(&mut self, new_cwd: &str) -> bool {
        let trimmed = new_cwd.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.cwd.as_deref() == Some(trimmed) {
            return false;
        }
        self.cwd = Some(Arc::from(trimmed));
        self.cwd_dirty = true;
        true
    }

    pub(crate) fn take_cwd_change(&mut self) -> Option<String> {
        if self.cwd_dirty {
            self.cwd_dirty = false;
            self.cwd.as_deref().map(ToOwned::to_owned)
        } else {
            None
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<(CommandBlockId, Osc133Marker)> {
        if self.pending_events.is_empty() {
            Vec::new()
        } else {
            std::mem::take(&mut self.pending_events)
        }
    }

    /// Handles an OSC 133 A/B/C/D marker at `(cursor_abs_line, cursor_col)`.
    ///
    /// - `extract_cmd` is invoked lazily ONLY on `CommandExecuted` (`C`) to read the entered
    ///   command line from the terminal grid between `(cmd_start_line, cmd_start_col)` and
    ///   `(cursor_abs_line, cursor_col)`.
    /// - `extract_cmd_without_c` is invoked lazily ONLY on `CommandFinished` (`D`) when no
    ///   preceding `C` marker arrived (e.g. Windows PowerShell without a PSReadLine hook or
    ///   remote shells emitting `A -> B -> D` without `C`), returning
    ///   `(command_text, leading_space, cmd_end_abs_line, cmd_line_timestamp_ms)`.
    #[allow(
        clippy::too_many_arguments,
        reason = "handle_marker takes marker metadata, cursor coordinates, chunk timestamp, and two lazy grid extractors"
    )]
    pub(crate) fn handle_marker<F, G>(
        &mut self,
        marker: Osc133Marker,
        cmdline_hint: Option<String>,
        cursor_abs_line: u64,
        cursor_col: u16,
        now_ms: u64,
        extract_cmd: F,
        extract_cmd_without_c: G,
    ) -> Option<CommandBlockId>
    where
        F: FnOnce(u64, u16, u64, u16) -> (String, bool),
        G: FnOnce(u64, u16, u64, u16) -> (String, bool, u64, u64),
    {
        let now = if now_ms != 0 { now_ms } else { now_unix_ms() };

        match marker {
            Osc133Marker::PromptStart => {
                self.erased_running_id = None;

                // Reuse an unexecuted Prompting slot (e.g. blank Enter or Ctrl+C at prompt)
                // while enforcing monotonic block ordering if the cursor moved upward.
                if let Some(mut reused) = self
                    .blocks
                    .pop_if(|b| b.state == CommandBlockState::Prompting)
                {
                    self.truncate_overwritten_tail(cursor_abs_line, cursor_col);
                    let id = reused.id;
                    reused.prompt_start_abs_line = cursor_abs_line;
                    reused.command_start_abs_line = cursor_abs_line;
                    reused.command_start_col = cursor_col;
                    reused.command_text.clear();
                    reused.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                    reused.started_at_unix_ms = now;
                    self.blocks.push(reused);
                    self.active_prompt_has_b = false;
                    self.mark_prompt_marks_dirty();
                    self.pending_events.push((id, marker));
                    return Some(id);
                }

                // Close any dangling previous Running block cleanly (e.g. interrupted command).
                self.close_dangling_running(cursor_abs_line, cursor_col, now);
                self.truncate_overwritten_tail(cursor_abs_line, cursor_col);

                let id = self.alloc_block_id();
                self.blocks.push(CommandBlock {
                    id,
                    prompt_start_abs_line: cursor_abs_line,
                    command_start_abs_line: cursor_abs_line,
                    command_start_col: cursor_col,
                    output_start_abs_line: None,
                    end_abs_line: None,
                    command_text: String::new(),
                    cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                    state: CommandBlockState::Prompting,
                    started_at_unix_ms: now,
                    finished_at_unix_ms: None,
                    duration_ms: None,
                    collapsed: false,
                });
                self.enforce_cap();
                self.active_prompt_has_b = false;
                self.mark_prompt_marks_dirty();
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandStart => {
                self.erased_running_id = None;
                let id = if let Some(mut active) = self
                    .blocks
                    .pop_if(|b| b.state == CommandBlockState::Prompting)
                {
                    if cursor_abs_line < active.prompt_start_abs_line {
                        self.truncate_overwritten_tail(cursor_abs_line, cursor_col);
                        active.prompt_start_abs_line = cursor_abs_line;
                        self.mark_prompt_marks_dirty();
                    }
                    active.command_start_abs_line = cursor_abs_line;
                    active.command_start_col = cursor_col;
                    active.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                    let id = active.id;
                    self.blocks.push(active);
                    id
                } else {
                    // Shell emitted `B` without a preceding `A`: close any dangling Running block.
                    self.close_dangling_running(cursor_abs_line, cursor_col, now);
                    self.truncate_overwritten_tail(cursor_abs_line, cursor_col);
                    let id = self.alloc_block_id();
                    self.blocks.push(CommandBlock {
                        id,
                        prompt_start_abs_line: cursor_abs_line,
                        command_start_abs_line: cursor_abs_line,
                        command_start_col: cursor_col,
                        output_start_abs_line: None,
                        end_abs_line: None,
                        command_text: String::new(),
                        cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                        state: CommandBlockState::Prompting,
                        started_at_unix_ms: now,
                        finished_at_unix_ms: None,
                        duration_ms: None,
                        collapsed: false,
                    });
                    self.enforce_cap();
                    self.mark_prompt_marks_dirty();
                    id
                };
                self.active_prompt_has_b = true;
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandExecuted => {
                self.erased_running_id = None;
                let (id, started_with_space) = if let Some(mut active) = self
                    .blocks
                    .pop_if(|b| b.state == CommandBlockState::Prompting)
                {
                    if cursor_abs_line < active.prompt_start_abs_line {
                        self.truncate_overwritten_tail(cursor_abs_line, 0);
                        active.prompt_start_abs_line = cursor_abs_line;
                        active.command_start_abs_line = cursor_abs_line;
                        active.command_start_col = 0;
                    }
                    let (extracted, grid_leading_space) = extract_cmd(
                        active.command_start_abs_line,
                        active.command_start_col,
                        cursor_abs_line,
                        cursor_col,
                    );
                    let leading_space = if extracted.is_empty() {
                        let space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                        active.command_text = cmdline_hint.map_or_default(|s| s.trim().to_string());
                        space
                    } else {
                        active.command_text = extracted;
                        grid_leading_space
                    };
                    active.output_start_abs_line = Some(if cursor_col > 0 {
                        cursor_abs_line.saturating_add(1)
                    } else {
                        cursor_abs_line
                    });
                    active.state = CommandBlockState::Running;
                    active.started_at_unix_ms = now;
                    let id = active.id;
                    self.blocks.push(active);
                    (id, leading_space)
                } else {
                    // Shell emitted `C` directly without `A`/`B`: close any dangling Running block.
                    self.close_dangling_running(cursor_abs_line, cursor_col, now);
                    self.truncate_overwritten_tail(cursor_abs_line, cursor_col);
                    let leading_space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                    let id = self.alloc_block_id();
                    self.blocks.push(CommandBlock {
                        id,
                        prompt_start_abs_line: cursor_abs_line,
                        command_start_abs_line: cursor_abs_line,
                        command_start_col: 0,
                        output_start_abs_line: Some(cursor_abs_line),
                        end_abs_line: None,
                        command_text: cmdline_hint.map_or_default(|s| s.trim().to_string()),
                        cwd: self.cwd.as_deref().map(ToOwned::to_owned),
                        state: CommandBlockState::Running,
                        started_at_unix_ms: now,
                        finished_at_unix_ms: None,
                        duration_ms: None,
                        collapsed: false,
                    });
                    self.enforce_cap();
                    (id, leading_space)
                };
                if started_with_space {
                    self.leading_space_blocks.push(id);
                }
                self.active_prompt_has_b = false;
                self.mark_prompt_marks_dirty();
                self.pending_events.push((id, marker));
                Some(id)
            }
            Osc133Marker::CommandFinished { exit_code } => {
                // If the Running block's screen rows were erased in place (e.g. ConPTY `cls`
                // via `CSI H + CSI 0 J`), emit its completion event without creating a ghost bar.
                if let Some(erased_id) = self.erased_running_id.take() {
                    self.active_prompt_has_b = false;
                    self.pending_events.push((erased_id, marker));
                    return Some(erased_id);
                }

                // Find the active Running block first (normal `A -> B -> C -> D` flow).
                if let Some(mut running) = self
                    .blocks
                    .pop_if(|b| b.state == CommandBlockState::Running)
                {
                    let prompt_start = running.prompt_start_abs_line;
                    let output_start = running.output_start_abs_line;

                    // If the cursor jumped back to or above the command's prompt row without
                    // scrolling (e.g. in-place screen clear/overwrite without CSI 0 J), drop the
                    // erased block instead of pinning a phantom Finished bar below the cursor.
                    let overwritten_in_place = cursor_abs_line < prompt_start
                        || (cursor_abs_line == prompt_start
                            && cursor_col == 0
                            && output_start.is_some_and(|o| o > prompt_start));
                    if overwritten_in_place {
                        if running.collapsed {
                            self.collapsed_count = self.collapsed_count.saturating_sub(1);
                        }
                        self.active_prompt_has_b = false;
                        self.mark_prompt_marks_dirty();
                        self.prune_leading_space_markers();
                        self.pending_events.push((running.id, marker));
                        return Some(running.id);
                    }

                    finalize_running_block(
                        &mut running,
                        cursor_abs_line,
                        cursor_col,
                        exit_code,
                        now,
                    );
                    let id = running.id;
                    self.blocks.push(running);
                    self.active_prompt_has_b = false;
                    self.mark_prompt_marks_dirty();
                    self.pending_events.push((id, marker));
                    return Some(id);
                }

                // Fallback for shells that omit `OSC 133;C` (`A -> B -> <cmd+output> -> D`, e.g.
                // PowerShell without PSReadLine hook or remote shells whose preexec hook did not
                // fire): finalize the active Prompting block if a command or output occurred.
                let mut prompting = self
                    .blocks
                    .pop_if(|b| b.state == CommandBlockState::Prompting)?;

                let prompt_start = prompting.prompt_start_abs_line;
                let overwritten_in_place = cursor_abs_line < prompt_start
                    || (cursor_abs_line == prompt_start && cursor_col == 0);
                if overwritten_in_place {
                    if prompting.collapsed {
                        self.collapsed_count = self.collapsed_count.saturating_sub(1);
                    }
                    self.active_prompt_has_b = false;
                    self.mark_prompt_marks_dirty();
                    self.prune_leading_space_markers();
                    self.pending_events.push((prompting.id, marker));
                    return Some(prompting.id);
                }

                let (extracted, grid_leading_space, cmd_end_line, cmd_line_ts) =
                    extract_cmd_without_c(
                        prompting.command_start_abs_line,
                        prompting.command_start_col,
                        cursor_abs_line,
                        cursor_col,
                    );
                let leading_space = if extracted.is_empty() {
                    let space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                    prompting.command_text = cmdline_hint.map_or_default(|s| s.trim().to_string());
                    space
                } else {
                    prompting.command_text = extracted;
                    grid_leading_space
                };

                let candidate_out_start = cmd_end_line.saturating_add(1);
                let has_output = cursor_abs_line > candidate_out_start
                    || (cursor_abs_line == candidate_out_start && cursor_col > 0);

                // Ignore stray `D` right after `A`/`B` or blank Enter with neither command nor output.
                if prompting.command_text.is_empty() && !has_output {
                    self.blocks.push(prompting);
                    return None;
                }

                if has_output {
                    prompting.output_start_abs_line = Some(candidate_out_start);
                    let end = finish_end_line(
                        Some(candidate_out_start),
                        prompting.command_start_abs_line,
                        cursor_abs_line,
                        cursor_col,
                    );
                    prompting.end_abs_line = Some(end.max(cmd_end_line));
                } else {
                    prompting.output_start_abs_line = None;
                    prompting.end_abs_line =
                        Some(cmd_end_line.max(prompting.command_start_abs_line));
                }

                if cmd_line_ts > 0 {
                    prompting.started_at_unix_ms = cmd_line_ts.min(now);
                }
                prompting.state = CommandBlockState::Finished { exit_code };
                prompting.finished_at_unix_ms = Some(now);
                prompting.duration_ms = None;

                let id = prompting.id;
                self.blocks.push(prompting);
                if leading_space {
                    self.leading_space_blocks.push(id);
                }
                self.active_prompt_has_b = false;
                self.mark_prompt_marks_dirty();
                self.pending_events.push((id, marker));
                Some(id)
            }
        }
    }

    pub(crate) fn get(&self, id: CommandBlockId) -> Option<&CommandBlock> {
        self.blocks
            .binary_search_by_key(&id.0, |b| b.id.0)
            .ok()
            .map(|idx| &self.blocks[idx])
    }

    /// Returns `true` if `id`'s raw entered command line began with an ASCII space `' '`
    /// (used by Pawsh's command history `ignore_space_prefix` privacy control).
    #[inline]
    pub(crate) fn block_started_with_space(&self, id: CommandBlockId) -> bool {
        self.leading_space_blocks
            .binary_search_by_key(&id.0, |b| b.0)
            .is_ok()
    }

    fn prune_leading_space_markers(&mut self) {
        if let Some(first_id) = self.blocks.first().map(|b| b.id.0) {
            let drop_n = self
                .leading_space_blocks
                .partition_point(|b| b.0 < first_id);
            if drop_n > 0 {
                self.leading_space_blocks.drain(..drop_n);
            }
        } else {
            self.leading_space_blocks.clear();
        }
    }

    pub(crate) fn set_collapsed(&mut self, id: CommandBlockId, collapsed: bool) -> bool {
        let Ok(idx) = self.blocks.binary_search_by_key(&id.0, |b| b.id.0) else {
            return false;
        };
        let block = &mut self.blocks[idx];
        if block.collapsed == collapsed {
            return false;
        }
        block.collapsed = collapsed;
        if collapsed {
            self.collapsed_count += 1;
        } else {
            self.collapsed_count = self.collapsed_count.saturating_sub(1);
        }
        true
    }

    pub(crate) fn toggle_collapsed(&mut self, id: CommandBlockId) -> bool {
        let Ok(idx) = self.blocks.binary_search_by_key(&id.0, |b| b.id.0) else {
            return false;
        };
        let next = !self.blocks[idx].collapsed;
        self.set_collapsed(id, next)
    }

    /// Prunes finished blocks whose lines have completely scrolled out of scrollback history.
    pub(crate) fn prune_evicted(&mut self, oldest_retained_abs_line: u64) {
        if self.blocks.is_empty() {
            return;
        }
        let mut drop_count = 0usize;
        for block in &self.blocks {
            if block.state == CommandBlockState::Running {
                break;
            }
            let block_end = block
                .end_abs_line
                .unwrap_or(block.command_start_abs_line)
                .max(block.prompt_start_abs_line);
            if block_end < oldest_retained_abs_line {
                drop_count += 1;
            } else {
                break;
            }
        }
        if drop_count > 0 {
            for evicted in self.blocks.drain(..drop_count) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Prunes blocks that lived entirely inside cleared scrollback history (`CSI 3 J`).
    pub(crate) fn prune_before(&mut self, min_abs_line: u64) {
        let mut drop_count = 0usize;
        for block in &self.blocks {
            let block_end = block
                .end_abs_line
                .unwrap_or(block.command_start_abs_line)
                .max(block.prompt_start_abs_line);
            if block_end < min_abs_line && block.state != CommandBlockState::Running {
                drop_count += 1;
            } else {
                break;
            }
        }
        if drop_count > 0 {
            for evicted in self.blocks.drain(..drop_count) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Returns `true` if any OSC 133 markers have been observed in this session.
    #[inline]
    pub(crate) fn has_osc133(&self) -> bool {
        !self.blocks.is_empty()
    }

    /// Monotonic revision bumped whenever prompt mark coordinates or statuses change.
    #[inline]
    pub(crate) fn prompt_marks_revision(&self) -> u64 {
        self.prompt_marks_revision
    }

    /// Returns a cached `Arc<[PromptMark]>` of all tracked OSC 133 prompt marks (rebuilt lazily
    /// only when blocks change; O(1) `Arc::clone` on steady-state frames).
    pub(crate) fn prompt_marks_arc(&mut self) -> Arc<[PromptMark]> {
        if self.prompt_marks_dirty {
            self.cached_prompt_marks = self.build_prompt_marks_arc();
            self.prompt_marks_dirty = false;
        }
        Arc::clone(&self.cached_prompt_marks)
    }

    /// Read-only snapshot of prompt marks for `&self` callers (reuses cached `Arc` when clean).
    pub(crate) fn prompt_marks_snapshot(&self) -> Arc<[PromptMark]> {
        if self.prompt_marks_dirty {
            self.build_prompt_marks_arc()
        } else {
            Arc::clone(&self.cached_prompt_marks)
        }
    }

    fn build_prompt_marks_arc(&self) -> Arc<[PromptMark]> {
        if self.blocks.is_empty() {
            return empty_prompt_marks();
        }
        let mut marks: Vec<PromptMark> = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            let status = prompt_mark_status_for(block.state);
            let abs_line = block.prompt_start_abs_line;
            if let Some(last) = marks.last_mut()
                && last.abs_line == abs_line
            {
                last.status = status;
            } else {
                marks.push(PromptMark { abs_line, status });
            }
        }
        Arc::from(marks)
    }

    /// Returns `true` if at least one tracked OSC 133 prompt row lies within retained scrollback
    /// (`prompt_start_abs_line >= oldest_retained`).
    #[inline]
    pub(crate) fn has_retained_prompts(&self, oldest_retained: u64) -> bool {
        self.blocks
            .iter()
            .rev()
            .any(|b| b.prompt_start_abs_line >= oldest_retained)
    }

    /// Locates the nearest previous retained OSC 133 prompt mark strictly above `current_abs_top`.
    pub(crate) fn prev_prompt_target(
        &self,
        current_abs_top: u64,
        oldest_retained: u64,
    ) -> Option<(CommandBlockId, u64)> {
        self.blocks
            .iter()
            .rev()
            .find(|b| {
                b.prompt_start_abs_line >= oldest_retained
                    && b.prompt_start_abs_line < current_abs_top
            })
            .map(|b| (b.id, b.prompt_start_abs_line))
    }

    /// Locates the nearest next retained OSC 133 prompt mark strictly below `current_abs_top`.
    pub(crate) fn next_prompt_target(
        &self,
        current_abs_top: u64,
        oldest_retained: u64,
    ) -> Option<(CommandBlockId, u64)> {
        self.blocks
            .iter()
            .find(|b| {
                b.prompt_start_abs_line >= oldest_retained
                    && b.prompt_start_abs_line > current_abs_top
            })
            .map(|b| (b.id, b.prompt_start_abs_line))
    }

    /// Returns the most recently completed (`Finished`) command block (ignoring spurious blank
    /// `C`/`D` blocks that had neither command text nor any output lines).
    pub(crate) fn last_completed_block(&self) -> Option<&CommandBlock> {
        self.blocks.iter().rev().find(|b| {
            matches!(b.state, CommandBlockState::Finished { .. })
                && (!b.command_text.trim().is_empty() || b.output_start_abs_line.is_some())
        })
    }

    /// Returns the most recently executed (`Running` or `Finished`) command block that has
    /// non-empty command text (from `B..C` or `cmdline` hint).
    pub(crate) fn last_executed_block(&self) -> Option<&CommandBlock> {
        self.blocks.iter().rev().find(|b| {
            !matches!(b.state, CommandBlockState::Prompting) && !b.command_text.trim().is_empty()
        })
    }

    /// Returns `true` if the active `Prompting` block has received an OSC 133 `B` marker.
    #[inline]
    pub(crate) fn active_prompt_has_command_start(&self) -> bool {
        self.active_prompt_has_b
    }

    /// Re-anchors the active `Prompting` block to `new_abs_line_zero` after a primary-screen
    /// `ClearMode::All` (`CSI 2 J` / `Ctrl+L`) scrolled prior rows into scrollback, invalidating
    /// stale OSC 133 `B` cursor coordinates until the next `B` (falling back to heuristic prompt
    /// splitting if the shell redraws without re-emitting `A`/`B`, e.g. PowerShell `Ctrl+L`).
    pub(crate) fn on_clear_all(&mut self, new_abs_line_zero: u64) {
        if let Some(last) = self.blocks.last_mut()
            && last.state == CommandBlockState::Prompting
        {
            last.prompt_start_abs_line = new_abs_line_zero;
            last.command_start_abs_line = new_abs_line_zero;
            last.command_start_col = 0;
            last.command_text.clear();
            self.active_prompt_has_b = false;
            self.mark_prompt_marks_dirty();
        }
    }

    /// Reconciles blocks after an in-place screen erase from `erased_from_abs` downward
    /// (`CSI 0 J` / `ClearMode::Below` or `DECCOLM`), removing erased `Finished`/`Running` blocks
    /// so subsequent `OSC 133;D`/`A` markers never leave phantom bars below the active prompt.
    pub(crate) fn on_clear_below(&mut self, erased_from_abs: u64) {
        if self.blocks.is_empty() {
            return;
        }

        // Preserve an active Prompting block when the line editor clears at or above it:
        // - `erased_from_abs > prompt_start`: completion menu clear below prompt (untouched).
        // - `erased_from_abs == prompt_start`: in-place prompt redraw via `\r\x1b[0J` (untouched).
        // - `erased_from_abs < prompt_start`: viewport-wide clear (e.g. ConPTY Ctrl+L via
        //   `\x1b[1;1H\x1b[0J`), re-anchoring the active Prompting block to `erased_from_abs`.
        let mut preserved_prompting = self
            .blocks
            .pop_if(|b| b.state == CommandBlockState::Prompting)
            .map(|mut active| {
                if erased_from_abs < active.prompt_start_abs_line {
                    active.prompt_start_abs_line = erased_from_abs;
                    active.command_start_abs_line = erased_from_abs;
                    active.command_start_col = 0;
                    active.command_text.clear();
                    self.active_prompt_has_b = false;
                    self.mark_prompt_marks_dirty();
                }
                active
            });

        let mut changed = false;
        while let Some(removed) = self
            .blocks
            .pop_if(|b| b.prompt_start_abs_line >= erased_from_abs)
        {
            if removed.collapsed {
                self.collapsed_count = self.collapsed_count.saturating_sub(1);
            }
            if removed.state == CommandBlockState::Running {
                self.erased_running_id = Some(removed.id);
            }
            changed = true;
        }
        if let Some(last) = self.blocks.last_mut()
            && let Some(end) = last.end_abs_line
            && end >= erased_from_abs
        {
            let clamped = erased_from_abs
                .saturating_sub(1)
                .max(last.prompt_start_abs_line);
            last.end_abs_line = Some(clamped);
            if last.command_start_abs_line > clamped {
                last.command_start_abs_line = clamped;
            }
            if last.output_start_abs_line.is_some_and(|o| o > clamped) {
                last.output_start_abs_line = None;
            }
            changed = true;
        }

        if let Some(active) = preserved_prompting.take() {
            self.blocks.push(active);
        }
        if changed {
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Reconciles blocks after an in-place screen erase covering `[start_abs .. end_abs_excl)`
    /// (`CSI 1 J` / `ClearMode::Above`), pruning blocks wholly erased in place.
    pub(crate) fn on_clear_above(&mut self, start_abs: u64, end_abs_excl: u64) {
        if self.blocks.is_empty() || end_abs_excl <= start_abs {
            return;
        }
        let mut changed = false;
        let mut erased_running = None;
        let mut removed_collapsed = 0usize;

        self.blocks.retain_mut(|block| {
            let b_start = block.prompt_start_abs_line;
            if b_start >= end_abs_excl {
                return true;
            }
            match block.state {
                CommandBlockState::Running => {
                    if b_start >= start_abs {
                        erased_running = Some(block.id);
                        if block.collapsed {
                            removed_collapsed += 1;
                        }
                        changed = true;
                        return false;
                    }
                }
                CommandBlockState::Prompting => {
                    if b_start >= start_abs {
                        // Prompt row itself was completely erased above cursor.
                        changed = true;
                        return false;
                    }
                }
                CommandBlockState::Finished { .. } => {
                    let b_end = block
                        .end_abs_line
                        .unwrap_or(block.command_start_abs_line)
                        .max(b_start);
                    if b_end < start_abs {
                        return true;
                    }
                    if b_start >= start_abs && b_end < end_abs_excl {
                        if block.collapsed {
                            removed_collapsed += 1;
                        }
                        changed = true;
                        return false;
                    }
                    if b_start >= start_abs && b_end >= end_abs_excl {
                        block.prompt_start_abs_line = end_abs_excl;
                        block.command_start_abs_line =
                            block.command_start_abs_line.max(end_abs_excl);
                        if let Some(out) = block.output_start_abs_line {
                            block.output_start_abs_line = Some(out.max(end_abs_excl));
                        }
                        changed = true;
                    }
                }
            }
            true
        });

        if let Some(id) = erased_running {
            self.erased_running_id = Some(id);
        }
        if removed_collapsed > 0 {
            self.collapsed_count = self.collapsed_count.saturating_sub(removed_collapsed);
        }
        if changed {
            if !self
                .blocks
                .last()
                .is_some_and(|b| b.state == CommandBlockState::Prompting)
            {
                self.active_prompt_has_b = false;
            }
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Applies an in-place reflow remapping closure across all tracked blocks, recomputing
    /// `collapsed_count`, prompt marks, and leading-space markers.
    pub(crate) fn remap_after_reflow<F>(&mut self, _new_oldest: u64, f: F)
    where
        F: FnOnce(&mut Vec<CommandBlock>),
    {
        if self.blocks.is_empty() {
            return;
        }
        f(&mut self.blocks);
        self.collapsed_count = self.blocks.iter().filter(|b| b.collapsed).count();
        if !self
            .blocks
            .last()
            .is_some_and(|b| b.state == CommandBlockState::Prompting)
        {
            self.active_prompt_has_b = false;
        }
        self.mark_prompt_marks_dirty();
        self.prune_leading_space_markers();
    }

    /// Closes any dangling `Running` block before anchoring a new marker (`A`, stray `B`, or stray `C`).
    fn close_dangling_running(&mut self, cursor_abs_line: u64, cursor_col: u16, now: u64) {
        let Some(mut running) = self
            .blocks
            .pop_if(|b| b.state == CommandBlockState::Running)
        else {
            return;
        };
        let prompt_start = running.prompt_start_abs_line;
        let output_start = running.output_start_abs_line;
        let overwritten_in_place = cursor_abs_line < prompt_start
            || (cursor_abs_line == prompt_start
                && cursor_col == 0
                && output_start.is_some_and(|o| o > prompt_start));
        if overwritten_in_place {
            if running.collapsed {
                self.collapsed_count = self.collapsed_count.saturating_sub(1);
            }
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
            return;
        }
        finalize_running_block(&mut running, cursor_abs_line, cursor_col, None, now);
        self.blocks.push(running);
    }

    /// Removes or clamps trailing blocks overwritten when the cursor moves upward in place
    /// without scrolling, preserving the strict ascending `prompt_start_abs_line` invariant.
    fn truncate_overwritten_tail(&mut self, cursor_abs_line: u64, cursor_col: u16) {
        let mut changed = false;
        while let Some(removed) = self.blocks.pop_if(|b| {
            b.prompt_start_abs_line > cursor_abs_line
                || (b.prompt_start_abs_line == cursor_abs_line && cursor_col == 0)
        }) {
            if removed.collapsed {
                self.collapsed_count = self.collapsed_count.saturating_sub(1);
            }
            changed = true;
        }
        if let Some(last) = self.blocks.last_mut()
            && let Some(end) = last.end_abs_line
            && (end > cursor_abs_line || (end == cursor_abs_line && cursor_col == 0))
        {
            let new_end = if cursor_col == 0 && cursor_abs_line > last.prompt_start_abs_line {
                cursor_abs_line - 1
            } else {
                cursor_abs_line
            };
            let clamped = new_end.max(last.prompt_start_abs_line);
            last.end_abs_line = Some(clamped);
            if last.command_start_abs_line > clamped {
                last.command_start_abs_line = clamped;
            }
            if last.output_start_abs_line.is_some_and(|o| o > clamped) {
                last.output_start_abs_line = None;
            }
            changed = true;
        }
        if changed {
            self.mark_prompt_marks_dirty();
            self.prune_leading_space_markers();
        }
    }

    /// Returns the currently active `Prompting` block (for exact IntelliSense prompt stripping).
    pub(crate) fn active_prompt_block(&self) -> Option<&CommandBlock> {
        self.blocks
            .last()
            .filter(|b| b.state == CommandBlockState::Prompting)
    }

    #[inline]
    fn alloc_block_id(&mut self) -> CommandBlockId {
        let id = CommandBlockId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn enforce_cap(&mut self) {
        if self.blocks.len() > MAX_COMMAND_BLOCKS {
            let excess = self.blocks.len() - MAX_COMMAND_BLOCKS;
            for evicted in self.blocks.drain(..excess) {
                if evicted.collapsed {
                    self.collapsed_count = self.collapsed_count.saturating_sub(1);
                }
            }
            self.prune_leading_space_markers();
        }
    }
}

#[inline]
const fn prompt_mark_status_for(state: CommandBlockState) -> PromptMarkStatus {
    match state {
        CommandBlockState::Running => PromptMarkStatus::Running,
        CommandBlockState::Finished { exit_code: Some(0) } => PromptMarkStatus::Success,
        CommandBlockState::Finished { exit_code: Some(_) } => PromptMarkStatus::Failed,
        CommandBlockState::Prompting | CommandBlockState::Finished { exit_code: None } => {
            PromptMarkStatus::Neutral
        }
    }
}

#[inline]
fn finalize_running_block(
    block: &mut CommandBlock,
    cursor_abs_line: u64,
    cursor_col: u16,
    exit_code: Option<i32>,
    now: u64,
) {
    if let Some(out_start) = block.output_start_abs_line {
        // Preserve multi-line / soft-wrapped zero-output command rows (`cmd_start..=out_start-1`).
        let min_cmd_end = out_start
            .saturating_sub(1)
            .max(block.command_start_abs_line);
        if cursor_abs_line == out_start && cursor_col == 0 {
            block.output_start_abs_line = None;
            block.end_abs_line = Some(min_cmd_end);
        } else {
            let end = finish_end_line(
                Some(out_start),
                block.command_start_abs_line,
                cursor_abs_line,
                cursor_col,
            );
            if end < out_start {
                block.output_start_abs_line = None;
                block.end_abs_line = Some(
                    min_cmd_end
                        .min(cursor_abs_line)
                        .max(block.command_start_abs_line),
                );
            } else {
                block.end_abs_line = Some(end);
            }
        }
    } else {
        block.end_abs_line = Some(block.command_start_abs_line);
    }

    block.state = CommandBlockState::Finished { exit_code };
    block.finished_at_unix_ms = Some(now);
    block.duration_ms = Some(now.saturating_sub(block.started_at_unix_ms));
}

#[inline]
fn finish_end_line(
    output_start: Option<u64>,
    cmd_start: u64,
    cursor_abs_line: u64,
    cursor_col: u16,
) -> u64 {
    let min_line = output_start.unwrap_or(cmd_start);
    if cursor_col == 0 && cursor_abs_line > min_line {
        cursor_abs_line - 1
    } else {
        cursor_abs_line
    }
}

/// Formats a human-readable duration (`12ms`, `1.4s`, `2m 05s`) for collapsed summary rows.
pub(crate) fn format_duration_compact(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins}m {rem:02}s")
    }
}
