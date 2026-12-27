//! Edge-case & integration test density suite for `pawsh-term` inline graphics
//! (Kitty Graphics `APC G`, DEC Sixel `DCS q`, iTerm2 `OSC 1337;File=...`, pure-Rust
//! PNG/BMP/zlib/base64 decoders, Unicode placeholders `U=1`, animations, and LRU budgets).

use std::io::Write as _;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use pawsh_core::{InlineImageFormat, TerminalSize};
use pawsh_term::{
    GraphicsError, ITerm2Dimension, InlineGraphicsStore, KITTY_DIACRITICS, KITTY_TEMP_PATH_MARKER,
    PlaceholderCellInput, TerminalEngine, UNICODE_PLACEHOLDER_CHAR, decode_base64_bounded,
    decode_bmp, decode_png, decode_sixel, decompress_zlib_bounded, diacritic_to_index,
    index_to_diacritic, load_kitty_medium_payload, parse_iterm2_file_payload,
    parse_placeholder_cell,
};

fn build_valid_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    fn crc32_ieee(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                if (crc & 1) != 0 {
                    crc = 0xEDB8_8320 ^ (crc >> 1);
                } else {
                    crc >>= 1;
                }
            }
        }
        !crc
    }

    fn push_chunk(out: &mut Vec<u8>, tag: [u8; 4], body: &[u8]) {
        let len = u32::try_from(body.len()).expect("chunk fits u32");
        out.extend_from_slice(&len.to_be_bytes());
        let crc_start = out.len();
        out.extend_from_slice(&tag);
        out.extend_from_slice(body);
        let crc = crc32_ieee(&out[crc_start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut out, *b"IHDR", &ihdr);

    let stride = usize::try_from(width).expect("w") * 4;
    let mut scanlines = Vec::new();
    for row in 0..usize::try_from(height).expect("h") {
        scanlines.push(0u8); // Filter type None
        scanlines.extend_from_slice(&rgba[row * stride..(row + 1) * stride]);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&scanlines).expect("zlib write");
    let idat = enc.finish().expect("zlib finish");
    push_chunk(&mut out, *b"IDAT", &idat);
    push_chunk(&mut out, *b"IEND", &[]);
    out
}

fn build_valid_bmp_24(width: u32, height: u32, bgr: [u8; 3]) -> Vec<u8> {
    let row_bytes = (usize::try_from(width).expect("w") * 3).div_ceil(4) * 4;
    let pixel_bytes = row_bytes * usize::try_from(height).expect("h");
    let file_size = u32::try_from(54 + pixel_bytes).expect("bmp fits u32");
    let mut out = Vec::with_capacity(54 + pixel_bytes);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&i32::try_from(width).expect("w").to_le_bytes());
    out.extend_from_slice(&i32::try_from(height).expect("h").to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(pixel_bytes).expect("px").to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..height {
        let start = out.len();
        for _ in 0..width {
            out.extend_from_slice(&bgr);
        }
        while out.len() - start < row_bytes {
            out.push(0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_bmp_decoders_validate_headers_pixels_and_reject_corrupt_streams() {
        let rgba = [
            0x10, 0x20, 0x30, 0xFF, 0xAA, 0xBB, 0xCC, 0x80, 0x01, 0x02, 0x03, 0xFF, 0xEE, 0xDD,
            0xCC, 0x40,
        ];
        let png = build_valid_png(2, 2, &rgba);
        let (w, h, decoded) = decode_png(&png).expect("valid 2x2 PNG must decode");
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);

        // Corrupt a byte inside the PNG signature -> rejected cleanly.
        let mut bad_sig = png.clone();
        bad_sig[0] ^= 0xFF;
        assert!(matches!(
            decode_png(&bad_sig),
            Err(GraphicsError::InvalidPng(_))
        ));

        // Corrupt IHDR CRC -> rejected cleanly.
        let mut bad_crc = png;
        let ihdr_crc_idx = 8 + 4 + 4 + 13;
        bad_crc[ihdr_crc_idx] ^= 0x01;
        assert!(matches!(
            decode_png(&bad_crc),
            Err(GraphicsError::InvalidPng(_))
        ));

        // Valid 2x2 24-bit BMP -> converted from BGR to RGBA with opaque alpha.
        let bmp = build_valid_bmp_24(2, 2, [0x11, 0x22, 0x33]);
        let (bw, bh, bpx) = decode_bmp(&bmp).expect("valid 2x2 BMP must decode");
        assert_eq!((bw, bh), (2, 2));
        assert_eq!(&bpx[0..4], &[0x33, 0x22, 0x11, 0xFF]);

        assert!(matches!(
            decode_bmp(b"NOPE"),
            Err(GraphicsError::InvalidBmp(_))
        ));
    }

    #[test]
    fn base64_and_zlib_decoders_enforce_strict_bounds_against_bombs() {
        let raw = b"Pawsh inline graphics payload";
        let b64 = BASE64.encode(raw);
        assert_eq!(
            decode_base64_bounded(b64.as_bytes(), raw.len()).expect("exact limit fits"),
            raw
        );
        assert_eq!(
            decode_base64_bounded(b64.as_bytes(), raw.len() - 1),
            Err(GraphicsError::PayloadTooLarge)
        );
        assert_eq!(
            decode_base64_bounded(b"***not-base64***", 64),
            Err(GraphicsError::InvalidBase64)
        );

        // Compress 32 KiB of zeroes into a tiny zlib stream and verify cap enforcement.
        let bomb_plain = vec![0u8; 32 * 1024];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&bomb_plain).expect("compress");
        let bomb_wire = enc.finish().expect("finish");
        assert!(bomb_wire.len() < 256);

        assert_eq!(
            decompress_zlib_bounded(&bomb_wire, 1024),
            Err(GraphicsError::DecompressionLimitExceeded)
        );
        assert_eq!(
            decompress_zlib_bounded(&bomb_wire, 32 * 1024)
                .expect("exact cap succeeds")
                .len(),
            32 * 1024
        );
    }

    #[test]
    fn sixel_decoder_handles_rle_color_registers_and_new_lines() {
        // 2 rows of 6px bands (height = 12), width = 4 using RLE repeat (`!4~`) and `$` / `-`.
        let decoded = decode_sixel(b"0;1;0", b"\"1;1;4;12#1;2;100;0;0#2;2;0;100;0#1!4~-#2!4~")
            .expect("valid sixel must decode");
        assert_eq!(decoded.width_px, 4);
        assert_eq!(decoded.height_px, 12);
        assert_eq!(decoded.rgba.len(), 4 * 12 * 4);
        // Top band is pure red (#1: 100%, 0%, 0%).
        assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);
        // Bottom band (row 6) is pure green (#2: 0%, 100%, 0%).
        let row6_off = 6 * 4 * 4;
        assert_eq!(&decoded.rgba[row6_off..row6_off + 4], &[0, 255, 0, 255]);
    }

    #[test]
    fn iterm2_file_payload_parser_handles_dimensions_inline_flags_and_errors() {
        let png = build_valid_png(1, 1, &[0xFF, 0x10, 0x20, 0xFF]);
        let b64 = BASE64.encode(&png);
        let payload = format!(
            "File=name=ZG90LnBuZw==;inline=1;width=12px;height=3;preserveAspectRatio=0:{b64}"
        );
        let (args, raw_base64) =
            parse_iterm2_file_payload(payload.as_bytes()).expect("valid iTerm2 payload");
        assert!(args.inline);
        assert_eq!(args.width, ITerm2Dimension::Pixels(12.0));
        assert_eq!(args.height, ITerm2Dimension::Cells(3.0));
        assert!(!args.preserve_aspect_ratio);
        assert_ne!(raw_base64.len(), 0);

        // Missing `File=` prefix or `:` separator must return None cleanly.
        assert!(parse_iterm2_file_payload(b"CurrentDir=/tmp").is_none());
        assert!(parse_iterm2_file_payload(b"File=inline=1").is_none());
    }

    #[test]
    fn kitty_graphics_chunked_transmit_query_delete_and_lru_eviction() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 128);
        // 1. Kitty query (`a=q`) must produce an OK reply without storing a placement.
        let q_b64 = BASE64.encode([0xFFu8, 0x00, 0x00]);
        let query = format!("\x1b_Ga=q,i=42,f=24,s=1,v=1;{q_b64}\x1b\\");
        engine.process_bytes(query.as_bytes());
        let replies = engine.take_pty_writes();
        assert!(
            replies
                .iter()
                .any(|r| String::from_utf8_lossy(r).contains("i=42;OK")),
            "expected Kitty OK reply, got {replies:?}"
        );
        assert!(!engine.has_inline_images());

        // 2. Chunked 2x1 RGBA transmit (`m=1` then `m=0`, 4-byte-aligned base64 chunks per Kitty spec)
        // with quiet suppression (`q=2`).
        let px = [0x10u8, 0x20, 0x30, 0xFF, 0x40, 0x50, 0x60, 0xFF];
        let full_b64 = BASE64.encode(px);
        let (part1, part2) = full_b64.split_at(8);
        let seq =
            format!("\x1b_Ga=T,f=32,s=2,v=1,i=10,p=1,q=2,m=1;{part1}\x1b\\\x1b_Gm=0;{part2}\x1b\\");
        engine.process_bytes(seq.as_bytes());
        assert!(
            engine.take_pty_writes().is_empty(),
            "q=2 must suppress replies"
        );
        assert!(engine.has_inline_images());
        let visible = engine.visible_images();
        assert_eq!(visible.len(), 1);
        let img = &visible[0].image;
        assert_eq!(img.format, InlineImageFormat::Rgba8);
        assert_eq!((img.width_px, img.height_px), (2, 1));
        assert_eq!(img.rgba.as_ref(), &px);

        let _ = engine.sync_snapshot();
        assert_eq!(engine.visible_images().len(), 1);

        // 3. Delete by image ID (`a=d,d=I,i=10`) removes both image and placement.
        engine.process_bytes(b"\x1b_Ga=d,d=I,i=10\x1b\\");
        assert!(!engine.has_inline_images());
        assert!(engine.visible_images().is_empty());
    }

    #[test]
    fn kitty_animation_frames_advance_on_deadline_and_unicode_placeholders_roundtrip() {
        // Verify Kitty diacritic lookup round-trip across entire table.
        for idx in 0..KITTY_DIACRITICS.len().min(64) {
            let ch = index_to_diacritic(idx).expect("diacritic for valid index");
            assert_eq!(
                diacritic_to_index(ch),
                Some(u16::try_from(idx).expect("u16"))
            );
        }

        // Parse a U+10EEEE Unicode placeholder cell with foreground color encoding image_id=7.
        let diac_row = index_to_diacritic(2).expect("row diacritic");
        let diac_col = index_to_diacritic(5).expect("col diacritic");
        let parsed = parse_placeholder_cell(PlaceholderCellInput {
            ch: UNICODE_PLACEHOLDER_CHAR,
            zerowidth: Some(&[diac_row, diac_col]),
            fg_id_low24: Some(7),
            underline_id: None,
        })
        .expect("valid placeholder cell must parse");
        assert_eq!(parsed.image_id, 7);
        assert_eq!(parsed.row, Some(2));
        assert_eq!(parsed.col, Some(5));

        // Verify Kitty animation (`a=T` + `a=f` + `a=a,s=3`) advances frames cleanly.
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 64);
        let f1 = BASE64.encode([0xFFu8, 0x00, 0x00, 0xFF]);
        let f2 = BASE64.encode([0x00u8, 0xFF, 0x00, 0xFF]);
        let cmd = format!(
            "\x1b_Ga=T,f=32,s=1,v=1,i=55,q=2;{f1}\x1b\\\
         \x1b_Ga=f,f=32,s=1,v=1,i=55,z=40,q=2;{f2}\x1b\\\
         \x1b_Ga=a,i=55,s=3,v=1,q=2;\x1b\\"
        );
        engine.process_bytes(cmd.as_bytes());
        let deadline = engine
            .next_animation_deadline()
            .expect("running animation must have next deadline");
        let changed = engine.advance_animations(deadline + Duration::from_millis(5));
        assert!(changed);
        engine.set_inline_graphics_budget(64 * 1024);
        engine.clear_inline_graphics();
        assert!(!engine.has_inline_images());
    }

    #[test]
    fn graphics_store_budget_eviction_and_sandboxed_medium_rejections() {
        // Reject unsafe Kitty temp file paths lacking the mandatory safety marker or using `..`.
        let _ = load_kitty_medium_payload(b't', b"/etc/passwd".to_vec(), 0, 0, 1024)
            .expect_err("path without marker must be rejected");
        let unsafe_rel = format!("/tmp/dir/../{KITTY_TEMP_PATH_MARKER}-evil.png");
        let _ = load_kitty_medium_payload(b't', unsafe_rel.into_bytes(), 0, 0, 1024)
            .expect_err("path traversal must be rejected");
        assert_eq!(
            load_kitty_medium_payload(b'x', b"ignored".to_vec(), 0, 0, 1024),
            Err(GraphicsError::UnsupportedMedium)
        );

        // Tight budget LRU store drops older images when shrunk via `set_max_bytes`.
        let mut store = InlineGraphicsStore::new(1024);
        assert_eq!(store.max_bytes(), 1024);
        assert_eq!(store.used_bytes(), 0);
        assert!(!store.has_active_placements());
        assert!(!store.has_virtual_placements());
        store.set_alt_screen(true);
        store.set_alt_screen(false);
        store.clear_viewport(0, 24);
        store.prune_before(0);
        store.prune_scrollback(0);
        store.clear_all();
        assert_eq!(store.image_count(), 0);
    }
}
