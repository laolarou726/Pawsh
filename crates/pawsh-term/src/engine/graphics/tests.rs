use super::*;
use std::time::Duration;

fn test_ctx(cursor_abs_line: u64, cursor_col: usize) -> PlacementContext {
    PlacementContext {
        cursor_abs_line,
        cursor_col,
        abs_line_zero: 0,
        screen_cols: 80,
        screen_rows: 24,
        cell_width_px: 8,
        cell_height_px: 16,
        in_alt_screen: false,
    }
}

fn encode_base64_test(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if i + 1 < input.len() {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if i + 2 < input.len() {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
        i += 3;
    }
    out
}

/// Pure-Rust stored-block zlib encoder for deterministic unit testing.
fn encode_zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    out.push(0x78);
    out.push(0x01);
    if data.is_empty() {
        out.push(0x01); // BFINAL=1, BTYPE=00
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(!0u16).to_le_bytes());
    } else {
        let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
        for (idx, chunk) in chunks.iter().enumerate() {
            let is_final = u8::from(idx + 1 == chunks.len());
            out.push(is_final);
            let len = u16::try_from(chunk.len()).expect("chunk len <= 65535");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn append_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).expect("PNG chunk fits in u32");
    out.extend_from_slice(&len.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn build_test_png(
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    palette: Option<&[[u8; 3]]>,
    trns: Option<&[u8]>,
    raw_scanlines: &[u8],
) -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(bit_depth);
    ihdr.push(color_type);
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    append_png_chunk(&mut out, *b"IHDR", &ihdr);
    if let Some(plte) = palette {
        let mut buf = Vec::with_capacity(plte.len() * 3);
        for rgb in plte {
            buf.extend_from_slice(rgb);
        }
        append_png_chunk(&mut out, *b"PLTE", &buf);
    }
    if let Some(t) = trns {
        append_png_chunk(&mut out, *b"tRNS", t);
    }
    let compressed = encode_zlib_stored(raw_scanlines);
    append_png_chunk(&mut out, *b"IDAT", &compressed);
    append_png_chunk(&mut out, *b"IEND", &[]);
    out
}

fn encode_b64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn default_ctx() -> PlacementContext {
    PlacementContext {
        cursor_abs_line: 0,
        cursor_col: 0,
        abs_line_zero: 0,
        screen_cols: 80,
        screen_rows: 24,
        cell_width_px: 8,
        cell_height_px: 16,
        in_alt_screen: false,
    }
}

#[test]
fn png_decoder_handles_rgb_rgba_indexed_plte_trns_and_all_five_filters() {
    // 1) 2x2 RGBA testing filters: row 0 None(0), row 1 Sub(1).
    let raw_rgba = [
        0u8, 10, 20, 30, 255, 40, 50, 60, 128, // row 0: filter=0
        1u8, 5, 10, 15, 255, 10, 20, 30,
        0, // row 1: filter=1 -> px0=(5,10,15,255), px1=(15,30,45,255)
    ];
    let png = build_test_png(2, 2, 8, 6, None, None, &raw_rgba);
    let (w, h, rgba) = decode_png(&png).expect("decode RGBA PNG");
    assert_eq!((w, h), (2, 2));
    assert_eq!(
        rgba,
        vec![
            10, 20, 30, 255, 40, 50, 60, 128, // row 0
            5, 10, 15, 255, 15, 30, 45, 255, // row 1
        ]
    );

    // 2) 2x4 RGB testing filters Up(2), Average(3), and Paeth(4).
    // Target RGB rows:
    //   r0: [100, 50, 20], [120, 60, 30]
    //   r1: [110, 70, 40], [130, 80, 50]  (Up: diff from r0 = [10,20,20], [10,20,20])
    //   r2: [120, 90, 60], [140, 100, 70] (Average)
    //   r3: [125, 95, 65], [145, 105, 75] (Paeth)
    let r0 = [100u8, 50, 20, 120, 60, 30];
    let r1 = [110u8, 70, 40, 130, 80, 50];
    let r2 = [120u8, 90, 60, 140, 100, 70];
    let r3 = [125u8, 95, 65, 145, 105, 75];
    let bpp = 3usize;
    let mut scanlines = Vec::new();
    // row 0: None (0)
    scanlines.push(0);
    scanlines.extend_from_slice(&r0);
    // row 1: Up (2)
    scanlines.push(2);
    for i in 0..6 {
        scanlines.push(r1[i].wrapping_sub(r0[i]));
    }
    // row 2: Average (3)
    scanlines.push(3);
    for i in 0..6 {
        let a = if i >= bpp { r2[i - bpp] } else { 0 };
        let b = r1[i];
        scanlines.push(r2[i].wrapping_sub(u8::midpoint(a, b)));
    }
    // row 3: Paeth (4)
    scanlines.push(4);
    for i in 0..6 {
        let a = if i >= bpp { r3[i - bpp] } else { 0 };
        let b = r2[i];
        let c = if i >= bpp { r2[i - bpp] } else { 0 };
        scanlines.push(r3[i].wrapping_sub(paeth_predictor(a, b, c)));
    }
    let rgb_png = build_test_png(2, 4, 8, 2, None, None, &scanlines);
    let (w, h, out_rgb) = decode_png(&rgb_png).expect("decode RGB PNG with all filters");
    assert_eq!((w, h), (2, 4));
    assert_eq!(&out_rgb[0..8], &[100, 50, 20, 255, 120, 60, 30, 255]);
    assert_eq!(&out_rgb[8..16], &[110, 70, 40, 255, 130, 80, 50, 255]);
    assert_eq!(&out_rgb[16..24], &[120, 90, 60, 255, 140, 100, 70, 255]);
    assert_eq!(&out_rgb[24..32], &[125, 95, 65, 255, 145, 105, 75, 255]);

    // 3) Indexed 4-bit PLTE + tRNS (2x1: idx 0 transparent red, idx 1 semi-transparent green).
    let plte = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
    let trns = [0u8, 128]; // idx 2 defaults to 255
    let idx_scan = [0u8, 0x01, 0x20]; // 3 pixels in 4-bit: 0, 1, 2
    let idx_png = build_test_png(3, 1, 4, 3, Some(&plte), Some(&trns), &idx_scan);
    let (w, h, out_idx) = decode_png(&idx_png).expect("decode indexed PNG");
    assert_eq!((w, h), (3, 1));
    assert_eq!(out_idx, vec![255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 255]);
}

#[test]
fn zlib_fixed_huffman_and_decompression_bomb_rejection() {
    // Real fixed-Huffman zlib payload encoding 1000 zero bytes:
    // We craft a tiny fixed-Huffman DEFLATE block using LZ77 RLE (`0` literal + repeated length 258, dist 1).
    // First check a known fixed-Huffman zlib stream for `"hello hello hello"` (pre-encoded via RFC 1951):
    // Verify bomb rejection via low max_output_bytes on a stored block and on a fixed-Huffman LZ77 repeat stream!
    let big = vec![0x42u8; 4_096];
    let z = encode_zlib_stored(&big);
    assert_eq!(
        decompress_zlib_bounded(&z, 1_024),
        Err(GraphicsError::DecompressionLimitExceeded)
    );
    assert_eq!(decompress_zlib_bounded(&z, 4_096).unwrap(), big);

    // Construct a fixed-Huffman DEFLATE stream that emits 1x 'A' followed by 258-byte LZ77 match (dist 1)
    // repeating 4 times => 1033 bytes compressed into just ~15 bytes!
    let mut bits: Vec<u8> = Vec::new();
    let push_bits_lsb = |out: &mut Vec<u8>, val: u32, count: u8| {
        for b in 0..count {
            out.push(((val >> b) & 1) as u8);
        }
    };
    let push_bits_msb = |out: &mut Vec<u8>, val: u32, count: u8| {
        for b in (0..count).rev() {
            out.push(((val >> b) & 1) as u8);
        }
    };
    push_bits_lsb(&mut bits, 1, 1); // BFINAL = 1
    push_bits_lsb(&mut bits, 1, 2); // BTYPE = 01 (fixed Huffman)
    // Literal 'A' (65): fixed code = 0x30 + 65 = 113 (8 bits MSB)
    push_bits_msb(&mut bits, 48 + 65, 8);
    // Repeat 4x: length 258 = symbol 285 -> fixed code (8 bits MSB): 280..=287 map to 192..=199 -> 285 = 197
    // distance 1 = symbol 0 -> fixed 5-bit code 00000
    for _ in 0..4 {
        push_bits_msb(&mut bits, 197, 8);
        push_bits_msb(&mut bits, 0, 5);
    }
    // End-of-block symbol 256 -> fixed 7-bit code 0000000
    push_bits_msb(&mut bits, 0, 7);

    let mut deflated = vec![0x78u8, 0x9C];
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for (i, &bit) in chunk.iter().enumerate() {
            byte |= bit << i;
        }
        deflated.push(byte);
    }
    let expected_plain = vec![b'A'; 1 + 4 * 258];
    deflated.extend_from_slice(&adler32(&expected_plain).to_be_bytes());

    // Succeeds with adequate cap:
    assert_eq!(
        decompress_zlib_bounded(&deflated, 2048).unwrap(),
        expected_plain
    );
    // Rejects decompression bomb IMMEDIATELY when cap < expanded size:
    assert_eq!(
        decompress_zlib_bounded(&deflated, 512),
        Err(GraphicsError::DecompressionLimitExceeded)
    );

    // PNG decompression bomb: declare 1x1 image (expected raw = 5 bytes) with compressed stream expanding to 1033 bytes.
    let mut bomb_png = PNG_SIGNATURE.to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    append_png_chunk(&mut bomb_png, *b"IHDR", &ihdr);
    append_png_chunk(&mut bomb_png, *b"IDAT", &deflated);
    append_png_chunk(&mut bomb_png, *b"IEND", &[]);
    assert_eq!(
        decode_png(&bomb_png),
        Err(GraphicsError::DecompressionLimitExceeded)
    );
}

