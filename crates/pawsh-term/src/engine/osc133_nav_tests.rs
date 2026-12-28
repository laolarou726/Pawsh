//! Unit tests for OSC 133 prompt navigation (`prev_prompt` / `next_prompt`),
//! last-command & last-output extraction, output selection (`C..D`), wrapped/multi-line
//! commands, empty output, scrollback pruning/offset math, and prompt mark status caching.

use super::*;
use pawsh_core::{PromptMark, PromptMarkStatus, TerminalSize};

fn feed_osc133_cmd(
    engine: &mut TerminalEngine,
    prompt: &str,
    cmd: &str,
    output_lines: &[&str],
    exit_code: i32,
) {
    engine.process_bytes(b"\x1b]133;A\x07");
    engine.process_bytes(prompt.as_bytes());
    engine.process_bytes(b"\x1b]133;B\x07");
    engine.process_bytes(cmd.as_bytes());
    engine.process_bytes(b"\r\n\x1b]133;C\x07");
    for line in output_lines {
        engine.process_bytes(line.as_bytes());
        engine.process_bytes(b"\r\n");
    }
    engine.process_bytes(format!("\x1b]133;D;{exit_code}\x07").as_bytes());
}

#[test]
fn prev_and_next_prompt_navigation_steps_clamps_and_returns_to_bottom() {
    // 6-row viewport, ample scrollback so multiple prompts sit in history.
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 6), 200);

    // No OSC 133 marks yet -> NoMarks cleanly.
    assert_eq!(engine.jump_to_prev_prompt(), PromptJumpOutcome::NoMarks);
    assert_eq!(engine.jump_to_next_prompt(), PromptJumpOutcome::NoMarks);

    // Feed 3 commands pushing earlier prompts into scrollback history.
    feed_osc133_cmd(&mut engine, "$ ", "cmd1", &["out1a", "out1b", "out1c"], 0);
    feed_osc133_cmd(&mut engine, "$ ", "cmd2", &["out2a", "out2b", "out2c"], 1);
    feed_osc133_cmd(&mut engine, "$ ", "cmd3", &["out3a", "out3b", "out3c"], 0);
    // Final active prompt at bottom.
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 4);
    let p0 = blocks[0].prompt_start_abs_line;
    let p1 = blocks[1].prompt_start_abs_line;
    let p2 = blocks[2].prompt_start_abs_line;
    let p3 = blocks[3].prompt_start_abs_line;
    assert!(p0 < p1 && p1 < p2 && p2 < p3);

    // Starting at live bottom (`display_offset == 0`): next_prompt clamps to AtLastPrompt.
    assert_eq!(engine.display_offset(), 0);
    assert_eq!(
        engine.jump_to_next_prompt(),
        PromptJumpOutcome::AtLastPrompt
    );

    // Step backward through retained prompts above abs_top_line.
    let mut visited = Vec::new();
    loop {
        match engine.jump_to_prev_prompt() {
            PromptJumpOutcome::Jumped { abs_line, .. } => {
                visited.push(abs_line);
                assert_eq!(engine.sync_snapshot().abs_top_line, abs_line);
            }
            PromptJumpOutcome::AtFirstPrompt => break,
            other => panic!("unexpected prev outcome: {other:?}"),
        }
    }
    assert!(
        visited.len() >= 2,
        "expected at least 2 backward prompt jumps, got {visited:?}"
    );
    assert_eq!(*visited.last().unwrap(), p0);
    // Repeated prev_prompt at first prompt stays clamped cleanly.
    assert_eq!(
        engine.jump_to_prev_prompt(),
        PromptJumpOutcome::AtFirstPrompt
    );

    // Now step forward all the way back to live bottom (`display_offset == 0`).
    let mut forward_steps = 0usize;
    while engine.display_offset() > 0 {
        match engine.jump_to_next_prompt() {
            PromptJumpOutcome::Jumped { .. } | PromptJumpOutcome::JumpedToBottom => {
                forward_steps += 1;
            }
            other => panic!("unexpected next outcome while scrolled up: {other:?}"),
        }
        assert!(forward_steps <= 10, "forward navigation failed to converge");
    }
    assert_eq!(engine.display_offset(), 0);
    assert_eq!(
        engine.jump_to_next_prompt(),
        PromptJumpOutcome::AtLastPrompt
    );
}

#[test]
fn next_prompt_jumps_to_bottom_when_last_block_has_long_output_and_no_later_prompt() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 200);
    let long_output: Vec<String> = (0..20).map(|i| format!("row-{i:02}")).collect();
    let refs: Vec<&str> = long_output.iter().map(String::as_str).collect();
    feed_osc133_cmd(&mut engine, "$ ", "seq 20", &refs, 0);

    // Jump up to the single prompt at line 0.
    let first = engine.jump_to_prev_prompt();
    assert!(matches!(
        first,
        PromptJumpOutcome::Jumped { abs_line: 0, .. }
    ));
    assert!(engine.display_offset() > 0);

    // No prompt exists below line 0, so next_prompt jumps straight back to live bottom.
    assert_eq!(
        engine.jump_to_next_prompt(),
        PromptJumpOutcome::JumpedToBottom
    );
    assert_eq!(engine.display_offset(), 0);
}

