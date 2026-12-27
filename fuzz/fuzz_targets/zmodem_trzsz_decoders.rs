#![no_main]

use std::time::Instant;

use libfuzzer_sys::fuzz_target;
use pawsh_term::transfer::trzsz::{decode_trzsz_data_chunk, unescape_trzsz_binary};
use pawsh_term::transfer::zmodem::parse_zfile_metadata;
use pawsh_term::transfer::{
    TransferDetector, fuzz_decode_trzsz_frame, fuzz_decode_zmodem_frame,
    fuzz_decode_zmodem_subpacket, validate_received_filename, validate_received_relative_path,
};

const MAX_FUZZ_INPUT: usize = 64 * 1024;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // 1. ZMODEM header, CRC-16/CRC-32 subpacket, and ZFILE metadata decoders.
    let _ = fuzz_decode_zmodem_frame(data);
    let _ = fuzz_decode_zmodem_subpacket(data, false);
    let _ = fuzz_decode_zmodem_subpacket(data, true);
    let _ = parse_zfile_metadata(data);

    // 2. trzsz frame, binary escape, and compressed/raw chunk decoders.
    let _ = fuzz_decode_trzsz_frame(data);
    let _ = unescape_trzsz_binary(data, 64 * 1024);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = decode_trzsz_data_chunk(text, false, 64 * 1024);
        let _ = decode_trzsz_data_chunk(text, true, 64 * 1024);
        let _ = validate_received_filename(text);
        let components: Vec<String> = text.split(['/', '\\']).map(ToString::to_string).collect();
        let _ = validate_received_relative_path(&components);
    }

    // 3. Streaming chunk-boundary-safe transfer detector (single-shot + chunked).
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
});