#[test]
fn kitty_protocol_handles_transmit_put_chunked_zlib_delete_and_query() {
    let mut store = InlineGraphicsStore::default();
    let ctx = default_ctx();

    // 1) Query (`a=q`) emits OK reply without storing image.
    let q_payload = format!("a=q,i=31,s=1,v=1,f=32;{}", encode_b64(&[255, 0, 0, 255]));
    let q_out = store.handle_kitty_apc(q_payload.as_bytes(), ctx);
    assert!(!q_out.mutated);
    assert_eq!(
        q_out.pty_reply.as_deref(),
        Some(&b"\x1b_Gi=31;OK\x1b\\"[..])
    );
    assert_eq!(store.image_count(), 0);

    // 2) Chunked zlib-compressed RGB (`f=24, o=z, m=1 -> m=0`, `a=T`).
    let rgb = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]; // 2x2 RGB
    let z = encode_zlib_stored(&rgb);
    let b64 = encode_b64(&z);
    let split = b64.len() / 2;
    let c1 = format!("a=T,f=24,o=z,s=2,v=2,i=7,c=4,r=2,m=1;{}", &b64[..split]);
    let c2 = format!("m=0;{}", &b64[split..]);
    let r1 = store.handle_kitty_apc(c1.as_bytes(), ctx);
    assert!(!r1.mutated);
    let r2 = store.handle_kitty_apc(c2.as_bytes(), ctx);
    assert!(r2.mutated);
    assert_eq!(r2.pty_reply.as_deref(), Some(&b"\x1b_Gi=7;OK\x1b\\"[..]));
    assert_eq!(
        r2.cursor_advance,
        Some(CursorAdvance {
            linefeeds: 1,
            target_col: Some(4),
        })
    );

    let vis = store.visible_placements(0, 24);
    assert_eq!(vis.len(), 1);
    assert_eq!(vis[0].image_id, 7);
    assert_eq!(vis[0].cols, 4);
    assert_eq!(vis[0].rows, 2);
    assert_eq!(vis[0].image.rgba.len(), 16);
    assert_eq!(&vis[0].image.rgba[0..4], &[10, 20, 30, 255]);

    // 3) Put (`a=p`) with source crop and z-index < 0, plus quiet mode `q=1` suppresses OK.
    let put_ctx = PlacementContext {
        cursor_abs_line: 5,
        cursor_col: 10,
        ..ctx
    };
    let put_out = store.handle_kitty_apc(b"a=p,i=7,p=99,x=1,y=0,w=1,h=2,z=-5,q=1,C=1", put_ctx);
    assert!(put_out.mutated);
    assert!(put_out.pty_reply.is_none());
    assert!(put_out.cursor_advance.is_none());
    let vis = store.visible_placements(0, 24);
    assert_eq!(vis.len(), 2);
    assert_eq!(vis[0].z_index, -5); // sorted ascending by z_index
    assert_eq!(
        vis[0].source_rect,
        ImageSourceRect {
            x: 1,
            y: 0,
            width: 1,
            height: 2,
        }
    );

    // 4) Delete by z-index (`a=d,d=z,z=-5`).
    let del_z = store.handle_kitty_apc(b"a=d,d=z,z=-5", ctx);
    assert!(del_z.mutated);
    assert_eq!(store.visible_placements(0, 24).len(), 1);

    // 5) Delete all + free data (`a=d,d=A`).
    let del_all = store.handle_kitty_apc(b"a=d,d=A", ctx);
    assert!(del_all.mutated);
    assert_eq!(store.visible_placements(0, 24).len(), 0);
    assert_eq!(store.image_count(), 0);
    assert_eq!(store.used_bytes(), 0);
}