#[test]
fn last_command_and_output_extraction_handles_wrapped_multiline_and_empty_output() {
    // Narrow 16-col terminal forces soft-wrapping of long command and output lines.
    let mut engine = TerminalEngine::new(TerminalSize::new(16, 8), 200);
    let long_cmd = "echo alpha-beta-gamma-delta";
    let long_out = "alpha-beta-gamma-delta";
    feed_osc133_cmd(&mut engine, "$ ", long_cmd, &[long_out, "second line"], 0);
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");

    let (_, extracted_cmd) = engine
        .last_executed_command()
        .expect("expected last executed command");
    assert_eq!(extracted_cmd, long_cmd);

    let (_, extracted_out) = engine
        .last_completed_output()
        .expect("expected last completed output");
    assert_eq!(extracted_out, format!("{long_out}\nsecond line"));

    // Selecting last output highlights exact C..D span and joins soft-wrapped lines cleanly.
    let sel_outcome = engine.select_last_output();
    assert!(matches!(sel_outcome, SelectOutputOutcome::Selected { .. }));
    assert_eq!(
        engine.selected_text().as_deref(),
        Some(format!("{long_out}\nsecond line").as_str())
    );

    // Multi-line command (hard newline inside B..C).
    engine.process_bytes(
        b"for i in 1 2; do\r\n  echo $i\r\ndone\r\n\x1b]133;C\x071\r\n2\r\n\x1b]133;D;0\x07",
    );
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    let (_, multi_cmd) = engine
        .last_executed_command()
        .expect("expected multi-line command");
    assert_eq!(multi_cmd, "for i in 1 2; do\n  echo $i\ndone");
    let (_, multi_out) = engine
        .last_completed_output()
        .expect("expected multi-line command output");
    assert_eq!(multi_out, "1\n2");

    // Command with ZERO output lines reports empty output cleanly.
    feed_osc133_cmd(&mut engine, "$ ", "true", &[], 0);
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");

    let (_, cmd_true) = engine.last_executed_command().expect("expected true");
    assert_eq!(cmd_true, "true");
    let (empty_id, empty_out) = engine
        .last_completed_output()
        .expect("completed block with empty output");
    assert_eq!(empty_out, "");
    assert_eq!(
        engine.select_last_output(),
        SelectOutputOutcome::EmptyOutput { block_id: empty_id }
    );
}

#[test]
fn select_last_output_auto_expands_collapsed_block_and_ignores_alt_screen() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 8), 100);
    feed_osc133_cmd(&mut engine, "$ ", "ls", &["alpha", "beta", "gamma"], 0);
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");

    let block_id = engine.command_blocks()[0].id;
    assert!(engine.set_block_collapsed(block_id, true));
    assert!(engine.command_blocks()[0].collapsed);

    let outcome = engine.select_last_output();
    assert!(matches!(
        outcome,
        SelectOutputOutcome::Selected { block_id: id, .. } if id == block_id
    ));
    assert!(
        !engine.command_blocks()[0].collapsed,
        "select_last_output must expand a collapsed block so the selection is visible"
    );
    assert_eq!(
        engine.selected_text().as_deref(),
        Some("alpha\nbeta\ngamma")
    );

    // Entering alt screen suppresses prompt nav, output selection, and prompt mark emission.
    engine.process_bytes(b"\x1b[?1049h");
    assert_eq!(engine.jump_to_prev_prompt(), PromptJumpOutcome::NoMarks);
    assert_eq!(engine.jump_to_next_prompt(), PromptJumpOutcome::NoMarks);
    assert_eq!(
        engine.select_last_output(),
        SelectOutputOutcome::NoCompletedCommand
    );
    assert!(engine.sync_snapshot().prompt_marks.is_empty());
    assert!(engine.sample_minimap(64).prompt_marks.is_empty());
}

#[test]
fn scrollback_pruning_evicts_old_prompts_and_updates_prompt_marks_and_minimap_cache() {
    // Tiny 10-line scrollback + 4-row screen = 14 retained rows max.
    let mut engine = TerminalEngine::new(TerminalSize::new(32, 4), 10);

    // Block 0 (ok) + Block 1 (failed) + lots of lines to evict Block 0 from scrollback.
    feed_osc133_cmd(&mut engine, "$ ", "old_cmd", &["old_out"], 0);
    feed_osc133_cmd(&mut engine, "$ ", "fail_cmd", &["boom"], 2);
    let filler: Vec<String> = (0..18).map(|i| format!("fill-{i:02}")).collect();
    let filler_refs: Vec<&str> = filler.iter().map(String::as_str).collect();
    feed_osc133_cmd(&mut engine, "$ ", "recent_cmd", &filler_refs, 0);
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");

    let snap = engine.sync_snapshot();
    let oldest = snap
        .abs_top_line
        .saturating_add(snap.display_offset as u64)
        .saturating_sub(snap.history_size as u64);

    // Every navigated prompt must be >= oldest retained line (never jumps to evicted rows).
    while let PromptJumpOutcome::Jumped { abs_line, .. } = engine.jump_to_prev_prompt() {
        assert!(
            abs_line >= oldest,
            "jumped to evicted line {abs_line} < oldest {oldest}"
        );
    }

    // Verify prompt mark statuses & minimap O(1) mark update when a running command finishes.
    let mut engine2 = TerminalEngine::new(TerminalSize::new(32, 6), 100);
    feed_osc133_cmd(&mut engine2, "$ ", "ok", &["yes"], 0);
    feed_osc133_cmd(&mut engine2, "$ ", "bad", &["no"], 127);
    engine2.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07sleep 1\r\n\x1b]133;C\x07");

    let mm1 = engine2.sample_minimap(64);
    assert_eq!(
        mm1.prompt_marks.as_ref(),
        &[
            PromptMark {
                abs_line: 0,
                status: PromptMarkStatus::Success,
            },
            PromptMark {
                abs_line: 2,
                status: PromptMarkStatus::Failed,
            },
            PromptMark {
                abs_line: 4,
                status: PromptMarkStatus::Running,
            },
        ]
    );

    // Finishing the running command with `D;1` (no grid text written) refreshes minimap prompt_marks
    // while reusing cached minimap bucket Arc in O(1)!
    engine2.process_bytes(b"\x1b]133;D;1\x07");
    let mm2 = engine2.sample_minimap(64);
    assert_eq!(
        mm2.prompt_marks.last().map(|m| m.status),
        Some(PromptMarkStatus::Failed)
    );
}

