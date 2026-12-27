//! Property-based RFB parser tests (`proptest`) and stable-Rust replay smoke tests for
//! `fuzz/corpus/rfb_pdu_parser`.

use std::io::Cursor;
use std::path::{Path, PathBuf};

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
use proptest::prelude::*;

const FB_W: u16 = 16;
const FB_H: u16 = 16;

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

fn replay_rfb_seed(rt: &tokio::runtime::Runtime, data: &[u8]) {
    if let Ok(banner) = <[u8; 12]>::try_from(data.get(..12).unwrap_or(&[])) {
        let _ = RfbVersion::parse_server_banner(&banner);
    }
    let _ = decode_server_cut_text(data);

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
    assert!(out.len() <= 16 * 1024 + 1);

    {
        let mut fb = FramebufferTarget::new(FB_W, FB_H, &mut fb_bytes);
        let _ = decode_trle_tiles(data, 0, 0, FB_W, FB_H, &conv, &mut fb);
        let _ = decode_jpeg_rect_into_fb(data, 0, 0, FB_W, FB_H, &mut bufs.jpeg_scratch, &mut fb);
    }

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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_corpus_smoke_rfb_pdu_parser() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("tokio current-thread runtime");
        for (_path, bytes) in corpus_files("rfb_pdu_parser") {
            replay_rfb_seed(&rt, &bytes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn prop_rfb_banner_and_pixel_format_wire_roundtrip(
            raw_banner in any::<[u8; 12]>(),
            raw_pf in any::<[u8; 16]>(),
        ) {
            let _ = RfbVersion::parse_server_banner(&raw_banner);
            if let Ok(pf) = RfbPixelFormat::from_wire_bytes(raw_pf) {
                let wire = pf.to_wire_bytes();
                let pf2 = RfbPixelFormat::from_wire_bytes(wire).expect("valid PixelFormat roundtrip");
                prop_assert_eq!(pf, pf2);
            }
        }

        #[test]
        fn prop_rfb_decoders_never_panic_on_arbitrary_bytes(
            data in proptest::collection::vec(any::<u8>(), 0..512),
        ) {
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("tokio current-thread runtime");
            replay_rfb_seed(&rt, &data);
        }

        #[test]
        fn prop_rfb_cut_text_preserves_valid_utf8(s in "\\PC{0,256}") {
            let decoded = decode_server_cut_text(s.as_bytes());
            prop_assert_eq!(decoded, s);
        }
    }
}