#[test]
fn sixel_decoder_handles_rgb_hls_rle_cr_newline_and_transparency() {
    // Transparent background (`P2=1`), red register #1 via RGB, green #2 via VT340 HLS (240°,50%,100%).
    // Band 0: 3 pixels of bit 0 ('@' = 0x40 -> bit 0 set) in red, CR '$', 2 pixels of bit 1 ('A' -> bit 1) in green,
    // newline '-', 1 pixel of all 6 bits ('~' = 0x7E -> bits 0..6) in red.
    let decoded = decode_sixel(
        b"0;1;0",
        b"\"1;1;4;12#1;2;100;0;0#2;1;240;50;100#1!3@$#2!2A-#1~",
    )
    .expect("decode sixel");
    assert_eq!(decoded.width_px, 4);
    assert_eq!(decoded.height_px, 12);
    // Pixel (0,0) red opaque
    assert_eq!(&decoded.rgba[0..4], &[255, 0, 0, 255]);
    // Pixel (3,0) untouched => transparent (P2=1)
    assert_eq!(&decoded.rgba[12..16], &[0, 0, 0, 0]);
    // Pixel (0,1) green opaque from HLS (240, 50, 100)
    let row1_p0 = 4 * 4;
    assert_eq!(&decoded.rgba[row1_p0..row1_p0 + 4], &[0, 255, 0, 255]);
    // Pixel (0,6) red opaque from second band after '-'
    let row6_p0 = 6 * 4 * 4;
    assert_eq!(&decoded.rgba[row6_p0..row6_p0 + 4], &[255, 0, 0, 255]);
}

#[test]
fn iterm2_osc1337_parses_sizing_and_creates_placement() {
    let raw_png = build_test_png(
        2,
        1,
        8,
        6,
        None,
        None,
        &[0, 255, 128, 0, 255, 0, 128, 255, 255],
    );
    let payload = format!(
        "File=inline=1;width=10;height=4;preserveAspectRatio=0:{}",
        encode_b64(&raw_png)
    );
    let mut store = InlineGraphicsStore::default();
    let out = store.handle_iterm2_osc1337(payload.as_bytes(), default_ctx());
    assert!(out.mutated);
    let vis = store.visible_placements(0, 24);
    assert_eq!(vis.len(), 1);
    assert_eq!(vis[0].cols, 10);
    assert_eq!(vis[0].rows, 4);
    assert!(!vis[0].preserve_aspect_ratio);
    assert_eq!(vis[0].image.format, InlineImageFormat::ITerm2);
    assert_eq!(&vis[0].image.rgba[0..4], &[255, 128, 0, 255]);
}

#[test]
fn bounded_lru_eviction_and_scrollback_clipping_and_pruning() {
    // Budget = 48 bytes -> fits at most three 2x2 RGBA images (16 bytes each).
    let mut store = InlineGraphicsStore::new(48);
    let ctx = default_ctx();
    let px = encode_b64(&[255u8; 16]);

    for id in 1u32..=3 {
        let cmd = format!("a=T,f=32,s=2,v=2,i={id},c=2,r=3,C=1;{px}");
        let out = store.handle_kitty_apc(
            cmd.as_bytes(),
            PlacementContext {
                cursor_abs_line: u64::from(id) * 2,
                ..ctx
            },
        );
        assert!(out.mutated);
    }
    assert_eq!(store.used_bytes(), 48);
    assert_eq!(store.image_count(), 3);

    // Touch image 1 via `a=p` so image 2 becomes LRU!
    let touch = store.handle_kitty_apc(b"a=p,i=1,p=50,c=2,r=2,C=1", ctx);
    assert!(touch.mutated);

    // Insert image 4 (16 bytes) -> must evict image 2 (LRU), keeping 1, 3, 4!
    let cmd4 = format!("a=T,f=32,s=2,v=2,i=4,c=2,r=2,C=1;{px}");
    let out4 = store.handle_kitty_apc(cmd4.as_bytes(), ctx);
    assert!(out4.mutated);
    assert_eq!(store.used_bytes(), 48);
    assert!(store.get_image(1).is_some());
    assert!(store.get_image(2).is_none());
    assert!(store.get_image(3).is_some());
    assert!(store.get_image(4).is_some());

    // Scrollback clipping: placement for image 3 sits at abs_row = 6, rows = 3 (rows 6, 7, 8).
    // Viewport top at abs_top_line = 7 with height = 4 shows rows 7..11 -> top 1 row clipped!
    let vis = store.visible_placements(7, 4);
    assert_eq!(vis.len(), 1);
    assert_eq!(vis[0].image_id, 3);
    assert_eq!(vis[0].viewport_row, -1);
    assert_eq!(vis[0].clip.clipped_top_rows, 1);
    assert_eq!(vis[0].clip.visible_start_row, 0);
    assert_eq!(vis[0].clip.visible_end_row, 2);

    // Pruning beyond history limit (oldest_retained = 9 -> image 3 ending at 9 is pruned).
    store.prune_scrollback(9);
    assert_eq!(store.visible_placements(0, 24).len(), 0);
}