fn snapshot_row_text(snap: &TerminalSnapshot, row: usize) -> String {
    snap.row_cells(row)
        .iter()
        .filter(|c| !c.flags.contains(pawsh_core::CellFlags::WIDE_CHAR_SPACER))
        .map(|c| c.ch)
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn grid_abs_line_text(engine: &TerminalEngine, abs_line: u64) -> String {
    extract_grid_lines_text(&engine.term, &engine.abs_tracker, abs_line, abs_line)
}

fn assert_blocks_strictly_monotonic(engine: &TerminalEngine) {
    let blocks = engine.command_blocks();
    for pair in blocks.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        assert!(
            a.id.0 < b.id.0,
            "block IDs must be strictly increasing: {a:?} vs {b:?}"
        );
        assert!(
            a.prompt_start_abs_line <= b.prompt_start_abs_line,
            "prompt_start_abs_line out of order: {a:?} vs {b:?}"
        );
        assert!(
            a.state != CommandBlockState::Running,
            "only the final block may be Running: {a:?} followed by {b:?}"
        );
        if let Some(a_end) = a.end_abs_line {
            assert!(
                a_end <= b.prompt_start_abs_line,
                "finished block end ({a_end}) extends past next block start ({}): {a:?} vs {b:?}",
                b.prompt_start_abs_line
            );
        }
    }
    for b in blocks {
        assert!(
            b.prompt_start_abs_line <= b.command_start_abs_line,
            "prompt_start > command_start: {b:?}"
        );
        if let Some(end) = b.end_abs_line {
            assert!(
                end >= b.command_start_abs_line,
                "end < command_start: {b:?}"
            );
            if let Some(out) = b.output_start_abs_line {
                assert!(out <= end, "output_start ({out}) > end ({end}): {b:?}");
            }
        }
    }
}

#[test]
fn conpty_cls_clear_below_never_leaves_phantom_green_block_below_active_prompt() {
    // Reproduces the exact Windows PowerShell / ConPTY screenshot bug:
    // Row 0..1: prior command, Row 2: `cls` -> ConPTY emits `\x1b[1;1H\x1b[0J`,
    // then `OSC 133;D;0`, `133;A`, prompt, `133;B`, followed by a blank Enter to Row 1.
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 200);
    let ps_prompt = "(base) PS C:\\Users\\paullrluo> ";

    feed_osc133_cmd(&mut engine, ps_prompt, "echo hi", &["hi"], 0);

    // Run `cls` on row 2.
    engine.process_bytes(b"\x1b]133;A\x07");
    engine.process_bytes(ps_prompt.as_bytes());
    engine.process_bytes(b"\x1b]133;B\x07cls\r\n\x1b]133;C\x07");
    let cls_id = engine.command_blocks().last().unwrap().id;
    let _ = engine.take_block_events();

    // ConPTY executes `cls` in place: cursor home + CSI 0 J (ClearMode::Below), then D;0 + A + B.
    engine.process_bytes(b"\x1b[1;1H\x1b[0J\x1b]133;D;0\x07\x1b]133;A\x07");
    engine.process_bytes(ps_prompt.as_bytes());
    engine.process_bytes(b"\x1b]133;B\x07");

    // User presses blank Enter -> new prompt on Row 1.
    engine.process_bytes(b"\r\n\x1b]133;A\x07");
    engine.process_bytes(ps_prompt.as_bytes());
    engine.process_bytes(b"\x1b]133;B\x07");

    // Completion event for `cls` was still emitted, yet NO phantom Finished green block exists!
    let events = engine.take_block_events();
    assert!(
        events
            .iter()
            .any(|&(id, m)| id == cls_id
                && m == Osc133Marker::CommandFinished { exit_code: Some(0) }),
        "expected CommandFinished event for erased `cls` block, got {events:?}"
    );
    assert_blocks_strictly_monotonic(&engine);
    assert_eq!(engine.command_blocks().len(), 1);
    assert_eq!(
        engine.command_blocks()[0].state,
        CommandBlockState::Prompting
    );
    assert_eq!(engine.command_blocks()[0].prompt_start_abs_line, 1);

    let snap = engine.sync_snapshot();
    assert_eq!(snap.visible_blocks.len(), 1);
    assert_eq!(snap.visible_blocks[0].start_row, 1);
    assert_eq!(snap.visible_blocks[0].end_row, 1);
    assert_eq!(snap.visible_blocks[0].state, CommandBlockState::Prompting);
    assert!(snapshot_row_text(&snap, 1).contains("PS C:\\Users\\paullrluo>"));
    assert_eq!(snapshot_row_text(&snap, 2), "");

    // Defense-in-depth: even if a TUI clears with `\x1b[1;1H\x1b[K` (without CSI 0 J),
    // jumping cursor above a Running block before `D` drops the stale block cleanly.
    engine.process_bytes(b"overwrite\r\n\x1b]133;C\x07output\r\n\x1b[1;1H\x1b[K\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_blocks_strictly_monotonic(&engine);
    assert_eq!(engine.command_blocks().len(), 1);
    assert_eq!(engine.command_blocks()[0].prompt_start_abs_line, 0);
    assert_eq!(
        engine.command_blocks()[0].state,
        CommandBlockState::Prompting
    );
}

