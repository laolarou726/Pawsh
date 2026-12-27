//! Property-based parser robustness tests (`proptest`) and stable-Rust replay smoke tests
//! for `fuzz/corpus/{vt_osc_dcs_apc,osc133_parser,graphics_decoders,zmodem_trzsz_decoders}`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pawsh_core::TerminalSize;
use pawsh_term::transfer::trzsz::{
    TrzszTag, decode_trzsz_data_chunk, encode_trzsz_data_chunk, encode_trzsz_line,
    escape_trzsz_binary, parse_trzsz_line, unescape_trzsz_binary,
};
use pawsh_term::transfer::zmodem::{
    ZCRCE, ZCRCG, ZCRCQ, ZCRCW, ZmodemEncoding, ZmodemFrame, ZmodemFrameType,
    encode_data_subpacket, format_zfile_metadata, fuzz_decode_zmodem_frame,
    fuzz_decode_zmodem_subpacket, parse_zfile_metadata,
};
use pawsh_term::transfer::{
    TransferDetector, fuzz_decode_trzsz_frame, validate_received_filename,
    validate_received_relative_path,
};
use pawsh_term::{
    MAX_COMMAND_BLOCKS, TerminalEngine, decode_base64_bounded, decode_bmp, decode_png,
    decode_sixel, decompress_zlib_bounded, parse_iterm2_file_payload,
};
use proptest::prelude::*;

fn corpus_files(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus")
        .join(target);
    let entries = std::fs::read_dir(&dir).expect("fuzz corpus dir must exist");
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let bytes = std::fs::read(&path).expect("fuzz corpus seed must be readable");
            files.push((path, bytes));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert_ne!(
        files.len(),
        0,
        "fuzz corpus for '{target}' must contain deterministic seed files"
    );
    files
}

fn replay_vt_seed(data: &[u8]) {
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

    if !data.is_empty() {
        let step = usize::from(data[0] % 11) + 1;
        let mut chunked = TerminalEngine::new(TerminalSize::new(80, 24), 128);
        for chunk in data.chunks(step) {
            chunked.process_bytes(chunk);
        }
        let _ = chunked.sync_snapshot();
    }
}

fn replay_osc133_seed(data: &[u8]) {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 256);
    engine.process_bytes(data);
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
    assert!(engine.command_blocks().len() <= MAX_COMMAND_BLOCKS);
    let _ = engine.prompt_marks();
    let _ = engine.jump_to_prev_prompt();
    let _ = engine.jump_to_next_prompt();
    let _ = engine.select_last_output();
    let _ = engine.active_prompt_snapshot();
    let _ = engine.active_prompt_input();
    let _ = engine.sync_snapshot();
}

fn replay_graphics_seed(data: &[u8]) {
    let _ = decode_png(data);
    let _ = decode_bmp(data);
    let _ = decode_base64_bounded(data, 64 * 1024);
    let _ = decompress_zlib_bounded(data, 64 * 1024);
    let _ = parse_iterm2_file_payload(data);

    let split = data.len().min(16);
    let (params, body) = data.split_at(split);
    let _ = decode_sixel(params, body);
    let _ = decode_sixel(b"", data);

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
}