#[test]
fn terminal_engine_end_to_end_kitty_sixel_iterm2_scrollback_and_clears() {
    use crate::TerminalEngine;
    use pawsh_core::{TerminalModeFlags, TerminalSize};

    let mut engine = TerminalEngine::new(TerminalSize::with_cell_px(80, 10, 8, 16), 20);
    assert!(!engine.has_inline_images());
    assert_eq!(engine.visible_placements().len(), 0);
    assert!(
        !engine
            .mode_flags()
            .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
    );

    // 1) Kitty query (`a=q`) split 1 byte at a time produces exact OK response in PTY writes.
    let query = format!(
        "\x1b_Ga=q,i=42,s=1,v=1,f=32;{}\x1b\\",
        encode_b64(&[1, 2, 3, 255])
    );
    for &b in query.as_bytes() {
        engine.process_bytes(&[b]);
    }
    assert_eq!(
        engine.take_pty_writes(),
        vec![b"\x1b_Gi=42;OK\x1b\\".to_vec()]
    );
    assert!(!engine.has_inline_images());

    // 2) Kitty PNG `a=T,f=100` split across arbitrary byte boundaries.
    let png = build_test_png(
        2,
        2,
        8,
        6,
        None,
        None,
        &[0, 9, 8, 7, 255, 6, 5, 4, 255, 0, 1, 2, 3, 255, 4, 5, 6, 255],
    );
    let kitty_png = format!(
        "\x1b_Ga=T,f=100,i=11,c=5,r=3,q=1;{}\x1b\\",
        encode_b64(&png)
    );
    for chunk in kitty_png.as_bytes().chunks(7) {
        engine.process_bytes(chunk);
    }
    assert!(engine.has_inline_images());
    assert!(
        engine
            .mode_flags()
            .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
    );
    let snap = engine.sync_snapshot();
    assert!(snap.mode.contains(TerminalModeFlags::HAS_INLINE_GRAPHICS));
    let vis = engine.visible_placements();
    assert_eq!(vis.len(), 1);
    assert_eq!(vis[0].image_id, 11);
    assert_eq!(vis[0].viewport_row, 0);
    assert_eq!(vis[0].cols, 5);
    assert_eq!(vis[0].rows, 3);
    // Cursor advanced down 2 rows (rows - 1) and right to col 5.
    assert_eq!((snap.cursor.row, snap.cursor.col), (2, 5));

    // 3) Sixel graphic streamed byte-by-byte at row 3.
    engine.process_bytes(b"\r\n");
    let sixel = b"\x1bP0;1;0q\"1;1;16;32#1;2;0;100;0#1!16~-#1!16~\x1b\\";
    for &b in sixel {
        engine.process_bytes(&[b]);
    }
    assert_eq!(engine.visible_placements().len(), 2);

    // 4) iTerm2 OSC 1337;File=inline=1... (BEL terminated) + non-File OSC 1337 ignored cleanly.
    engine.process_bytes(b"\x1b]1337;SetUserVar=foo=YmFy\x07");
    let iterm = format!(
        "\x1b]1337;File=inline=1;width=6;height=2:{}\x07",
        encode_b64(&png)
    );
    engine.process_bytes(iterm.as_bytes());
    assert_eq!(engine.visible_placements().len(), 3);

    // 5) Alt-screen switch hides primary placements and clears alt placements on exit.
    engine.process_bytes(b"\x1b[?1049h");
    assert_eq!(engine.visible_placements().len(), 0);
    let alt_img = format!(
        "\x1b_Ga=T,f=32,s=1,v=1,i=77,c=2,r=2,q=1,C=1;{}\x1b\\",
        encode_b64(&[255, 0, 0, 255])
    );
    engine.process_bytes(alt_img.as_bytes());
    assert_eq!(engine.visible_placements().len(), 1);
    assert_eq!(engine.visible_placements()[0].image_id, 77);
    engine.process_bytes(b"\x1b[?1049l");
    assert_eq!(engine.visible_placements().len(), 3);

    // 6) Scroll primary screen so image 11 partially clips at viewport top, then scrolls into history.
    engine.process_bytes(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
    let after_scroll = engine.visible_placements();
    assert!(
        after_scroll
            .iter()
            .any(|p| p.clip.clipped_top_rows > 0 || p.viewport_row < 0)
            || engine.history_len() > 0
    );
    // Scroll up into history to view image 11 again cleanly.
    engine.scroll_to_top();
    let at_top = engine.visible_placements();
    assert!(at_top.iter().any(|p| p.image_id == 11));
    engine.scroll_to_bottom();

    // 7) Push past scrollback capacity (20 lines) => oldest placements get pruned automatically.
    for _ in 0..40 {
        engine.process_bytes(b"line\r\n");
    }
    assert_eq!(engine.visible_placements().len(), 0);

    // 8) Re-place image & verify CSI 2 J clears visible viewport placements, and RIS resets all.
    engine.process_bytes(kitty_png.as_bytes());
    assert_eq!(engine.visible_placements().len(), 1);
    engine.process_bytes(b"\x1b[2J");
    assert_eq!(engine.visible_placements().len(), 0);
    assert!(engine.inline_image(11).is_some()); // Image still in LRU until RIS reset
    engine.process_bytes(b"\x1bc");
    assert!(engine.inline_image(11).is_none());
    assert_eq!(engine.inline_graphics_bytes(), 0);
}

#[test]
fn png_1bit_grayscale_trns_adam7_and_bmp_24_32_decoders() {
    // 1) 1-bit grayscale 4x1 PNG with tRNS=0 (black transparent, white opaque): bits = 0b1010_0000
    let gray_png = build_test_png(4, 1, 1, 0, None, Some(&[0, 0]), &[0, 0b1010_0000]);
    let (w, h, rgba) = decode_png(&gray_png).expect("decode 1-bit gray PNG");
    assert_eq!((w, h), (4, 1));
    assert_eq!(
        rgba,
        vec![
            255, 255, 255, 255, // bit 1 => white opaque
            0, 0, 0, 0, // bit 0 => transparent per tRNS
            255, 255, 255, 255, // bit 1
            0, 0, 0, 0, // bit 0
        ]
    );

    // 2) Adam7 interlaced 2x2 RGBA PNG:
    // Pass 1 (0,0,8,8): (0,0) = [10,20,30,255]
    // Pass 2 (4,0,8,8): empty
    // Pass 3 (0,4,4,8): empty
    // Pass 4 (2,0,4,4): empty
    // Pass 5 (0,2,2,4): empty
    // Pass 6 (1,0,2,2): (1,0) = [40,50,60,255]
    // Pass 7 (0,1,1,2): (0,1) = [70,80,90,255], (1,1) = [100,110,120,255]
    let adam7_raw = [
        0u8, 10, 20, 30, 255, // pass 1
        0u8, 40, 50, 60, 255, // pass 6
        0u8, 70, 80, 90, 255, 100, 110, 120, 255, // pass 7
    ];
    let mut adam7_png = PNG_SIGNATURE.to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&2u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 1]); // interlace = 1 (Adam7)
    append_png_chunk(&mut adam7_png, *b"IHDR", &ihdr);
    append_png_chunk(&mut adam7_png, *b"IDAT", &encode_zlib_stored(&adam7_raw));
    append_png_chunk(&mut adam7_png, *b"IEND", &[]);
    let (aw, ah, argba) = decode_png(&adam7_png).expect("decode Adam7 PNG");
    assert_eq!((aw, ah), (2, 2));
    assert_eq!(
        argba,
        vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ]
    );

    // 3) 24-bit bottom-up BMP (1x2, stride padded to 4 bytes): bottom row = blue, top row = red.
    let mut bmp = vec![0u8; 54 + 8];
    bmp[0..2].copy_from_slice(b"BM");
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&1i32.to_le_bytes()); // width = 1
    bmp[22..26].copy_from_slice(&2i32.to_le_bytes()); // height = +2 (bottom-up)
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes()); // planes = 1
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes()); // 24-bit BGR
    // Row 0 (bottom, y=1): BGR = (255, 0, 0) + 1 pad byte
    bmp[54..58].copy_from_slice(&[255, 0, 0, 0]);
    // Row 1 (top, y=0): BGR = (0, 0, 255) + 1 pad byte
    bmp[58..62].copy_from_slice(&[0, 0, 255, 0]);
    let (bw, bh, brgba) = decode_bmp(&bmp).expect("decode 24-bit BMP");
    assert_eq!((bw, bh), (1, 2));
    assert_eq!(brgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
}