#[test]
fn conpty_cls_with_scrollback_preserves_history_and_clamps_partially_erased_block() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
    // Push block 1 across history + viewport (`abs 0..=4`), `abs_line_zero` becomes 3.
    feed_osc133_cmd(&mut engine, "$ ", "hist", &["h1", "h2", "h3", "h4"], 0);
    // Start `cls` at `abs = 5` (in viewport).
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07cls\r\n\x1b]133;C\x07");
    let abs_zero = engine.abs_tracker.abs_line_zero;
    assert!(abs_zero > 0, "expected scrollback lines above viewport");

    // In-place viewport clear `\x1b[1;1H\x1b[0J` erases `[abs_zero ..)` only.
    engine.process_bytes(b"\x1b[1;1H\x1b[0J\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_blocks_strictly_monotonic(&engine);

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].command_text, "hist");
    assert_eq!(blocks[0].end_abs_line, Some(abs_zero - 1));
    assert_eq!(blocks[1].state, CommandBlockState::Prompting);
    assert_eq!(blocks[1].prompt_start_abs_line, abs_zero);
}

#[test]
fn psreadline_clear_below_autocomplete_and_in_place_redraw_preserve_active_prompt() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 8), 100);
    feed_osc133_cmd(&mut engine, "PS> ", "echo ok", &["ok"], 0);
    engine.process_bytes(b"\x1b]133;A\x07PS> \x1b]133;B\x07get-");

    // 1. Autocomplete menu clear at col > 0 (`CSI 0 J`): active Prompting stays untouched.
    engine.process_bytes(b"\x1b[0Jitem");
    assert_eq!(engine.command_blocks().len(), 2);
    assert_eq!(engine.command_blocks()[1].prompt_start_abs_line, 2);
    assert_eq!(engine.command_blocks()[1].command_start_col, 4);

    // 2. Line editor redraws active prompt in place from col 0 (`\r\x1b[0J`): still untouched.
    engine.process_bytes(b"\r\x1b[0JPS> dir\r\n\x1b]133;C\x07file.txt\r\n\x1b]133;D;0\x07");
    assert_blocks_strictly_monotonic(&engine);
    assert_eq!(engine.command_blocks().len(), 2);
    assert_eq!(engine.command_blocks()[1].prompt_start_abs_line, 2);
    assert_eq!(engine.command_blocks()[1].command_text, "dir");
    assert_eq!(
        engine.extract_block_output(engine.command_blocks()[1].id),
        Some("file.txt".to_string())
    );

    // 3. Viewport-wide Ctrl+L via `\x1b[1;1H\x1b[0J` without re-emitting A/B re-anchors Prompting
    //    to row 0 and strips the heuristic prompt prefix when `C` fires.
    engine.process_bytes(b"\x1b]133;A\x07PS C:\\tmp> \x1b]133;B\x07");
    engine.process_bytes(
        b"\x1b[1;1H\x1b[0JPS C:\\tmp> whoami\r\n\x1b]133;C\x07alice\r\n\x1b]133;D;0\x07",
    );
    assert_blocks_strictly_monotonic(&engine);
    assert_eq!(engine.command_blocks().len(), 1);
    assert_eq!(engine.command_blocks()[0].prompt_start_abs_line, 0);
    assert_eq!(engine.command_blocks()[0].command_text, "whoami");
    assert_eq!(
        engine.extract_block_output(engine.command_blocks()[0].id),
        Some("alice".to_string())
    );
}

#[test]
fn clear_mode_all_ctrl_l_reanchors_prompt_for_bash_zsh_and_powershell() {
    // 1. Bash / Zsh Ctrl+L: CSI 2 J + CSI H + redraw prompt + 133;B (no 133;A).
    let mut bash = TerminalEngine::new(TerminalSize::new(60, 8), 100);
    feed_osc133_cmd(&mut bash, "$ ", "echo a", &["a"], 0);
    feed_osc133_cmd(&mut bash, "$ ", "echo b", &["b"], 0);
    bash.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    // Press Ctrl+L
    bash.process_bytes(b"\x1b[H\x1b[2J$ \x1b]133;B\x07");

    let snap = bash.sync_snapshot();
    assert_eq!(snap.visible_blocks.len(), 1);
    assert_eq!(snap.visible_blocks[0].start_row, 0);
    assert!(!snap.visible_blocks[0].clipped_top);
    assert_eq!(snap.visible_blocks[0].state, CommandBlockState::Prompting);

    bash.process_bytes(b"ls\r\n\x1b]133;C\x07foo\r\n\x1b]133;D;0\x07");
    assert_blocks_strictly_monotonic(&bash);
    let last = bash.command_blocks().last().unwrap();
    assert_eq!(last.command_text, "ls");
    assert_eq!(bash.extract_block_output(last.id), Some("foo".to_string()));
    assert_eq!(bash.sync_snapshot().visible_blocks[0].start_row, 0);
    assert!(!bash.sync_snapshot().visible_blocks[0].clipped_top);

    // 2. PowerShell Ctrl+L: CSI 2 J + CSI H + redraw prompt WITHOUT A or B, then C + D.
    let mut pwsh = TerminalEngine::new(TerminalSize::new(60, 8), 100);
    feed_osc133_cmd(&mut pwsh, "(base) PS C:\\> ", "echo 1", &["1"], 0);
    pwsh.process_bytes(b"\x1b]133;A\x07(base) PS C:\\> \x1b]133;B\x07");
    pwsh.process_bytes(b"\x1b[2J\x1b[H(base) PS C:\\> ");

    let pwsh_snap = pwsh.sync_snapshot();
    assert_eq!(pwsh_snap.visible_blocks.len(), 1);
    assert_eq!(pwsh_snap.visible_blocks[0].start_row, 0);
    assert!(!pwsh_snap.visible_blocks[0].clipped_top);

    pwsh.process_bytes(b"Get-Date\r\n\x1b]133;C\x072026\r\n\x1b]133;D;0\x07");
    assert_blocks_strictly_monotonic(&pwsh);
    let pwsh_last = pwsh.command_blocks().last().unwrap();
    assert_eq!(pwsh_last.command_text, "Get-Date");
    assert_eq!(
        pwsh.extract_block_output(pwsh_last.id),
        Some("2026".to_string())
    );
    let pwsh_snap2 = pwsh.sync_snapshot();
    assert_eq!(pwsh_snap2.visible_blocks.len(), 1);
    assert_eq!(pwsh_snap2.visible_blocks[0].start_row, 0);
    assert_eq!(pwsh_snap2.visible_blocks[0].end_row, 1);
    assert!(!pwsh_snap2.visible_blocks[0].clipped_top);
}

