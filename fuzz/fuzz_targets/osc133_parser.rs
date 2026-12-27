#![no_main]

use libfuzzer_sys::fuzz_target;
use pawsh_core::TerminalSize;
use pawsh_term::{MAX_COMMAND_BLOCKS, TerminalEngine};

const MAX_FUZZ_INPUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 256);

    // 1. Raw input feed (exercises arbitrary OSC 133 / OSC 7 / OSC 9 / OSC 99 / OSC 777 / CSI 16t).
    engine.process_bytes(data);

    // 2. Explicitly wrapped semantic prompt, CWD, progress, and notification sequences.
    for prefix in [
        &b"\x1b]133;"[..],
        &b"\x1b]7;"[..],
        &b"\x1b]9;"[..],
        &b"\x1b]99;"[..],
        &b"\x1b]777;"[..],
        &b"\x1b]1337;CurrentDir="[..],
    ] {
        let mut seq = Vec::with_capacity(prefix.len() + data.len() + 2);
        seq.extend_from_slice(prefix);
        seq.extend_from_slice(data);
        seq.extend_from_slice(b"\x1b\\");
        engine.process_bytes(&seq);
    }

    // 3. Enforce strict command-block retention bound & exercise prompt navigation queries.
    assert!(engine.command_blocks().len() <= MAX_COMMAND_BLOCKS);
    let _ = engine.prompt_marks();
    let _ = engine.jump_to_prev_prompt();
    let _ = engine.jump_to_next_prompt();
    let _ = engine.select_last_output();
    let _ = engine.active_prompt_snapshot();
    let _ = engine.active_prompt_input();
    let _ = engine.sync_snapshot();
    let _ = engine.take_notifications();
    let _ = engine.take_progress_change();
    let _ = engine.take_block_events();
    let _ = engine.take_cwd_change();
});
