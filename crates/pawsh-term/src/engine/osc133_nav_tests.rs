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