#[test]
fn clear_command_csi_2j_3j_prunes_evicted_blocks_immediately_and_handles_above_and_deccolm() {
    // 1. Linux `clear`: `\x1b[H\x1b[2J\x1b[3J` with huge scrollback cap (10_000) —
    //    `clear`'s own finished block is below `oldest_retained` and must be pruned immediately!
    let mut linux = TerminalEngine::new(TerminalSize::new(40, 6), 10_000);
    feed_osc133_cmd(&mut linux, "$ ", "echo old", &["old"], 0);
    linux.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07clear\r\n\x1b]133;C\x07\x1b[H\x1b[2J\x1b[3J\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_blocks_strictly_monotonic(&linux);
    assert_eq!(linux.command_blocks().len(), 1);
    assert_eq!(
        linux.command_blocks()[0].state,
        CommandBlockState::Prompting
    );
    assert_eq!(linux.sync_snapshot().visible_blocks[0].start_row, 0);

    // 2. macOS/BSD `clear`: `\x1b[3J\x1b[H\x1b[2J` in one chunk — lines scrolled into scrollback
    //    by `2J` AFTER `3J` are still retained in scrollback and must keep their blocks!
    let mut bsd = TerminalEngine::new(TerminalSize::new(40, 4), 10_000);
    feed_osc133_cmd(&mut bsd, "$ ", "hist_evict", &["e1", "e2", "e3", "e4"], 0);
    feed_osc133_cmd(&mut bsd, "$ ", "still_vis", &["sv"], 0);
    bsd.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07clear\r\n\x1b]133;C\x07\x1b[3J\x1b[H\x1b[2J\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07");
    assert_blocks_strictly_monotonic(&bsd);
    let oldest = bsd
        .abs_tracker
        .oldest_retained_abs_line(bsd.term.grid().history_size());
    assert!(
        bsd.command_blocks()
            .iter()
            .any(|b| b.command_text == "still_vis" && b.end_abs_line.unwrap() >= oldest),
        "viewport block pushed into scrollback after CSI 3 J must survive"
    );
    assert!(
        bsd.command_blocks()
            .iter()
            .all(|b| b.end_abs_line.unwrap_or(b.prompt_start_abs_line) >= oldest),
        "no evicted block may remain below oldest={oldest}"
    );

    // 3. `CSI 1 J` (ClearMode::Above) + `DECCOLM` (`\x1b[?3h`) clear erased blocks cleanly.
    let mut misc = TerminalEngine::new(TerminalSize::new(40, 6), 100);
    feed_osc133_cmd(&mut misc, "$ ", "top1", &["t1"], 0);
    feed_osc133_cmd(&mut misc, "$ ", "top2", &["t2"], 0);
    misc.process_bytes(b"\x1b[3;1H\x1b[1J"); // Clears rows 0..2 above cursor on row 2
    assert_blocks_strictly_monotonic(&misc);
    assert!(
        misc.command_blocks()
            .iter()
            .all(|b| b.command_text != "top1"),
        "top1 in rows 0..=1 was erased by CSI 1 J"
    );
    misc.process_bytes(b"\x1b[?3h"); // DECCOLM resets entire viewport in place
    assert_eq!(misc.command_blocks(), []);
}

#[test]
fn dec2026_synchronized_output_records_exact_osc133_positions_while_freezing_snapshot() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 100);
    engine.process_bytes(b"banner line 0\r\nbanner line 1\r\n");
    let baseline = engine.sync_snapshot();
    assert_eq!(snapshot_row_text(&baseline, 0), "banner line 0");
    assert_eq!(snapshot_row_text(&baseline, 1), "banner line 1");
    assert!(baseline.visible_blocks.is_empty());

    // Shell wraps prompt + command + output inside DEC 2026 BSU..ESU (`\x1b[?2026h` .. `\x1b[?2026l`).
    engine.process_bytes(
        b"\x1b[?2026h\x1b]133;A\x07PS> \x1b]133;B\x07echo sync\r\n\x1b]133;C\x07sync-out\r\n\x1b]133;D;0\x07",
    );
    // Mid-frame: sync update is still active and `sync_snapshot()` stays frozen on baseline!
    assert!(engine.is_sync_update_active());
    let mid_snap = engine.sync_snapshot();
    assert!(Arc::ptr_eq(&baseline, &mid_snap));

    // Close sync frame with ESU.
    engine.process_bytes(b"\x1b[?2026l");
    assert!(!engine.is_sync_update_active());
    assert_blocks_strictly_monotonic(&engine);

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].prompt_start_abs_line, 2);
    assert_eq!(blocks[0].command_start_abs_line, 2);
    assert_eq!(blocks[0].command_start_col, 4);
    assert_eq!(blocks[0].command_text, "echo sync");
    assert_eq!(blocks[0].output_start_abs_line, Some(3));
    assert_eq!(blocks[0].end_abs_line, Some(3));
    assert_eq!(
        engine.extract_block_output(blocks[0].id),
        Some("sync-out".to_string())
    );

    let final_snap = engine.sync_snapshot();
    assert_eq!(final_snap.visible_blocks.len(), 1);
    assert_eq!(final_snap.visible_blocks[0].start_row, 2);
    assert_eq!(final_snap.visible_blocks[0].end_row, 3);
    assert_eq!(snapshot_row_text(&final_snap, 2), "PS> echo sync");
    assert_eq!(snapshot_row_text(&final_snap, 3), "sync-out");
}

