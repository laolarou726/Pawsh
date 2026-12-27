#![no_main]

use libfuzzer_sys::fuzz_target;
use pawsh_core::TerminalSize;
use pawsh_term::{
    TerminalEngine, decode_base64_bounded, decode_bmp, decode_png, decode_sixel,
    decompress_zlib_bounded, parse_iterm2_file_payload,
};

const MAX_FUZZ_INPUT: usize = 64 * 1024;
const MAX_DECODE_OUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // Direct pure-Rust image and wire-codec decoders.
    let _ = decode_png(data);
    let _ = decode_bmp(data);
    let _ = decode_base64_bounded(data, MAX_DECODE_OUT);
    let _ = decompress_zlib_bounded(data, MAX_DECODE_OUT);
    let _ = parse_iterm2_file_payload(data);

    // Split arbitrary input into Sixel DCS params + body.
    let split = data.len().min(16);
    let (params, body) = data.split_at(split);
    let _ = decode_sixel(params, body);
    let _ = decode_sixel(b"", data);

    // End-to-end terminal engine dispatch for Kitty APC, Sixel DCS, and iTerm2 OSC 1337.
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 64);

    let mut kitty = Vec::with_capacity(data.len() + 6);
    kitty.extend_from_slice(b"\x1b_G");
    kitty.extend_from_slice(data);
    kitty.extend_from_slice(b"\x1b\\");
    engine.process_bytes(&kitty);

    let mut sixel = Vec::with_capacity(data.len() + 6);
    sixel.extend_from_slice(b"\x1bPq");
    sixel.extend_from_slice(data);
    sixel.extend_from_slice(b"\x1b\\");
    engine.process_bytes(&sixel);

    let mut iterm = Vec::with_capacity(data.len() + 14);
    iterm.extend_from_slice(b"\x1b]1337;File=");
    iterm.extend_from_slice(data);
    iterm.push(0x07);
    engine.process_bytes(&iterm);

    let _ = engine.sync_snapshot();
    let _ = engine.take_pty_writes();
});
