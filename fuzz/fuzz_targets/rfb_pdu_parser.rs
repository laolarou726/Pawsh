#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use pawsh_plugin_vnc::rfb::RfbVersion;
use pawsh_plugin_vnc::rfb::ard_auth::read_ard_params;
use pawsh_plugin_vnc::rfb::cursor::{decode_alpha_cursor, decode_rich_cursor, decode_x_cursor};
use pawsh_plugin_vnc::rfb::encodings::{
    DecoderBuffers, FramebufferTarget, decode_hextile, decode_raw, decode_rre, decode_zlib,
    inflate_persistent_bounded,
};
use pawsh_plugin_vnc::rfb::mslogon2::read_mslogon2_params;
use pawsh_plugin_vnc::rfb::pixel::{PixelConverter, RfbPixelFormat};
use pawsh_plugin_vnc::rfb::tight::{decode_jpeg_rect_into_fb, decode_tight};
use pawsh_plugin_vnc::rfb::wire::{decode_server_cut_text, read_compact_len};
use pawsh_plugin_vnc::rfb::zrle::{decode_trle_tiles, decode_zrle};

const MAX_FUZZ_INPUT: usize = 32 * 1024;
const FB_W: u16 = 16;
const FB_H: u16 = 16;

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // 1. Server banner & cut-text decoders.
    if let Ok(banner) = <[u8; 12]>::try_from(data.get(..12).unwrap_or(&[])) {
        let _ = RfbVersion::parse_server_banner(&banner);
    }
    let _ = decode_server_cut_text(data);

    // 2. PixelFormat validation & pixel conversion.
    let pf = data
        .get(..16)
        .and_then(|s| <[u8; 16]>::try_from(s).ok())
        .and_then(|raw| RfbPixelFormat::from_wire_bytes(raw).ok())
        .unwrap_or_else(RfbPixelFormat::bgra32_le);
    let conv = PixelConverter::new(pf);

    let mut fb_bytes = vec![0u8; usize::from(FB_W) * usize::from(FB_H) * 4];
    let mut bufs = DecoderBuffers::new();
    let mut out = Vec::new();
    let _ = inflate_persistent_bounded(&mut bufs.zlib_stream, data, &mut out, None, 16 * 1024);

    {
        let mut fb = FramebufferTarget::new(FB_W, FB_H, &mut fb_bytes);
        let _ = decode_trle_tiles(data, 0, 0, FB_W, FB_H, &conv, &mut fb);
        let _ = decode_jpeg_rect_into_fb(data, 0, 0, FB_W, FB_H, &mut bufs.jpeg_scratch, &mut fb);
    }

    // 3. Async RFB auth, cursor, and rectangle wire parsers over an in-memory cursor.
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().build() else {
        return;
    };
    rt.block_on(async {
        let mut cur = Cursor::new(data);
        let _ = read_ard_params(&mut cur).await;

        let mut cur = Cursor::new(data);
        let _ = read_mslogon2_params(&mut cur).await;

        let mut cur = Cursor::new(data);
        let _ = read_compact_len(&mut cur).await;

        let mut scratch = Vec::new();
        let mut cur = Cursor::new(data);
        let _ = decode_rich_cursor(&mut cur, 0, 0, 4, 4, &conv, &mut scratch).await;
        let mut cur = Cursor::new(data);
        let _ = decode_x_cursor(&mut cur, 0, 0, 4, 4, &mut scratch).await;
        let mut cur = Cursor::new(data);
        let _ = decode_alpha_cursor(&mut cur, 0, 0, 4, 4, &mut scratch).await;

        let mut fb = FramebufferTarget::new(FB_W, FB_H, &mut fb_bytes);
        let mut cur = Cursor::new(data);
        let _ = decode_raw(&mut cur, 0, 0, 4, 4, &conv, &mut bufs, &mut fb).await;
        let mut cur = Cursor::new(data);
        let _ = decode_rre(&mut cur, 0, 0, 4, 4, &conv, &mut bufs, &mut fb).await;
        let mut cur = Cursor::new(data);
        let _ = decode_hextile(&mut cur, 0, 0, 8, 8, &conv, &mut bufs, &mut fb).await;
        let mut cur = Cursor::new(data);
        let _ = decode_zlib(&mut cur, 0, 0, 4, 4, &conv, &mut bufs, &mut fb).await;
        let mut cur = Cursor::new(data);
        let _ = decode_tight(&mut cur, 0, 0, 4, 4, &conv, &mut bufs, &mut fb).await;
        let mut cur = Cursor::new(data);
        let _ = decode_zrle(&mut cur, 0, 0, 4, 4, &conv, &mut bufs, &mut fb).await;
    });
});