#[test]
fn horizontal_resize_reflow_remaps_blocks_across_shrink_grow_cjk_and_full_scrollback() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 12), 200);
    let cases = [
        (
            "P0> ",
            "echo alpha-0123456789-abcdefghijklmnopqrstuvwxyz",
            "OUT0-0123456789-abcdefghijklmnopqrstuvwxyz-end0",
            0,
        ),
        (
            "中文P1> ",
            "echo 你好世界你好世界你好世界",
            "结果1-中文宽字符测试内容结束",
            1,
        ),
        (
            "P2> ",
            "echo third-block-command-line-long-text",
            "OUT2-third-output-line",
            0,
        ),
    ];

    for &(prompt, cmd, out, ec) in &cases {
        feed_osc133_cmd(&mut engine, prompt, cmd, &[out], ec);
    }
    engine.process_bytes(b"\x1b]133;A\x07ACTIVE_PROMPT_123456> \x1b]133;B\x07typing");

    let verify_alignment = |eng: &mut TerminalEngine, stage: &str| {
        assert_blocks_strictly_monotonic(eng);
        let blocks: Vec<CommandBlock> = eng.command_blocks().to_vec();
        assert_eq!(blocks.len(), 4, "stage={stage}: expected all 4 blocks");

        for (i, &(prompt, _cmd, out, _ec)) in cases.iter().enumerate() {
            let b = &blocks[i];
            let prompt_row_text = grid_abs_line_text(eng, b.prompt_start_abs_line);
            let marker = prompt.trim_end();
            let prefix_chars: String = marker.chars().take(4).collect();
            assert!(
                prompt_row_text.starts_with(&prefix_chars),
                "stage={stage} block {i}: expected prompt row at abs {} to start with {prefix_chars:?}, got {prompt_row_text:?}",
                b.prompt_start_abs_line
            );
            assert_eq!(
                eng.extract_block_output(b.id).as_deref(),
                Some(out),
                "stage={stage} block {i}: extracted output drifted after reflow"
            );
            // Output end line must cover the full wrapped output line (contains its tail).
            let end_text = grid_abs_line_text(eng, b.end_abs_line.unwrap());
            let tail_char = out.chars().last().unwrap();
            assert!(
                end_text.contains(tail_char),
                "stage={stage} block {i}: end_abs_line {} missing tail {tail_char:?}, got {end_text:?}",
                b.end_abs_line.unwrap()
            );
        }

        // Verify active Prompting block's prompt row AND `command_start_col`!
        let active = &blocks[3];
        assert_eq!(active.state, CommandBlockState::Prompting);
        assert!(
            grid_abs_line_text(eng, active.prompt_start_abs_line).starts_with("ACTIVE_"),
            "stage={stage}: active prompt row drifted: {:?}",
            grid_abs_line_text(eng, active.prompt_start_abs_line)
        );
        let cmd_from_b = extract_grid_range_text(
            &eng.term,
            &eng.abs_tracker,
            active.command_start_abs_line,
            active.command_start_col,
            eng.abs_tracker
                .line_to_abs(eng.term.grid().cursor.point.line),
            usize_to_u16_sat(eng.term.grid().cursor.point.column.0),
            true,
        );
        assert_eq!(
            cmd_from_b, "typing",
            "stage={stage}: command_start_col drifted after reflow (block={active:?})"
        );

        // Verify visible_blocks rows match snapshot row text directly.
        let snap = eng.sync_snapshot();
        for span in snap.visible_blocks.iter() {
            if !span.clipped_top {
                let row_txt = snapshot_row_text(&snap, usize::from(span.start_row));
                assert!(
                    !row_txt.is_empty(),
                    "stage={stage}: visible block span {span:?} points at blank row"
                );
            }
        }
    };

    verify_alignment(&mut engine, "initial-60");
    // Repeated shrinks and grows including odd widths that trigger CJK LEADING_WIDE_CHAR_SPACER!
    for cols in [25, 19, 15, 31, 45, 80, 17, 60] {
        engine.resize(TerminalSize::new(cols, 12));
        verify_alignment(&mut engine, &format!("cols-{cols}"));
    }

    // Shrink columns at FULL scrollback capacity (scrollback_lines = 6) so wrapping evicts top rows!
    let mut capped = TerminalEngine::new(TerminalSize::new(40, 4), 6);
    for i in 0..5 {
        let prompt = format!("B{i}> ");
        let out = format!("LINE{i}-0123456789-ABCDEFGHIJKLMNO");
        feed_osc133_cmd(&mut capped, &prompt, &format!("cmd{i}"), &[&out], 0);
    }
    capped.resize(TerminalSize::new(16, 4));
    assert_blocks_strictly_monotonic(&capped);
    let oldest = capped
        .abs_tracker
        .oldest_retained_abs_line(capped.term.grid().history_size());
    assert_ne!(capped.command_blocks(), []);
    for b in capped.command_blocks() {
        assert!(b.end_abs_line.unwrap() >= oldest);
        if b.prompt_start_abs_line >= oldest {
            let prompt_txt = grid_abs_line_text(&capped, b.prompt_start_abs_line);
            assert!(
                prompt_txt.starts_with('B'),
                "surviving block {b:?} misaligned after capped shrink: got {prompt_txt:?}"
            );
        }
    }
}