#[test]
fn kitty_file_and_temp_media_enforce_strict_sandboxing_and_size_caps() {
    let dir = std::env::temp_dir().join(format!("pawsh-kitty-media-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");

    let pixel = [10u8, 20, 30, 255];

    // 1. Valid `t=f` regular file transmission with offset/size.
    let regular_path = dir.join("sample.rgba");
    let mut padded = vec![0xAAu8; 8];
    padded.extend_from_slice(&pixel);
    padded.extend_from_slice(&[0xBBu8; 4]);
    std::fs::write(&regular_path, &padded).expect("write regular file");

    let mut store = InlineGraphicsStore::new(1024 * 1024);
    let path_b64 = encode_base64_test(regular_path.to_string_lossy().as_bytes());
    let apc = format!("a=T,f=32,s=1,v=1,t=f,i=11,O=8,S=4;{path_b64}");
    let out = store.handle_kitty_apc(apc.as_bytes(), test_ctx(0, 0));
    assert!(out.mutated);
    let img = store.get_image(11).expect("stored t=f image");
    assert_eq!(img.rgba.as_ref(), &pixel);
    // `t=f` MUST NOT delete the regular file.
    assert!(regular_path.exists());

    // 2. Reject `..` path traversal.
    let traversal = format!("{}/../etc/passwd", dir.display());
    let err = load_kitty_medium_payload(b'f', traversal.into_bytes(), 0, 0, 1024);
    assert!(matches!(err, Err(GraphicsError::InvalidParameters(_))));

    // 3. Reject forbidden OS path (`/etc/passwd`) and symlink escape on Unix.
    #[cfg(unix)]
    {
        let etc_err = load_kitty_medium_payload(b'f', b"/etc/passwd".to_vec(), 0, 0, 4096);
        assert!(matches!(etc_err, Err(GraphicsError::InvalidParameters(_))));

        let dev_err = load_kitty_medium_payload(b'f', b"/dev/null".to_vec(), 0, 0, 4096);
        assert!(matches!(dev_err, Err(GraphicsError::InvalidParameters(_))));

        let symlink_path = dir.join("tty-graphics-protocol-escape.rgba");
        std::os::unix::fs::symlink("/etc/passwd", &symlink_path).expect("create symlink");
        let sym_err = load_kitty_medium_payload(
            b't',
            symlink_path.to_string_lossy().as_bytes().to_vec(),
            0,
            0,
            4096,
        );
        assert!(matches!(sym_err, Err(GraphicsError::InvalidParameters(_))));
        // Symlink MUST NOT have been unlinked when rejected.
        let _ = symlink_path
            .symlink_metadata()
            .expect("rejected symlink must still exist");
        let _ = std::fs::remove_file(&symlink_path);
    }

    // 4. Size cap enforced BEFORE reading.
    let cap_err = load_kitty_medium_payload(
        b'f',
        regular_path.to_string_lossy().as_bytes().to_vec(),
        0,
        0,
        4,
    );
    assert_eq!(cap_err, Err(GraphicsError::PayloadTooLarge));

    // 5. `t=t` MUST reject temp files missing `tty-graphics-protocol` AND NOT unlink them.
    let no_marker = dir.join("plain-temp-file.rgba");
    std::fs::write(&no_marker, pixel).expect("write no-marker file");
    let nomarker_err = load_kitty_medium_payload(
        b't',
        no_marker.to_string_lossy().as_bytes().to_vec(),
        0,
        0,
        1024,
    );
    assert!(matches!(
        nomarker_err,
        Err(GraphicsError::InvalidParameters(_))
    ));
    assert!(
        no_marker.exists(),
        "t=t must NOT unlink file missing marker"
    );

    // 6. `t=t` MUST reject files outside temp dir even if named with `tty-graphics-protocol` AND NOT unlink them.
    let non_temp = std::env::current_dir().expect("cwd").join(format!(
        "tty-graphics-protocol-non-temp-test-{}.tmp",
        std::process::id()
    ));
    if std::fs::write(&non_temp, pixel).is_ok() {
        let outside_err = load_kitty_medium_payload(
            b't',
            non_temp.to_string_lossy().as_bytes().to_vec(),
            0,
            0,
            1024,
        );
        assert!(matches!(
            outside_err,
            Err(GraphicsError::InvalidParameters(_))
        ));
        assert!(
            non_temp.exists(),
            "t=t must NOT unlink file outside temp dir"
        );
        let _ = std::fs::remove_file(&non_temp);
    }

    // 7. Valid `t=t` inside temp dir containing `tty-graphics-protocol` IS read AND unlinked!
    let valid_tmp = dir.join("tty-graphics-protocol-img.rgba");
    std::fs::write(&valid_tmp, pixel).expect("write valid t=t file");
    let tmp_b64 = encode_base64_test(valid_tmp.to_string_lossy().as_bytes());
    let tmp_apc = format!("a=T,f=32,s=1,v=1,t=t,i=12;{tmp_b64}");
    let tmp_out = store.handle_kitty_apc(tmp_apc.as_bytes(), test_ctx(0, 0));
    assert!(tmp_out.mutated);
    assert_eq!(
        store.get_image(12).expect("t=t image").rgba.as_ref(),
        &pixel
    );
    assert!(
        !valid_tmp.exists(),
        "valid t=t temp file must be unlinked after read"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn kitty_posix_shm_medium_reads_bounded_and_unlinks() {
    use std::ffi::CString;

    let shm_name = format!("/pwsh_g_{}", std::process::id() % 100_000);
    let c_name = CString::new(shm_name.as_str()).expect("valid CString");
    let pixel = [0x11u8, 0x22, 0x33, 0xFF];

    // Create and populate POSIX shared memory object via ftruncate + mmap (portable across macOS & Linux).
    // SAFETY: `c_name` is a valid NUL-terminated POSIX shm name.
    let fd = unsafe {
        libc::shm_open(
            c_name.as_ptr(),
            libc::O_CREAT | libc::O_RDWR | libc::O_TRUNC,
            0o600u32,
        )
    };
    assert!(fd >= 0, "shm_open create failed");
    // SAFETY: `fd` is open and writable.
    let trunc_rc = unsafe { libc::ftruncate(fd, 4) };
    assert_eq!(trunc_rc, 0, "ftruncate failed");
    // SAFETY: `fd` is open with size 4.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    assert_ne!(ptr, libc::MAP_FAILED, "mmap write failed");
    // SAFETY: `ptr` points to 4 writable bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(pixel.as_ptr(), ptr.cast::<u8>(), pixel.len());
        libc::munmap(ptr, 4);
        libc::close(fd);
    }

    let mut store = InlineGraphicsStore::new(1024 * 1024);
    let name_b64 = encode_base64_test(shm_name.as_bytes());
    let apc = format!("a=T,f=32,s=1,v=1,t=s,i=21;{name_b64}");
    let out = store.handle_kitty_apc(apc.as_bytes(), test_ctx(0, 0));
    assert!(out.mutated);
    assert_eq!(
        store.get_image(21).expect("shm image").rgba.as_ref(),
        &pixel
    );

    // Verify `shm_unlink` removed the object so a second open fails.
    let second = load_kitty_medium_payload(b's', shm_name.into_bytes(), 0, 0, 1024);
    assert!(matches!(second, Err(GraphicsError::InvalidParameters(_))));
}

#[test]
fn kitty_unicode_placeholders_parse_diacritics_and_project_clipped_rects() {
    // Verify official 297 diacritic round-trip and strict ordering.
    assert_eq!(KITTY_DIACRITICS.len(), 297);
    assert_eq!(diacritic_to_index('\u{0305}'), Some(0));
    assert_eq!(diacritic_to_index('\u{030D}'), Some(1));
    assert_eq!(index_to_diacritic(296), Some('\u{1D244}'));
    assert_eq!(diacritic_to_index('\u{1D244}'), Some(296));

    // 32-bit image ID split across 24-bit fg RGB + 3rd diacritic MSB.
    let full_id: u32 = (3u32 << 24) | 0x0012_3456;
    let zw = [
        index_to_diacritic(2).expect("row 2"),
        index_to_diacritic(5).expect("col 5"),
        index_to_diacritic(3).expect("msb 3"),
    ];
    let parsed = parse_placeholder_cell(PlaceholderCellInput {
        ch: UNICODE_PLACEHOLDER_CHAR,
        zerowidth: Some(&zw),
        fg_id_low24: Some(0x0012_3456),
        underline_id: Some(7),
    })
    .expect("parse placeholder cell");
    assert_eq!(parsed.image_id, full_id);
    assert_eq!(parsed.placement_id, 7);
    assert_eq!(parsed.row, Some(2));
    assert_eq!(parsed.col, Some(5));

    // End-to-end virtual placement (`U=1`) + tmux-clipped sub-rectangle projection.
    let mut store = InlineGraphicsStore::new(1024 * 1024);
    let rgba = vec![255u8; 40 * 40 * 4]; // 40x40 image
    let b64 = encode_base64_test(&rgba);
    let apc = format!("a=T,U=1,f=32,s=40,v=40,i=42,p=9,c=4,r=4;{b64}");
    let out = store.handle_kitty_apc(apc.as_bytes(), test_ctx(0, 0));
    assert!(out.mutated);
    assert!(out.cursor_advance.is_none(), "U=1 must not move cursor");
    assert!(store.has_virtual_placements());

    // Simulate a tmux split pane displaying only the right half (src_col=2..4, src_row=0..2)
    // at viewport position (row=1..3, col=10..12), using implicit col continuation on col 11!
    let r0_c2 = [
        index_to_diacritic(0).unwrap(),
        index_to_diacritic(2).unwrap(),
    ];
    let r0_only = [index_to_diacritic(0).unwrap()];
    let r1_c2 = [
        index_to_diacritic(1).unwrap(),
        index_to_diacritic(2).unwrap(),
    ];
    let visible = store.visible_placements_with_grid(0, 5, 20, |vp_row, vp_col| {
        match (vp_row, vp_col) {
            (1, 10) => PlaceholderCellInput {
                ch: UNICODE_PLACEHOLDER_CHAR,
                zerowidth: Some(&r0_c2),
                fg_id_low24: Some(42),
                underline_id: Some(9),
            },
            (1, 11) => PlaceholderCellInput {
                ch: UNICODE_PLACEHOLDER_CHAR,
                zerowidth: Some(&r0_only), // implicit col=3 continuation
                fg_id_low24: Some(42),
                underline_id: Some(9),
            },
            (2, 10) => PlaceholderCellInput {
                ch: UNICODE_PLACEHOLDER_CHAR,
                zerowidth: Some(&r1_c2),
                fg_id_low24: Some(42),
                underline_id: Some(9),
            },
            (2, 11) => PlaceholderCellInput {
                ch: UNICODE_PLACEHOLDER_CHAR,
                zerowidth: None, // implicit row=1, col=3 continuation
                fg_id_low24: Some(42),
                underline_id: Some(9),
            },
            _ => PlaceholderCellInput {
                ch: ' ',
                zerowidth: None,
                fg_id_low24: None,
                underline_id: None,
            },
        }
    });
    assert_eq!(visible.len(), 1);
    let v = &visible[0];
    assert_eq!((v.image_id, v.placement_id), (42, 9));
    assert_eq!((v.viewport_row, v.col, v.cols, v.rows), (1, 10, 2, 2));
    // Cropped to right half (x=20..40) and top half (y=0..20) of the 40x40 image!
    assert_eq!(
        v.source_rect,
        ImageSourceRect {
            x: 20,
            y: 0,
            width: 20,
            height: 20
        }
    );
}

#[test]
fn kitty_animation_frames_compose_loop_stop_and_enforce_memory_caps() {
    // Budget allows exactly 3 frames of a 2x2 RGBA image (16 bytes each = 48 bytes),
    // rejecting a 4th frame cleanly.
    let mut store = InlineGraphicsStore::new(48);
    let red_frame: Vec<u8> = [255u8, 0, 0, 255].repeat(4);
    let green_frame: Vec<u8> = [0u8, 255, 0, 255].repeat(4);
    let blue_px: Vec<u8> = vec![0u8, 0, 255, 255];

    // Frame 1 (root image) + placement.
    let f1_apc = format!("a=T,f=32,s=2,v=2,i=7;{}", encode_base64_test(&red_frame));
    let o1 = store.handle_kitty_apc(f1_apc.as_bytes(), test_ctx(0, 0));
    assert!(o1.mutated);
    assert_eq!(store.used_bytes(), 16);
    // Idle / stopped animation MUST produce zero wakeup deadlines.
    assert!(store.next_animation_deadline().is_none());

    // Frame 2 via `a=f` (50ms gap).
    let f2_apc = format!(
        "a=f,f=32,s=2,v=2,i=7,z=50;{}",
        encode_base64_test(&green_frame)
    );
    let o2 = store.handle_kitty_apc(f2_apc.as_bytes(), test_ctx(0, 0));
    assert_eq!(
        o2.pty_reply.as_deref(),
        Some(&b"\x1b_Gi=7,r=2;OK\x1b\\"[..])
    );
    assert_eq!(store.frame_count(7), 2);
    assert_eq!(store.used_bytes(), 32);

    // Frame 3 via `a=f` copying base frame `c=2` and overlaying a 1x1 blue pixel at (1, 1).
    let f3_apc = format!(
        "a=f,f=32,s=1,v=1,x=1,y=1,c=2,X=1,i=7,z=50;{}",
        encode_base64_test(&blue_px)
    );
    let o3 = store.handle_kitty_apc(f3_apc.as_bytes(), test_ctx(0, 0));
    assert_eq!(
        o3.pty_reply.as_deref(),
        Some(&b"\x1b_Gi=7,r=3;OK\x1b\\"[..])
    );
    assert_eq!(store.frame_count(7), 3);
    assert_eq!(store.used_bytes(), 48);

    // Frame 4 MUST be rejected by session budget cap (48 + 16 > 48).
    let f4_apc = format!("a=f,f=32,s=2,v=2,i=7;{}", encode_base64_test(&red_frame));
    let o4 = store.handle_kitty_apc(f4_apc.as_bytes(), test_ctx(0, 0));
    assert!(String::from_utf8_lossy(o4.pty_reply.as_deref().unwrap_or(&[])).contains("EFBIG"));
    assert_eq!(store.frame_count(7), 3);
    assert_eq!(store.used_bytes(), 48);

    // Compose `a=c`: copy top-left 1x1 red pixel from frame 1 (`r=1`) into frame 3 (`c=3`) at (0,0).
    let ac_out = store.handle_kitty_apc(
        b"a=c,i=7,r=1,c=3,w=1,h=1,x=0,y=0,X=0,Y=0,C=1",
        test_ctx(0, 0),
    );
    assert_eq!(
        ac_out.pty_reply.as_deref(),
        Some(&b"\x1b_Gi=7;OK\x1b\\"[..])
    );

    // Start animation with `v=2` (1 finite loop: frame 1 -> 2 -> 3 -> stop).
    let start = store.handle_kitty_apc(b"a=a,i=7,s=3,v=2", test_ctx(0, 0));
    assert_eq!(start.pty_reply.as_deref(), Some(&b"\x1b_Gi=7;OK\x1b\\"[..]));
    assert_eq!(
        store.animation_state(7),
        Some(AnimationPlaybackState::Running)
    );
    let d1 = store
        .next_animation_deadline()
        .expect("running animation deadline");

    // Advance to frame 2 (green).
    assert!(store.advance_animations(d1 + Duration::from_millis(1)));
    assert_eq!(&store.get_image(7).unwrap().rgba[0..4], &[0, 255, 0, 255]);

    // Advance to frame 3 (composed: (0,0)=red from `a=c`, (1,1)=blue from `a=f`).
    let d2 = store
        .next_animation_deadline()
        .expect("frame 2->3 deadline");
    assert!(store.advance_animations(d2 + Duration::from_millis(1)));
    let f3_img = store.get_image(7).unwrap();
    assert_eq!(&f3_img.rgba[0..4], &[255, 0, 0, 255]); // (0,0) composed red
    assert_eq!(&f3_img.rgba[12..16], &[0, 0, 255, 255]); // (1,1) blue

    // Advance past frame 3 -> finite loop completes -> stops with ZERO wakeup deadlines!
    let d3 = store
        .next_animation_deadline()
        .expect("frame 3 finish deadline");
    assert!(!store.advance_animations(d3 + Duration::from_millis(1)));
    assert_eq!(
        store.animation_state(7),
        Some(AnimationPlaybackState::Stopped)
    );
    assert!(
        store.next_animation_deadline().is_none(),
        "stopped animation must yield zero idle wakeups"
    );
}

#[cfg(unix)]
#[test]
fn kitty_posix_shm_rejects_oversized_shm_len_and_offset() {
    use std::ffi::CString;

    // 1. Oversized shm object (> max_bytes + 64 KiB headroom) must be rejected BEFORE mmap
    //    even if a small `S=4` and huge `O=` are supplied.
    let big_name = format!("/pwsh_big_{}", std::process::id());
    let big_c = CString::new(big_name.clone()).unwrap();
    let big_len: libc::off_t = 256 * 1024;
    // SAFETY: Valid test shm creation and sizing.
    let fd = unsafe {
        libc::shm_open(
            big_c.as_ptr(),
            libc::O_CREAT | libc::O_RDWR | libc::O_EXCL,
            0o600,
        )
    };
    assert!(fd >= 0, "shm_open failed for oversized shm test");
    // SAFETY: Valid open shm fd.
    let trunc_rc = unsafe { libc::ftruncate(fd, big_len) };
    // SAFETY: Closing our writer fd before invoking reader.
    let _ = unsafe { libc::close(fd) };
    assert_eq!(trunc_rc, 0, "ftruncate failed");

    // Cap max_bytes to 1024 -> max_shm_len = 1024 + 65536 < 262144 -> MUST fail with PayloadTooLarge
    // AND unlink the shm object cleanly.
    let err = load_kitty_medium_payload(b's', big_name.into_bytes(), 4, 200_000, 1024);
    assert_eq!(err, Err(GraphicsError::PayloadTooLarge));
    // Verify shm was unlinked (subsequent open must fail).
    // SAFETY: Read-only probe on unlinked shm name.
    let reopen = unsafe { libc::shm_open(big_c.as_ptr(), libc::O_RDONLY, 0) };
    assert!(reopen < 0, "rejected oversized shm object must be unlinked");

    // 2. Offset exceeding shm length must be rejected cleanly and unlinked.
    let small_name = format!("/pwsh_off_{}", std::process::id());
    let small_c = CString::new(small_name.clone()).unwrap();
    // SAFETY: Valid test shm creation.
    let fd2 = unsafe {
        libc::shm_open(
            small_c.as_ptr(),
            libc::O_CREAT | libc::O_RDWR | libc::O_EXCL,
            0o600,
        )
    };
    assert!(fd2 >= 0);
    // SAFETY: Valid open shm fd.
    assert_eq!(unsafe { libc::ftruncate(fd2, 4096) }, 0);
    // SAFETY: Closing writer fd.
    let _ = unsafe { libc::close(fd2) };

    let off_err =
        load_kitty_medium_payload(b's', small_name.into_bytes(), 4, 1_000_000, 1024 * 1024);
    assert!(matches!(off_err, Err(GraphicsError::InvalidParameters(_))));
    // SAFETY: Read-only probe on unlinked shm name.
    let reopen2 = unsafe { libc::shm_open(small_c.as_ptr(), libc::O_RDONLY, 0) };
    assert!(reopen2 < 0, "offset-rejected shm object must be unlinked");
}
