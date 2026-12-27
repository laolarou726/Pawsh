#![no_main]

use libfuzzer_sys::fuzz_target;
use pawsh_core::TerminalSize;
use pawsh_term::TerminalEngine;

const MAX_FUZZ_INPUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // 1. Single-shot VT / OSC / DCS / APC / CSI parse & snapshot synchronization.
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 256);
    engine.process_bytes(data);
    let _ = engine.sync_snapshot();
    let _ = engine.take_pty_writes();
    let _ = engine.take_notifications();
    let _ = engine.take_progress_change();
    let _ = engine.take_clipboard_loads();
    let _ = engine.take_clipboard_store();
    let _ = engine.take_cwd_change();
    let _ = engine.take_block_events();

    // 2. Chunk-boundary stress pass to exercise partial ESC/OSC/DCS/APC/CSI state transitions.
    if !data.is_empty() {
        let step = usize::from(data[0] % 11) + 1;
        let mut chunked = TerminalEngine::new(TerminalSize::new(80, 24), 128);
        for chunk in data.chunks(step) {
            chunked.process_bytes(chunk);
        }
        let _ = chunked.sync_snapshot();
        let _ = chunked.take_pty_writes();
        let _ = chunked.take_notifications();
    }
});