#[test]
fn vertical_resize_at_full_scrollback_and_diagonal_resize_keep_exact_block_positions() {
    // Scrollback capacity = 4, initial rows = 6. Fill until history is completely full!
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 6), 4);
    for i in 0..6 {
        feed_osc133_cmd(
            &mut engine,
            &format!("V{i}> "),
            &format!("c{i}"),
            &[&format!("out{i}")],
            0,
        );
    }
    assert_eq!(engine.term.grid().history_size(), 4);

    // Shrink rows 6 -> 3 while scrollback is ALREADY full (`hist_delta == 0`, `required_scrolling > 0`).
    engine.resize(TerminalSize::new(40, 3));
    assert_blocks_strictly_monotonic(&engine);
    let verify_v = |eng: &TerminalEngine, stage: &str| {
        let oldest = eng
            .abs_tracker
            .oldest_retained_abs_line(eng.term.grid().history_size());
        for b in eng.command_blocks() {
            if b.prompt_start_abs_line >= oldest {
                let txt = grid_abs_line_text(eng, b.prompt_start_abs_line);
                let expected = format!("V{}", &b.command_text[1..]);
                assert!(
                    txt.starts_with(&expected),
                    "stage={stage}: expected {expected:?} at abs {}, got {txt:?}",
                    b.prompt_start_abs_line
                );
            }
        }
    };
    verify_v(&engine, "shrink-rows-6-to-3");

    // Grow rows back 3 -> 7 (pulls from history).
    engine.resize(TerminalSize::new(40, 7));
    verify_v(&engine, "grow-rows-3-to-7");

    // Diagonal resize (both cols and rows change simultaneously).
    engine.resize(TerminalSize::new(18, 4));
    verify_v(&engine, "diagonal-40x7-to-18x4");

    engine.resize(TerminalSize::new(50, 8));
    verify_v(&engine, "diagonal-18x4-to-50x8");
}

#[test]
fn resize_inside_alt_screen_remaps_primary_blocks_accurately_on_exit() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 100);
    feed_osc133_cmd(
        &mut engine,
        "A0> ",
        "echo first-long-command-0123456789",
        &["FIRST-OUT-0123456789-abcdefghij"],
        0,
    );
    feed_osc133_cmd(
        &mut engine,
        "A1> ",
        "echo second-long-command-0123456789",
        &["SECOND-OUT-0123456789-klmnopqrst"],
        0,
    );
    engine.process_bytes(b"\x1b]133;A\x07A2> \x1b]133;B\x07vim\r\n\x1b]133;C\x07");

    // Enter alt screen (e.g. `vim`), perform multiple mixed vertical & horizontal resizes.
    engine.process_bytes(b"\x1b[?1049hALT SCREEN CONTENT");
    engine.resize(TerminalSize::new(22, 6));
    engine.resize(TerminalSize::new(35, 8));
    engine.resize(TerminalSize::new(20, 7));

    // Exit alt screen followed immediately by `D;0` and a fresh prompt in the same chunk!
    engine.process_bytes(b"\x1b[?1049l\x1b]133;D;0\x07\x1b]133;A\x07A3> \x1b]133;B\x07");
    assert_blocks_strictly_monotonic(&engine);

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 4);
    for (idx, prefix) in [(0, "A0>"), (1, "A1>"), (2, "A2>"), (3, "A3>")] {
        let txt = grid_abs_line_text(&engine, blocks[idx].prompt_start_abs_line);
        assert!(
            txt.starts_with(prefix),
            "block {idx} after alt-screen resize: expected {prefix:?} at abs {}, got {txt:?}",
            blocks[idx].prompt_start_abs_line
        );
    }
    assert_eq!(
        engine.extract_block_output(blocks[0].id).as_deref(),
        Some("FIRST-OUT-0123456789-abcdefghij")
    );
    assert_eq!(
        engine.extract_block_output(blocks[1].id).as_deref(),
        Some("SECOND-OUT-0123456789-klmnopqrst")
    );
}

