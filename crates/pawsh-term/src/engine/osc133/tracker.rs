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
    /// `extract_cmd` is invoked lazily ONLY on `CommandExecuted` (`C`) to read the entered
    /// command line from the terminal grid between `(cmd_start_line, cmd_start_col)` and
    /// `(cursor_abs_line, cursor_col)`.
    pub(crate) fn handle_marker<F>(
        &mut self,
        marker: Osc133Marker,
        cmdline_hint: Option<String>,
        cursor_abs_line: u64,
        cursor_col: u16,
        extract_cmd: F,
    ) -> Option<CommandBlockId>
    where
        F: FnOnce(u64, u16, u64, u16) -> (String, bool),
    {
        let now = now_unix_ms();

        match marker {
            Osc133Marker::PromptStart => {
                // Close any dangling previous block cleanly (e.g. interrupted command / Ctrl+C).
                if let Some(last) = self.blocks.last_mut() {
                    match last.state {
                        CommandBlockState::Running => {
                            let end = finish_end_line(
                                last.output_start_abs_line,
                                last.command_start_abs_line,
                                cursor_abs_line,
                                cursor_col,
                            );
                            if end < last.output_start_abs_line.unwrap_or(0) {
                                last.output_start_abs_line = None;
                            }
                            last.end_abs_line = Some(end);
                            last.state = CommandBlockState::Finished { exit_code: None };
                            last.finished_at_unix_ms = Some(now);
                            last.duration_ms = Some(now.saturating_sub(last.started_at_unix_ms));
                        }
                        CommandBlockState::Prompting => {
                            // Unexecuted prompt (e.g. blank Enter or Ctrl+C at prompt): reuse slot.
                            let id = last.id;
                            last.prompt_start_abs_line = cursor_abs_line;
                            last.command_start_abs_line = cursor_abs_line;
                            last.command_start_col = cursor_col;
                            last.command_text.clear();
                            last.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                            last.started_at_unix_ms = now;
                            self.active_prompt_has_b = false;
                            self.mark_prompt_marks_dirty();
                            self.pending_events.push((id, marker));
                            return Some(id);
                        }
                        CommandBlockState::Finished { .. } => {}
                    }
                }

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
                let id = if let Some(last) = self.blocks.last_mut()
                    && last.state == CommandBlockState::Prompting
                {
                    last.command_start_abs_line = cursor_abs_line;
                    last.command_start_col = cursor_col;
                    last.cwd = self.cwd.as_deref().map(ToOwned::to_owned);
                    last.id
                } else {
                    // Shell emitted `B` without a preceding `A`.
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
                let (id, started_with_space) = if let Some(last) = self.blocks.last_mut()
                    && last.state == CommandBlockState::Prompting
                {
                    let (extracted, grid_leading_space) = extract_cmd(
                        last.command_start_abs_line,
                        last.command_start_col,
                        cursor_abs_line,
                        cursor_col,
                    );
                    let leading_space = if extracted.is_empty() {
                        let space = cmdline_hint.as_deref().is_some_and(|s| s.starts_with(' '));
                        last.command_text = cmdline_hint.map_or_default(|s| s.trim().to_string());
                        space
                    } else {
                        last.command_text = extracted;
                        grid_leading_space
                    };
                    last.output_start_abs_line = Some(if cursor_col > 0 {
                        cursor_abs_line.saturating_add(1)
                    } else {
                        cursor_abs_line
                    });
                    last.state = CommandBlockState::Running;
                    last.started_at_unix_ms = now;
                    (last.id, leading_space)
                } else {
                    // Shell emitted `C` directly without `A`/`B`.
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
                // Find the active Running block (ignore stray startup `D` when no command ran).
                let last = self.blocks.last_mut()?;
                if last.state != CommandBlockState::Running {
                    return None;
                }

                let output_start = last.output_start_abs_line;
                if let Some(out_start) = output_start {
                    if cursor_abs_line == out_start && cursor_col == 0 {
                        // Command produced zero output lines.
                        last.output_start_abs_line = None;
                        last.end_abs_line = Some(last.command_start_abs_line);
                    } else {
                        let end = finish_end_line(
                            Some(out_start),
                            last.command_start_abs_line,
                            cursor_abs_line,
                            cursor_col,
                        );
                        if end < out_start {
                            last.output_start_abs_line = None;
                            last.end_abs_line = Some(last.command_start_abs_line);
                        } else {
                            last.end_abs_line = Some(end);
                        }
                    }
                } else {
                    last.end_abs_line = Some(last.command_start_abs_line);
                }

                last.state = CommandBlockState::Finished { exit_code };
                last.finished_at_unix_ms = Some(now);
                last.duration_ms = Some(now.saturating_sub(last.started_at_unix_ms));
                let id = last.id;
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

    /// Invalidates stale OSC 133 `B` cursor coordinates after a primary-screen clear (`Ctrl+L` /
    /// `CSI 2 J`) so prompt detection seamlessly falls back to heuristic extraction until the next `B`.
    #[inline]
    pub(crate) fn invalidate_active_prompt_origin(&mut self) {
        if self.active_prompt_block().is_some() {
            self.active_prompt_has_b = false;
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