fn replay_transfer_seed(data: &[u8]) {
    let _ = fuzz_decode_zmodem_frame(data);
    let _ = fuzz_decode_zmodem_subpacket(data, false);
    let _ = fuzz_decode_zmodem_subpacket(data, true);
    let _ = parse_zfile_metadata(data);
    let _ = fuzz_decode_trzsz_frame(data);
    let _ = unescape_trzsz_binary(data, 64 * 1024);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = decode_trzsz_data_chunk(text, false, 64 * 1024);
        let _ = decode_trzsz_data_chunk(text, true, 64 * 1024);
        let _ = validate_received_filename(text);
        let components: Vec<String> = text.split(['/', '\\']).map(ToString::to_string).collect();
        let _ = validate_received_relative_path(&components);
    }
    let now = Instant::now();
    let mut detector = TransferDetector::new();
    let _ = detector.feed(data, now);
    if !data.is_empty() {
        let step = usize::from(data[0] % 7) + 1;
        let mut chunked = TransferDetector::new();
        for chunk in data.chunks(step) {
            let _ = chunked.feed(chunk, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_corpus_smoke_vt_osc_dcs_apc() {
        for (_path, bytes) in corpus_files("vt_osc_dcs_apc") {
            replay_vt_seed(&bytes);
        }
    }

    #[test]
    fn fuzz_corpus_smoke_osc133_parser() {
        for (_path, bytes) in corpus_files("osc133_parser") {
            replay_osc133_seed(&bytes);
        }
    }

    #[test]
    fn fuzz_corpus_smoke_graphics_decoders() {
        for (_path, bytes) in corpus_files("graphics_decoders") {
            replay_graphics_seed(&bytes);
        }
    }

    #[test]
    fn fuzz_corpus_smoke_zmodem_trzsz_decoders() {
        for (_path, bytes) in corpus_files("zmodem_trzsz_decoders") {
            replay_transfer_seed(&bytes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn prop_vt_engine_never_panics_and_chunking_keeps_valid_grid(
            data in proptest::collection::vec(any::<u8>(), 0..2048),
            chunk_size in 1usize..37,
        ) {
            let mut whole = TerminalEngine::new(TerminalSize::new(40, 12), 64);
            whole.process_bytes(&data);
            let snap_whole = whole.sync_snapshot();

            let mut chunked = TerminalEngine::new(TerminalSize::new(40, 12), 64);
            for chunk in data.chunks(chunk_size) {
                chunked.process_bytes(chunk);
            }
            let snap_chunked = chunked.sync_snapshot();

            prop_assert_eq!(snap_whole.rows.len(), 12);
            prop_assert_eq!(snap_chunked.rows.len(), 12);
            prop_assert!(chunked.command_blocks().len() <= MAX_COMMAND_BLOCKS);
        }

        #[test]
        fn prop_osc133_arbitrary_payloads_never_panic_and_enforce_block_cap(
            marker in "[A-Z0-9;:=_-]{0,64}",
            cwd in "[a-zA-Z0-9/_.:%-]{0,96}",
            notif in "[\\PC]{0,128}",
        ) {
            let mut engine = TerminalEngine::new(TerminalSize::new(60, 16), 128);
            let stream = format!(
                "\x1b]7;file://host/{cwd}\x07\x1b]133;{marker}\x07text\r\n\
                 \x1b]9;{notif}\x07\x1b]99;i=p1:d=1;{notif}\x1b\\\x1b]777;notify;t;{notif}\x07"
            );
            for chunk in stream.as_bytes().chunks(5) {
                engine.process_bytes(chunk);
            }
            prop_assert!(engine.command_blocks().len() <= MAX_COMMAND_BLOCKS);
            let _ = engine.prompt_marks();
            let _ = engine.jump_to_prev_prompt();
            let _ = engine.jump_to_next_prompt();
            let _ = engine.select_last_output();
        }

        #[test]
        fn prop_graphics_decoders_never_panic_and_respect_output_caps(
            data in proptest::collection::vec(any::<u8>(), 0..1024),
            params in proptest::collection::vec(any::<u8>(), 0..32),
        ) {
            let _ = decode_png(&data);
            let _ = decode_bmp(&data);
            if let Ok(decoded) = decode_base64_bounded(&data, 2048) {
                prop_assert!(decoded.len() <= 2048);
            }
            if let Ok(decompressed) = decompress_zlib_bounded(&data, 2048) {
                prop_assert!(decompressed.len() <= 2048);
            }
            let _ = parse_iterm2_file_payload(&data);
            let _ = decode_sixel(&params, &data);
        }

        #[test]
        fn prop_zmodem_frame_roundtrip_all_encodings(
            enc_idx in 0u8..3,
            type_idx in 0u8..20,
            params in any::<[u8; 4]>(),
        ) {
            let encoding = match enc_idx {
                0 => ZmodemEncoding::Hex,
                1 => ZmodemEncoding::Bin16,
                _ => ZmodemEncoding::Bin32,
            };
            let frame_type = ZmodemFrameType::from_u8(type_idx).expect("0..20 are valid frame types");
            let frame = ZmodemFrame {
                encoding,
                frame_type,
                params,
            };
            let wire = frame.encode();
            let decoded = fuzz_decode_zmodem_frame(&wire);
            prop_assert_eq!(decoded, Some(frame));
        }

        #[test]
        fn prop_zmodem_subpacket_roundtrip_crc16_and_crc32(
            payload in proptest::collection::vec(any::<u8>(), 0..1024),
            end_idx in 0u8..4,
            use_crc32 in any::<bool>(),
        ) {
            let frame_end = [ZCRCE, ZCRCG, ZCRCQ, ZCRCW][usize::from(end_idx)];
            let wire = encode_data_subpacket(&payload, frame_end, use_crc32);
            let decoded = fuzz_decode_zmodem_subpacket(&wire, use_crc32);
            prop_assert_eq!(decoded, Some((payload, frame_end)));
        }

        #[test]
        fn prop_zmodem_zfile_metadata_roundtrip(
            name in "[a-zA-Z0-9._-]{1,40}",
            size in any::<u64>(),
            mtime in 0u64..10_000_000_000u64,
        ) {
            let wire = format_zfile_metadata(&name, size, mtime, 1, size);
            let parsed = parse_zfile_metadata(&wire).expect("formatted ZFILE metadata must parse");
            prop_assert_eq!(parsed.raw_name, name);
            prop_assert_eq!(parsed.size, Some(size));
            prop_assert_eq!(parsed.mtime, Some(mtime));
        }

        #[test]
        fn prop_trzsz_chunk_and_binary_escape_roundtrip(
            payload in proptest::collection::vec(any::<u8>(), 0..1024),
            compress in any::<bool>(),
        ) {
            let encoded = encode_trzsz_data_chunk(&payload, compress).expect("encode chunk");
            let decoded = decode_trzsz_data_chunk(&encoded, compress, payload.len() + 64)
                .expect("decode chunk");
            prop_assert_eq!(decoded.as_slice(), payload.as_slice());

            let escaped = escape_trzsz_binary(&payload, &[0x03, 0x11, 0x13, 0x18, 0x1B, 0xEE]);
            let unescaped = unescape_trzsz_binary(&escaped, payload.len() + 64).expect("unescape");
            prop_assert_eq!(unescaped, payload);
        }

        #[test]
        fn prop_trzsz_line_roundtrip_and_arbitrary_transfer_inputs_never_panic(
            raw in proptest::collection::vec(any::<u8>(), 0..1024),
            value in "[a-zA-Z0-9+/=._-]{0,64}",
        ) {
            let line = encode_trzsz_line("DATA", &value, "\n");
            let parsed = parse_trzsz_line(&line).expect("encoded trzsz line must parse");
            prop_assert_eq!(parsed.tag, TrzszTag::Data);
            prop_assert_eq!(parsed.value, value);

            replay_transfer_seed(&raw);
        }
    }
}