#[test]
fn multiline_zero_output_dangling_running_and_decawm_off_invariants() {
    // 1. Multiline / wrapped zero-output command spans all command rows (not truncated to row 1).
    let mut engine = TerminalEngine::new(TerminalSize::new(20, 8), 100);
    engine.process_bytes(
        b"\x1b]133;A\x07$ \x1b]133;B\x07echo one && \\\r\n  true\r\n\x1b]133;C\x07\x1b]133;D;0\x07",
    );
    let b = &engine.command_blocks()[0];
    assert_eq!(b.prompt_start_abs_line, 0);
    assert_eq!(b.command_start_abs_line, 0);
    assert_eq!(b.output_start_abs_line, None);
    assert_eq!(
        b.end_abs_line,
        Some(1),
        "2-row zero-output command must span rows 0..=1"
    );

    // 2. Dangling Running block is closed cleanly by stray B or stray C (no leaked Running block).
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07hang1\r\n\x1b]133;C\x07out1\r\n");
    engine.process_bytes(b"$ \x1b]133;B\x07hang2\r\n\x1b]133;C\x07out2\r\n");
    engine.process_bytes(b"\x1b]133;C\x07out3\r\n\x1b]133;D;0\x07");
    assert_blocks_strictly_monotonic(&engine);
    assert!(
        engine
            .command_blocks()
            .iter()
            .all(|blk| matches!(blk.state, CommandBlockState::Finished { .. })),
        "no dangling Running block may remain: {:?}",
        engine.command_blocks()
    );

    // 3. `DECAWM` off (`\x1b[?7l`) at scroll bottom with full scrollback must NOT bump abs_line_zero.
    let mut nowrap = TerminalEngine::new(TerminalSize::new(10, 3), 2);
    nowrap.process_bytes(b"l0\r\nl1\r\nl2\r\nl3\r\nl4");
    assert_eq!(nowrap.term.grid().history_size(), 2);
    let before_abs_zero = nowrap.abs_tracker.abs_line_zero;
    nowrap.process_bytes(b"\x1b[?7l0123456789ABCDEF");
    assert_eq!(
        nowrap.abs_tracker.abs_line_zero, before_abs_zero,
        "writing past last column with DECAWM off must not advance abs_line_zero"
    );
}

#[test]
fn remote_ssh_bootstrap_prompt_redraw_osc7_and_osc133_activate_command_blocks_cleanly() {
    // Reproduces the exact stream emitted by Pawsh's remote SSH shell integration after
    // `BootstrapEchoFilter` strips the bootstrap command on a Debian root session:
    // 1) MOTD + initial un-integrated `root@localhost:~# ` prompt
    // 2) First `__pawsh_precmd` erases the pre-bootstrap prompt line in-place (`\r\x1b[2K`),
    //    sets OSC 1337 user vars + OSC 7 `/root`, and emits OSC 133;A / prompt / 133;B
    // 3) User runs `cd /opt && ls` (exit 0) and `ll` (exit 127)
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 200);

    engine.process_bytes(
        b"Linux localhost 5.10.0-34-amd64 #1 SMP Debian 5.10.234-1 x86_64\r\n\
          You have new mail.\r\n\
          Last login: Mon Dec 28 20:45:09 2026 from 142.249.36.198\r\n\
          root@localhost:~# ",
    );
    // Before bootstrap completes, no OSC 133 command blocks exist yet.
    assert_eq!(engine.command_blocks(), []);

    // First post-bootstrap precmd replaces the stale prompt in-place (`\r\x1b[2K`) and activates OSC 133.
    engine.process_bytes(
        b"\r\x1b[2K\
          \x1b]1337;SetUserVar=pawsh_shell=YmFzaA==\x07\
          \x1b]1337;SetUserVar=pawsh_user=cm9vdA==\x07\
          \x1b]1337;SetUserVar=pawsh_host=bG9jYWxob3N0\x07\
          \x1b]7;file://localhost/root\x07\
          \x1b]133;A\x07root@localhost:~# \x1b]133;B\x07",
    );
    assert_eq!(engine.cwd(), Some("/root"));
    assert_eq!(engine.command_blocks().len(), 1);
    assert_eq!(
        grid_abs_line_text(&engine, engine.command_blocks()[0].prompt_start_abs_line),
        "root@localhost:~#",
        "in-place CR+EL2 redraw must replace the pre-bootstrap prompt cleanly without duplication"
    );

    // Command 1: `cd /opt` (exit 0, empty output, updates OSC 7 CWD to `/opt`).
    engine.process_bytes(
        b"cd /opt\r\n\
          \x1b]133;C\x07\
          \x1b]133;D;0\x07\
          \x1b]7;file://localhost/opt\x07\
          \x1b]133;A\x07root@localhost:/opt# \x1b]133;B\x07",
    );
    assert_eq!(engine.cwd(), Some("/opt"));

    // Command 2: `ll` -> `-bash: ll: command not found` (exit 127).
    engine.process_bytes(
        b"ll\r\n\
          \x1b]133;C\x07-bash: ll: command not found\r\n\
          \x1b]133;D;127\x07\
          \x1b]7;file://localhost/opt\x07\
          \x1b]133;A\x07root@localhost:/opt# \x1b]133;B\x07",
    );

    assert_blocks_strictly_monotonic(&engine);
    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 3, "expected cd, ll, and active prompt blocks");

    assert_eq!(blocks[0].command_text, "cd /opt");
    assert_eq!(
        blocks[0].state,
        CommandBlockState::Finished { exit_code: Some(0) }
    );
    assert_eq!(blocks[0].cwd.as_deref(), Some("/root"));

    assert_eq!(blocks[1].command_text, "ll");
    assert_eq!(
        blocks[1].state,
        CommandBlockState::Finished {
            exit_code: Some(127)
        }
    );
    assert_eq!(blocks[1].cwd.as_deref(), Some("/opt"));
    assert_eq!(
        engine.extract_block_output(blocks[1].id).as_deref(),
        Some("-bash: ll: command not found")
    );

    assert_eq!(blocks[2].state, CommandBlockState::Prompting);
    assert_eq!(blocks[2].cwd.as_deref(), Some("/opt"));
    assert!(engine.has_osc133());
    let prompt_events = engine.take_block_events();
    assert!(
        prompt_events.iter().any(|(_, m)| *m
            == Osc133Marker::CommandFinished {
                exit_code: Some(127)
            }),
        "OSC 133 events must be emitted for remote SSH command blocks"
    );
}
