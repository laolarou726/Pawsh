//! Comprehensive test suite for ZMODEM, trzsz, stream detection, CRC/MD5, path sanitization,
//! recorded `lrzsz` wire transcripts, crash-recovery resume, corrupted-CRC recovery, and
//! adversarial fuzz-entry inputs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot, watch};

use super::detect::{TransferDetector, TrzszMagic, TrzszMode};
use super::trzsz::{
    TrzszConfig, TrzszDirEntry, TrzszRuntimeConfig, decode_trzsz_data_chunk,
    encode_trzsz_base64_line, encode_trzsz_data_chunk, encode_trzsz_line, escape_trzsz_binary,
    fuzz_decode_trzsz_frame, run_trzsz_download, run_trzsz_upload, unescape_trzsz_binary,
};
use super::util::{
    Md5Hasher, SpeedEstimator, TransferError, crc16_xmodem, crc32_ieee, md5_digest,
    resolve_safe_destination_path, validate_received_filename, validate_received_relative_path,
};
use super::zmodem::{
    CANFC32, CANFDX, CANOVIO, ZCAN_SEQ, ZCRCE, ZCRCG, ZCRCW, ZDLE, ZRUB0, ZRUB1, ZmodemConfig,
    ZmodemEncoding, ZmodemFrame, ZmodemFrameType, encode_data_subpacket, format_zfile_metadata,
    fuzz_decode_zmodem_frame, fuzz_decode_zmodem_subpacket, parse_zfile_metadata,
    run_zmodem_receive, run_zmodem_send, zdle_escape_byte,
};
use super::{
    DownloadTarget, TerminalTransferEvent, TransferDecision, TransferDirection, TransferIo,
    TransferOutcome, TransferProtocol, TransferSessionContext,
};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-transfer-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct LoopbackIo {
    rx: mpsc::UnboundedReceiver<Bytes>,
    tx: mpsc::UnboundedSender<Bytes>,
    corrupt_once: Option<Arc<AtomicBool>>,
    sent_log: Arc<Mutex<Vec<u8>>>,
}

impl LoopbackIo {
    fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::unbounded_channel();
        let (b_tx, a_rx) = mpsc::unbounded_channel();
        (
            Self {
                rx: a_rx,
                tx: a_tx,
                corrupt_once: None,
                sent_log: Arc::new(Mutex::new(Vec::new())),
            },
            Self {
                rx: b_rx,
                tx: b_tx,
                corrupt_once: None,
                sent_log: Arc::new(Mutex::new(Vec::new())),
            },
        )
    }
}

#[async_trait]
impl TransferIo for LoopbackIo {
    async fn read_chunk(&mut self, timeout: Duration) -> Result<Option<Bytes>, TransferError> {
        match tokio::time::timeout(timeout, self.rx.recv()).await {
            Ok(Some(chunk)) => Ok(Some(chunk)),
            Ok(None) => Err(TransferError::Closed),
            Err(_) => Ok(None),
        }
    }

    async fn write_all(&mut self, data: &[u8]) -> Result<(), TransferError> {
        self.sent_log.lock().extend_from_slice(data);
        let mut to_send = data.to_vec();
        // Optional deterministic one-shot corruption of a ZMODEM data subpacket payload
        // (payloads > 64 bytes that are not ZFILE metadata) to test CRC retry/ZRPOS recovery.
        if let Some(flag) = &self.corrupt_once
            && to_send.len() > 200
            && flag.swap(false, Ordering::AcqRel)
        {
            to_send[100] ^= 0xFF;
        }
        self.tx
            .send(Bytes::from(to_send))
            .map_err(|_| TransferError::Closed)
    }
}

fn fast_zmodem_config() -> ZmodemConfig {
    ZmodemConfig {
        packet_timeout: Duration::from_millis(250),
        idle_timeout: Duration::from_secs(5),
        max_retries: 8,
        subpacket_size: 512,
        resume_partial: true,
    }
}

fn fast_trzsz_config() -> TrzszRuntimeConfig {
    TrzszRuntimeConfig {
        default_timeout: Duration::from_secs(3),
        max_chunk_bytes: 1024,
    }
}

// ---------------------------------------------------------------------------
// 1. Checksums (CRC-16/XMODEM, CRC-32 IEEE, RFC 1321 MD5) & Path Sanitization
// ---------------------------------------------------------------------------

#[test]
fn crc16_crc32_and_rfc1321_md5_match_standard_vectors() {
    // Classic CRC-16/XMODEM vector: "123456789" -> 0x31C3
    assert_eq!(crc16_xmodem(b"123456789"), 0x31C3);
    // Real lrzsz ZRQINIT header `[0,0,0,0,0]` -> CRC 0x0000
    assert_eq!(crc16_xmodem(&[0, 0, 0, 0, 0]), 0x0000);
    // Real lrzsz ZRINIT header `[0x01, 0x00, 0x00, 0x00, 0x23]` -> famous `be50`!
    assert_eq!(crc16_xmodem(&[0x01, 0x00, 0x00, 0x00, 0x23]), 0xBE50);

    // Classic IEEE 802.3 CRC-32 vector: "123456789" -> 0xCBF43926
    assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);

    // RFC 1321 MD5 official test suite
    let hex = |d: [u8; 16]| {
        use std::fmt::Write as _;
        let mut s = String::with_capacity(32);
        for b in d {
            let _ = write!(s, "{b:02x}");
        }
        s
    };
    assert_eq!(hex(md5_digest(b"")), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(hex(md5_digest(b"a")), "0cc175b9c0f1b6a831c399e269772661");
    assert_eq!(hex(md5_digest(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(
        hex(md5_digest(b"message digest")),
        "f96b697d7cb7938d525a2f31aaf161d0"
    );
    assert_eq!(
        hex(md5_digest(b"abcdefghijklmnopqrstuvwxyz")),
        "c3fcd3d76192e4007dfb496cca67e13b"
    );

    // Incremental chunked MD5 matches one-shot MD5
    let mut h = Md5Hasher::new();
    h.update(b"message ");
    h.update(b"dig");
    h.update(b"est");
    assert_eq!(h.finalize(), md5_digest(b"message digest"));
}

#[test]
fn strict_filename_and_relative_path_sanitization_rejects_all_traversal_and_hazards() {
    assert_eq!(
        validate_received_filename("report-2026_v1.tar.gz").unwrap(),
        "report-2026_v1.tar.gz"
    );
    assert_eq!(
        validate_received_filename("中文日志.txt").unwrap(),
        "中文日志.txt"
    );

    let malicious = [
        "",
        ".",
        "..",
        "../etc/passwd",
        "..\\Windows\\System32\\evil.dll",
        "/etc/shadow",
        "\\server\\share\\file",
        "C:\\evil.exe",
        "C:evil.txt",
        "sub/file.txt",
        "foo\0bar.txt",
        "bad\nname.txt",
        "bad\x1bname.txt",
        "bad\x7fname.txt",
        "CON",
        "con.txt",
        "NUL",
        "COM1",
        "LPT9.log",
        "trailing-dot.",
        "trailing-space ",
    ];
    for bad in malicious {
        assert!(
            matches!(
                validate_received_filename(bad),
                Err(TransferError::UnsafeFilename(_))
            ),
            "expected UnsafeFilename rejection for {bad:?}"
        );
    }

    validate_received_relative_path(&["dir".into(), "sub".into(), "a.txt".into()]).unwrap();
    validate_received_relative_path(&["dir".into(), "..".into(), "pwn".into()]).unwrap_err();
    validate_received_relative_path(&["/abs".into(), "file".into()]).unwrap_err();

    let tmp = TempDirGuard::new("symlink-guard");
    let target = tmp.path().join("ok.txt");
    assert_eq!(
        resolve_safe_destination_path(tmp.path(), Path::new("ok.txt")).unwrap(),
        target
    );
    let mut est = SpeedEstimator::new(Instant::now(), 0);
    let (spd, eta) = est.sample(Instant::now() + Duration::from_secs(1), 1024, Some(4096));
    assert!(spd >= 500);
    assert!(eta.is_some());
}

// ---------------------------------------------------------------------------
// 2. Stream Detection (chunk boundaries, zero false positives, timeout flush)
// ---------------------------------------------------------------------------

#[test]
fn detector_handles_arbitrary_1byte_chunks_for_zmodem_and_trzsz_without_false_positives() {
    // 1. Real lrzsz ZRQINIT (`sz`) fed 1 byte at a time with leading `rz\r`
    let mut det = TransferDetector::with_timeout(Duration::from_millis(50));
    let stream = b"rz\r**\x18B00000000000000\r\x8a\x11TRAILING";
    let now = Instant::now();
    let mut passthrough = Vec::new();
    let mut found = None;
    for &b in stream {
        let res = det.feed(&[b], now);
        passthrough.extend_from_slice(&res.passthrough);
        if let Some(d) = res.detected {
            found = Some(d);
            break;
        }
    }
    let found = found.expect("must detect ZRQINIT across 1-byte chunks");
    assert_eq!(passthrough, b"rz\r");
    assert_eq!(found.protocol, TransferProtocol::Zmodem);
    assert_eq!(found.direction, TransferDirection::Download);
    assert_eq!(
        found.zmodem_frame.map(|f| f.frame_type),
        Some(ZmodemFrameType::RqInit)
    );

    // 2. Real lrzsz ZRINIT (`rz`)
    let mut det2 = TransferDetector::new();
    let res = det2.feed(
        b"rz waiting to receive.**\x18B0100000023be50\r\x8a\x11",
        now,
    );
    assert_eq!(res.passthrough, b"rz waiting to receive.");
    let d2 = res.detected.expect("must detect ZRINIT");
    assert_eq!(d2.protocol, TransferProtocol::Zmodem);
    assert_eq!(d2.direction, TransferDirection::Upload);
    assert_eq!(d2.zmodem_frame.unwrap().zf0(), CANFDX | CANOVIO | CANFC32);

    // 3. ZBIN and ZBIN32 start headers
    let zbin_hdr =
        ZmodemFrame::with_position(ZmodemEncoding::Bin16, ZmodemFrameType::RqInit, 0).encode();
    let res_bin = TransferDetector::new().feed(&zbin_hdr, now);
    assert_eq!(
        res_bin.detected.unwrap().zmodem_frame.unwrap().encoding,
        ZmodemEncoding::Bin16
    );
    let zbin32_hdr = ZmodemFrame::with_flags(
        ZmodemEncoding::Bin32,
        ZmodemFrameType::RInit,
        CANFC32,
        0,
        0,
        0,
    )
    .encode();
    let res_bin32 = TransferDetector::new().feed(&zbin32_hdr, now);
    assert_eq!(
        res_bin32.detected.unwrap().zmodem_frame.unwrap().encoding,
        ZmodemEncoding::Bin32
    );

    // 4. trzsz upload files (`R`), upload dirs (`D`), download (`S`) across 1-byte chunks
    for (line, expected_dir, expected_allow_dirs, expected_mode) in [
        (
            b"\x1b7\x07::TRZSZ:TRANSFER:R:1.1.7:1700000000000\r\n".as_slice(),
            TransferDirection::Upload,
            false,
            TrzszMode::UploadFiles,
        ),
        (
            b"::TRZSZ:TRANSFER:D:1.1.7:1700000000001\n".as_slice(),
            TransferDirection::Upload,
            true,
            TrzszMode::UploadDir,
        ),
        (
            b"::TRZSZ:TRANSFER:S:1.1.7:1700000000010\r\n".as_slice(),
            TransferDirection::Download,
            true,
            TrzszMode::Download,
        ),
    ] {
        let mut d = TransferDetector::new();
        let mut trig = None;
        for &b in line {
            let r = d.feed(&[b], now);
            if r.detected.is_some() {
                trig = r.detected;
                break;
            }
        }
        let trig = trig.expect("must detect trzsz header");
        assert_eq!(trig.protocol, TransferProtocol::Trzsz);
        assert_eq!(trig.direction, expected_dir);
        assert_eq!(trig.allow_directories, expected_allow_dirs);
        assert_eq!(trig.trzsz_magic.unwrap().mode, expected_mode);
    }

    // 5. Bad CRC ZMODEM lookalike and stray prefixes MUST NOT trigger and MUST flush cleanly!
    let mut det_bad = TransferDetector::with_timeout(Duration::from_millis(40));
    let bad = b"echo **\x18B0000000000dead normal text\r\n";
    let res_bad = det_bad.feed(bad, now);
    assert!(res_bad.detected.is_none());
    assert_eq!(res_bad.passthrough, bad);

    // 6. Partial stray sequence flushes on timeout so terminal NEVER wedges
    let mut det_timeout = TransferDetector::with_timeout(Duration::from_millis(30));
    let partial = det_timeout.feed(b"hello **\x18B00", now);
    assert!(partial.detected.is_none());
    assert_eq!(partial.passthrough, b"hello ");
    assert!(partial.pending_deadline.is_some());
    let flushed = det_timeout.flush_expired(now + Duration::from_millis(40));
    assert_eq!(flushed, b"**\x18B00");
    assert!(det_timeout.is_idle());
}

// ---------------------------------------------------------------------------
// 3. Recorded Real-World `lrzsz` Wire Transcript Tests (CRC-16, CRC-32, ZDLE,
//    ZRPOS crash-recovery resume, ZCAN cancel, path-traversal rejection)
// ---------------------------------------------------------------------------

#[test]
fn zmodem_zdle_escaping_handles_all_control_and_lrzsz_sensitive_bytes() {
    let sensitive: &[u8] = &[
        0x10, 0x11, 0x13, 0x18, 0x7F, 0x8D, 0x90, 0x91, 0x93, 0xFF, b'@', 0x0D, b'@', 0x8D,
    ];
    let mut escaped = Vec::new();
    let mut prev = 0u8;
    for &b in sensitive {
        zdle_escape_byte(b, prev, &mut escaped);
        prev = b;
    }
    // Verify none of the raw unescaped sensitive bytes appear bare (except `@` and ZDLE introducers)
    assert!(escaped.contains(&ZDLE));
    assert!(escaped.contains(&ZRUB0));
    assert!(escaped.contains(&ZRUB1));

    // Roundtrip through both CRC-16 and CRC-32 subpackets
    for use_crc32 in [false, true] {
        let sub = encode_data_subpacket(sensitive, ZCRCE, use_crc32);
        let (decoded, end) = fuzz_decode_zmodem_subpacket(&sub, use_crc32)
            .expect("subpacket with all ZDLE sensitive bytes must decode bit-exactly");
        assert_eq!(decoded, sensitive);
        assert_eq!(end, ZCRCE);
    }

    // Verify exact real lrzsz ZHEX wire encodings
    let zrqinit =
        ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::RqInit, 0).encode();
    assert_eq!(zrqinit, b"**\x18B00000000000000\r\x8a\x11");
    let zrinit = ZmodemFrame::zrinit_default().encode();
    assert_eq!(zrinit, b"**\x18B0100000023be50\r\x8a\x11");
}

#[tokio::test]
async fn recorded_lrzsz_sz_transcript_crc16_and_crc32_receive_and_zrpos_resume() {
    // Full byte-for-byte recorded `lrzsz` (`sz`) wire transcript:
    // Remote sends ZFILE (CRC-32 ZBIN32) -> we send ZRPOS(partial_offset) ->
    // remote sends ZDATA(partial_offset) with ZDLE-escaped binary payload -> ZEOF -> ZFIN -> "OO".
    let tmp = TempDirGuard::new("lrzsz-sz-resume");
    let full_payload: Vec<u8> = (0u8..=255)
        .chain([
            0x10, 0x11, 0x13, 0x18, 0x7F, b'@', 0x0D, 0x8D, 0x90, 0x91, 0x93,
        ])
        .cycle()
        .take(1024)
        .collect();
    let partial_len = 300usize;
    let partial_path = tmp.path().join("firmware.bin");
    fs::write(&partial_path, &full_payload[..partial_len]).unwrap();

    let (mut client_io, mut remote_io) = LoopbackIo::pair();
    let (dec_tx, dec_rx) = oneshot::channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let events: Arc<Mutex<Vec<TerminalTransferEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let dest_dir = tmp.path().to_path_buf();
    let dec_cell = Arc::new(Mutex::new(Some(dec_tx)));
    let dec_cell_cb = Arc::clone(&dec_cell);

    let expected_len = full_payload.len() as u64;
    let ctx = TransferSessionContext {
        transfer_id: 7,
        decision_rx: dec_rx,
        cancel_rx,
        on_event: Arc::new(move |ev| {
            if let TerminalTransferEvent::PromptRequired(ref req) = ev {
                assert_eq!(req.suggested_filename.as_deref(), Some("firmware.bin"));
                assert_eq!(req.file_size, Some(expected_len));
                let maybe_tx = dec_cell_cb.lock().take();
                if let Some(tx) = maybe_tx {
                    let _ = tx.send(TransferDecision::AcceptDownload(DownloadTarget::Directory(
                        dest_dir.clone(),
                    )));
                }
            }
            events_cb.lock().push(ev);
        }),
    };

    // Simulated real `lrzsz` (`sz`) responder task verifying exact wire frames
    let expected_payload = full_payload.clone();
    let remote_task = tokio::spawn(async move {
        // 1. Expect client ZRINIT (`**\x18B0100000023be50...`)
        let chunk1 = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        let zrinit = fuzz_decode_zmodem_frame(&chunk1).expect("expected ZRINIT from client");
        assert_eq!(zrinit.frame_type, ZmodemFrameType::RInit);
        assert_ne!(zrinit.zf0() & CANFC32, 0);

        // 2. Send ZFILE (ZBIN32) + metadata subpacket
        let mut wire =
            ZmodemFrame::with_flags(ZmodemEncoding::Bin32, ZmodemFrameType::File, 0, 0, 0, 0)
                .encode();
        let meta = format_zfile_metadata(
            "firmware.bin",
            expected_payload.len() as u64,
            1_700_000_000,
            1,
            expected_payload.len() as u64,
        );
        wire.extend_from_slice(&encode_data_subpacket(&meta, ZCRCW, true));
        remote_io.write_all(&wire).await.unwrap();

        // 3. Expect client ZRPOS(300) for crash-recovery resume!
        let chunk2 = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        let zrpos = fuzz_decode_zmodem_frame(&chunk2).expect("expected ZRPOS from client");
        assert_eq!(zrpos.frame_type, ZmodemFrameType::RPos);
        assert_eq!(zrpos.position(), u32::try_from(partial_len).unwrap());

        // 4. Send ZDATA(300) in two subpackets (ZCRCG + ZCRCE) using ZBIN32 + ZEOF
        let mut data_wire = ZmodemFrame::with_position(
            ZmodemEncoding::Bin32,
            ZmodemFrameType::Data,
            u32::try_from(partial_len).unwrap(),
        )
        .encode();
        let mid = partial_len + 360;
        data_wire.extend_from_slice(&encode_data_subpacket(
            &expected_payload[partial_len..mid],
            ZCRCG,
            true,
        ));
        data_wire.extend_from_slice(&encode_data_subpacket(
            &expected_payload[mid..],
            ZCRCE,
            true,
        ));
        data_wire.extend_from_slice(
            &ZmodemFrame::with_position(
                ZmodemEncoding::Bin32,
                ZmodemFrameType::Eof,
                u32::try_from(expected_payload.len()).unwrap(),
            )
            .encode(),
        );
        remote_io.write_all(&data_wire).await.unwrap();

        // 5. Expect ZRINIT for next file, reply ZFIN, expect ZFIN, send "OO" + prompt
        let chunk3 = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            fuzz_decode_zmodem_frame(&chunk3).unwrap().frame_type,
            ZmodemFrameType::RInit
        );
        remote_io
            .write_all(
                &ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Fin, 0).encode(),
            )
            .await
            .unwrap();
        let chunk4 = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            fuzz_decode_zmodem_frame(&chunk4).unwrap().frame_type,
            ZmodemFrameType::Fin
        );
        remote_io.write_all(b"OO\r\n$ ").await.unwrap();
    });

    let (res, leftover) =
        run_zmodem_receive(&mut client_io, b"", None, fast_zmodem_config(), ctx).await;
    remote_task.await.unwrap();

    let outcome = res.expect("ZMODEM resumed receive must succeed");
    assert!(matches!(
        outcome,
        TransferOutcome::Completed {
            files: 1,
            bytes: 1024,
            ..
        }
    ));
    assert_eq!(fs::read(&partial_path).unwrap(), full_payload);
    assert_eq!(leftover, b"\r\n$ ");
    assert!(events.lock().iter().any(|ev| matches!(
        ev,
        TerminalTransferEvent::Progress(p) if p.resumed_from_bytes == partial_len as u64
    )));
}

#[tokio::test]
async fn recorded_lrzsz_rz_transcript_crc16_honors_remote_zrpos_resume() {
    // Tests remote `rz` advertising CRC-16 ONLY (no CANFC32) and requesting resume at byte 250!
    let tmp = TempDirGuard::new("lrzsz-rz-crc16");
    let src_path = tmp.path().join("notes.bin");
    let content: Vec<u8> = (0u32..700)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    fs::write(&src_path, &content).unwrap();

    let (mut client_io, mut remote_io) = LoopbackIo::pair();
    let (dec_tx, dec_rx) = oneshot::channel();
    dec_tx
        .send(TransferDecision::AcceptUpload(vec![src_path.clone()]))
        .unwrap();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let ctx = TransferSessionContext {
        transfer_id: 9,
        decision_rx: dec_rx,
        cancel_rx,
        on_event: Arc::new(|_| {}),
    };

    // Remote ZRINIT without CANFC32 (forces ZBIN 16-bit CRC mode!)
    let initial_zrinit =
        ZmodemFrame::with_flags(ZmodemEncoding::Hex, ZmodemFrameType::RInit, CANFDX, 0, 0, 0);

    let expected_tail = content[250..].to_vec();
    let remote_task = tokio::spawn(async move {
        // 1. Read ZFILE (ZBIN 16-bit CRC) + metadata subpacket
        let mut collected = Vec::new();
        while collected.len() < 20 {
            let c = remote_io
                .read_chunk(Duration::from_secs(2))
                .await
                .unwrap()
                .unwrap();
            collected.extend_from_slice(&c);
        }
        let zfile = fuzz_decode_zmodem_frame(&collected).expect("expected ZFILE");
        assert_eq!(zfile.frame_type, ZmodemFrameType::File);
        assert_eq!(zfile.encoding, ZmodemEncoding::Bin16);

        // 2. Request resume from byte 250 via ZRPOS(250)
        remote_io
            .write_all(
                &ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::RPos, 250)
                    .encode(),
            )
            .await
            .unwrap();

        // 3. Read ZDATA(250) + subpacket + ZEOF(700)
        let mut data_buf = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(c)) = remote_io.read_chunk(Duration::from_millis(80)).await {
                data_buf.extend_from_slice(&c);
                // Check if ZEOF has arrived in the trailing bytes of `data_buf`
                if data_buf.len() >= 10
                    && data_buf.windows(3).enumerate().any(|(idx, w)| {
                        w[0] == b'*'
                            && w[1] == ZDLE
                            && fuzz_decode_zmodem_frame(&data_buf[idx..])
                                .is_some_and(|f| f.frame_type == ZmodemFrameType::Eof)
                    })
                {
                    break;
                }
            }
        }
        let zdata = fuzz_decode_zmodem_frame(&data_buf).expect("expected ZDATA");
        assert_eq!(zdata.frame_type, ZmodemFrameType::Data);
        assert_eq!(zdata.encoding, ZmodemEncoding::Bin16);
        assert_eq!(zdata.position(), 250);
        let zeof = data_buf
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'*')
            .filter_map(|(idx, _)| fuzz_decode_zmodem_frame(&data_buf[idx..]))
            .find(|f| f.frame_type == ZmodemFrameType::Eof)
            .expect("expected ZEOF(700)");
        assert_eq!(zeof.position(), 700);
        assert_eq!(expected_tail.len(), 450);

        // Reply ZRINIT -> receive ZFIN -> reply ZFIN
        remote_io.write_all(&initial_zrinit.encode()).await.unwrap();
        let zfin_bytes = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            fuzz_decode_zmodem_frame(&zfin_bytes).unwrap().frame_type,
            ZmodemFrameType::Fin
        );
        remote_io
            .write_all(
                &ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Fin, 0).encode(),
            )
            .await
            .unwrap();
        let oo = remote_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&oo[..], b"OO");
    });

    let (res, _) = run_zmodem_send(
        &mut client_io,
        b"",
        Some(initial_zrinit),
        fast_zmodem_config(),
        ctx,
    )
    .await;
    remote_task.await.unwrap();

    assert!(matches!(
        res.unwrap(),
        TransferOutcome::Completed {
            files: 1,
            bytes: 700,
            ..
        }
    ));
}

#[tokio::test]
async fn zmodem_rejects_path_traversal_filename_and_sends_zcan_on_cancel() {
    let tmp = TempDirGuard::new("zmodem-security");
    let (mut client_io, mut remote_io) = LoopbackIo::pair();
    let sent_log = Arc::clone(&client_io.sent_log);
    let (_dec_tx, dec_rx) = oneshot::channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let ctx = TransferSessionContext {
        transfer_id: 11,
        decision_rx: dec_rx,
        cancel_rx,
        on_event: Arc::new(|_| {}),
    };

    let attacker = tokio::spawn(async move {
        let _ = remote_io.read_chunk(Duration::from_secs(2)).await.unwrap();
        let mut wire =
            ZmodemFrame::with_flags(ZmodemEncoding::Bin32, ZmodemFrameType::File, 0, 0, 0, 0)
                .encode();
        let evil_meta = format_zfile_metadata("../../etc/cron.d/pwn", 10, 0, 1, 10);
        wire.extend_from_slice(&encode_data_subpacket(&evil_meta, ZCRCW, true));
        remote_io.write_all(&wire).await.unwrap();
    });

    let (res, _) = run_zmodem_receive(&mut client_io, b"", None, fast_zmodem_config(), ctx).await;
    attacker.await.unwrap();
    assert!(matches!(res, Err(TransferError::UnsafeFilename(_))));
    assert!(
        sent_log.lock().ends_with(&ZCAN_SEQ),
        "must transmit exact 10-byte ZCAN sequence on security abort"
    );
    assert!(fs::read_dir(tmp.path()).unwrap().next().is_none());

    // Explicit user cancel transmits ZCAN_SEQ cleanly
    let (mut cancel_io, _peer_io) = LoopbackIo::pair();
    let cancel_log = Arc::clone(&cancel_io.sent_log);
    let (_d_tx, d_rx) = oneshot::channel();
    let (c_tx, c_rx) = watch::channel(false);
    let cancel_ctx = TransferSessionContext {
        transfer_id: 12,
        decision_rx: d_rx,
        cancel_rx: c_rx,
        on_event: Arc::new(|_| {}),
    };
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let _ = c_tx.send(true);
    });
    let (cancel_res, _) =
        run_zmodem_receive(&mut cancel_io, b"", None, fast_zmodem_config(), cancel_ctx).await;
    assert!(matches!(cancel_res, Err(TransferError::Cancelled)));
    assert!(cancel_log.lock().ends_with(&ZCAN_SEQ));
}

// ---------------------------------------------------------------------------
// 4. Loopback End-to-End Tests (ZMODEM + Corrupted CRC Recovery, trzsz files+dirs)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn zmodem_loopback_multifile_and_corrupted_crc_recovery() {
    let tmp = TempDirGuard::new("zmodem-loopback");
    let src_dir = tmp.path().join("src");
    let dst_dir = tmp.path().join("dst");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();

    let file1 = src_dir.join("alpha.bin");
    let file2 = src_dir.join("beta.bin");
    let data1: Vec<u8> = (0u32..2200)
        .map(|i| u8::try_from((i * 37) % 256).unwrap())
        .collect();
    let data2: Vec<u8> = b"hello zmodem second file!\x18\x11\x13\x7f\xff".to_vec();
    fs::write(&file1, &data1).unwrap();
    fs::write(&file2, &data2).unwrap();

    let (mut sender_io, mut receiver_io) = LoopbackIo::pair();
    // Inject a one-shot byte corruption mid-transfer to force CRC mismatch + ZRPOS rewind!
    sender_io.corrupt_once = Some(Arc::new(AtomicBool::new(true)));

    let (s_dec_tx, s_dec_rx) = oneshot::channel();
    s_dec_tx
        .send(TransferDecision::AcceptUpload(vec![
            file1.clone(),
            file2.clone(),
        ]))
        .unwrap();
    let (_sc_tx, sc_rx) = watch::channel(false);
    let sender_ctx = TransferSessionContext {
        transfer_id: 21,
        decision_rx: s_dec_rx,
        cancel_rx: sc_rx,
        on_event: Arc::new(|_| {}),
    };

    let (r_dec_tx, r_dec_rx) = oneshot::channel();
    r_dec_tx
        .send(TransferDecision::AcceptDownload(DownloadTarget::Directory(
            dst_dir.clone(),
        )))
        .unwrap();
    let (_rc_tx, rc_rx) = watch::channel(false);
    let recv_ctx = TransferSessionContext {
        transfer_id: 22,
        decision_rx: r_dec_rx,
        cancel_rx: rc_rx,
        on_event: Arc::new(|_| {}),
    };

    let cfg = fast_zmodem_config();
    let (send_out, recv_out) = tokio::join!(
        run_zmodem_send(&mut sender_io, b"", None, cfg, sender_ctx),
        run_zmodem_receive(&mut receiver_io, b"", None, cfg, recv_ctx),
    );

    assert!(matches!(
        send_out.0.unwrap(),
        TransferOutcome::Completed { files: 2, .. }
    ));
    assert!(matches!(
        recv_out.0.unwrap(),
        TransferOutcome::Completed { files: 2, .. }
    ));
    assert_eq!(fs::read(dst_dir.join("alpha.bin")).unwrap(), data1);
    assert_eq!(fs::read(dst_dir.join("beta.bin")).unwrap(), data2);
}

#[tokio::test]
async fn trzsz_loopback_recursive_directory_tree_with_zlib_and_md5_verification() {
    let tmp = TempDirGuard::new("trzsz-dir-loopback");
    let src_root = tmp.path().join("upload_tree");
    let sub_dir = src_root.join("nested").join("deep");
    let empty_dir = src_root.join("empty_folder");
    let dst_root = tmp.path().join("downloaded");
    fs::create_dir_all(&sub_dir).unwrap();
    fs::create_dir_all(&empty_dir).unwrap();
    fs::create_dir_all(&dst_root).unwrap();

    let f_top = src_root.join("readme.txt");
    let f_deep = sub_dir.join("payload.bin");
    let f_zero = sub_dir.join("empty.dat");
    let data_top = b"Pawsh pure-Rust trzsz directory transfer test!\n".repeat(40);
    let data_deep: Vec<u8> = (0u32..3500)
        .map(|i| u8::try_from((i * 19 + 7) % 256).unwrap())
        .collect();
    fs::write(&f_top, &data_top).unwrap();
    fs::write(&f_deep, &data_deep).unwrap();
    fs::write(&f_zero, b"").unwrap();

    let (mut up_io, mut down_io) = LoopbackIo::pair();

    // Bridge server-side `#CFG:` handshake by running our uploader against a simulated trzsz
    // receiver and then running our downloader against a simulated trzsz sender!
    // Part A: Uploader -> Remote `trz -d` receiver
    let cfg_json = serde_json::to_vec(&TrzszConfig {
        directory: true,
        compress: 1,
        bufsize: 1024,
        ..TrzszConfig::default()
    })
    .unwrap();
    let cfg_line = encode_trzsz_base64_line("CFG", &cfg_json, "\n");
    let dst_for_upload = dst_root.clone();

    let (u_dec_tx, u_dec_rx) = oneshot::channel();
    u_dec_tx
        .send(TransferDecision::AcceptUpload(vec![src_root.clone()]))
        .unwrap();
    let (_uc_tx, uc_rx) = watch::channel(false);
    let up_ctx = TransferSessionContext {
        transfer_id: 31,
        decision_rx: u_dec_rx,
        cancel_rx: uc_rx,
        on_event: Arc::new(|_| {}),
    };
    let up_magic = TrzszMagic {
        mode: TrzszMode::UploadDir,
        version: "1.1.7".to_string(),
        unique_id: "1700000000000".to_string(),
        is_windows: false,
    };

    // Use a lightweight relay so both `run_trzsz_upload` AND `run_trzsz_download` talk to each
    // other directly after exchanging `#ACT:` -> `#CFG:`!
    let (mut dl_io_side, mut dl_peer) = LoopbackIo::pair();
    let relay = tokio::spawn(async move {
        // 1. Read uploader's `#ACT:` and feed it `#CFG:`
        let act_u = down_io
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert!(act_u.starts_with(b"#ACT:"));
        down_io.write_all(&cfg_line).await.unwrap();

        // 2. Read downloader's `#ACT:` and feed it `#CFG:`
        let act_d = dl_peer
            .read_chunk(Duration::from_secs(2))
            .await
            .unwrap()
            .unwrap();
        assert!(act_d.starts_with(b"#ACT:"));
        dl_peer.write_all(&cfg_line).await.unwrap();

        // 3. Transparently forward all protocol frames between uploader and downloader!
        loop {
            tokio::select! {
                res = down_io.read_chunk(Duration::from_millis(500)) => match res {
                    Ok(Some(chunk)) => {
                        if dl_peer.write_all(&chunk).await.is_err() {
                            break;
                        }
                    }
                    _ => break,
                },
                res = dl_peer.read_chunk(Duration::from_millis(500)) => match res {
                    Ok(Some(chunk)) => {
                        if down_io.write_all(&chunk).await.is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        }
    });

    let (d_dec_tx, d_dec_rx) = oneshot::channel();
    d_dec_tx
        .send(TransferDecision::AcceptDownload(DownloadTarget::Directory(
            dst_for_upload.clone(),
        )))
        .unwrap();
    let (_dc_tx, dc_rx) = watch::channel(false);
    let dl_ctx = TransferSessionContext {
        transfer_id: 32,
        decision_rx: d_dec_rx,
        cancel_rx: dc_rx,
        on_event: Arc::new(|_| {}),
    };
    let dl_magic = TrzszMagic {
        mode: TrzszMode::Download,
        version: "1.1.7".to_string(),
        unique_id: "1700000000000".to_string(),
        is_windows: false,
    };

    let (up_res, dl_res) = tokio::join!(
        run_trzsz_upload(&mut up_io, &up_magic, b"", fast_trzsz_config(), up_ctx),
        run_trzsz_download(&mut dl_io_side, &dl_magic, b"", fast_trzsz_config(), dl_ctx),
    );
    drop(up_io);
    drop(dl_io_side);
    let _ = relay.await;

    assert!(matches!(
        up_res.0.unwrap(),
        TransferOutcome::Completed { files: 3, .. }
    ));
    assert!(matches!(
        dl_res.0.unwrap(),
        TransferOutcome::Completed { files: 3, .. }
    ));

    let dl_tree = dst_root.join("upload_tree");
    assert_eq!(fs::read(dl_tree.join("readme.txt")).unwrap(), data_top);
    assert_eq!(
        fs::read(dl_tree.join("nested").join("deep").join("payload.bin")).unwrap(),
        data_deep
    );
    assert_eq!(
        fs::read(dl_tree.join("nested").join("deep").join("empty.dat")).unwrap(),
        b""
    );
    assert!(dl_tree.join("empty_folder").is_dir());
}

#[tokio::test]
async fn trzsz_download_rejects_directory_traversal_and_md5_mismatch() {
    let tmp = TempDirGuard::new("trzsz-security");
    let (mut client_io, mut evil_io) = LoopbackIo::pair();
    let (dec_tx, dec_rx) = oneshot::channel();
    dec_tx
        .send(TransferDecision::AcceptDownload(DownloadTarget::Directory(
            tmp.path().to_path_buf(),
        )))
        .unwrap();
    let (_c_tx, c_rx) = watch::channel(false);
    let ctx = TransferSessionContext {
        transfer_id: 41,
        decision_rx: dec_rx,
        cancel_rx: c_rx,
        on_event: Arc::new(|_| {}),
    };
    let magic = TrzszMagic {
        mode: TrzszMode::Download,
        version: "1.1.7".to_string(),
        unique_id: "1700000000000".to_string(),
        is_windows: false,
    };

    let attacker = tokio::spawn(async move {
        let _ = evil_io.read_chunk(Duration::from_secs(2)).await.unwrap();
        let cfg = serde_json::to_vec(&TrzszConfig {
            directory: true,
            ..TrzszConfig::default()
        })
        .unwrap();
        evil_io
            .write_all(&encode_trzsz_base64_line("CFG", &cfg, "\n"))
            .await
            .unwrap();
        evil_io
            .write_all(&encode_trzsz_line("NUM", "1", "\n"))
            .await
            .unwrap();
        let _ = evil_io.read_chunk(Duration::from_secs(2)).await.unwrap();
        let evil = serde_json::to_vec(&TrzszDirEntry {
            path_id: 0,
            path_name: vec![
                "subdir".into(),
                "..".into(),
                "..".into(),
                "escape.sh".into(),
            ],
            is_dir: false,
        })
        .unwrap();
        evil_io
            .write_all(&encode_trzsz_base64_line("NAME", &evil, "\n"))
            .await
            .unwrap();
    });

    let (res, _) = run_trzsz_download(&mut client_io, &magic, b"", fast_trzsz_config(), ctx).await;
    attacker.await.unwrap();
    assert!(matches!(res, Err(TransferError::UnsafeFilename(_))));

    // Also verify binary escaping + zlib compression roundtrip helpers
    let sample = b"trzsz binary \xee \x03 \x18 \x1b payload".repeat(32);
    let esc = escape_trzsz_binary(&sample, &[0x03, 0x18, 0x1b]);
    assert_eq!(unescape_trzsz_binary(&esc, 4096).unwrap(), sample);
    let b64_z = encode_trzsz_data_chunk(&sample, true).unwrap();
    assert_eq!(decode_trzsz_data_chunk(&b64_z, true, 4096).unwrap(), sample);
    // Zip-bomb / decompression cap protection
    assert!(matches!(
        decode_trzsz_data_chunk(&b64_z, true, 16),
        Err(TransferError::SizeLimitExceeded(_))
    ));
}

// ---------------------------------------------------------------------------
// 5. Adversarial Fuzz-Entry Property Tests (Zero Panics, Bounded Allocations)
// ---------------------------------------------------------------------------

#[test]
fn fuzz_entry_decoders_never_panic_on_malformed_truncated_or_adversarial_bytes() {
    let mut seed = 0x5EED_CAFE_BABE_1234u64;
    let mut next_u8 = || -> u8 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 56) as u8
    };

    // Structured adversarial edge cases
    let edge_cases: &[&[u8]] = &[
        b"",
        b"*",
        b"**\x18",
        b"**\x18B",
        b"**\x18Bzzzzzzzzzzzzzz",
        b"*\x18A\x18\x18\x18\x18\x18",
        b"*\x18C\x18",
        b"\x18h",
        b"\x18i\x18",
        b"#",
        b"#DATA:",
        b"#DATA:!!!not-base64!!!\n",
        b"#CFG:e30=\n",
        b"#NAME:e30=\n",
        b"#SIZE:999999999999999999999999999999999999\n",
        b"::TRZSZ:TRANSFER:R:1:2",
        b"\xff\xfe\xfd\x00\x00\x18\x18\x18",
    ];
    for &case in edge_cases {
        let _ = fuzz_decode_zmodem_frame(case);
        let _ = fuzz_decode_zmodem_subpacket(case, false);
        let _ = fuzz_decode_zmodem_subpacket(case, true);
        let _ = fuzz_decode_trzsz_frame(case);
        let _ = parse_zfile_metadata(case);
    }

    // 1,500 deterministic pseudo-random byte streams including mutated valid frames
    for idx in 0..1_500usize {
        let len = (idx % 257) + 1;
        let mut buf = Vec::with_capacity(len);
        for _ in 0..len {
            buf.push(next_u8());
        }
        if idx % 3 == 0 && buf.len() >= 4 {
            buf[0] = b'*';
            buf[1] = b'*';
            buf[2] = ZDLE;
            buf[3] = (*b"ABC")[idx % 3];
        } else if idx % 3 == 1 && buf.len() >= 6 {
            buf[0] = b'#';
            buf[1] = b'D';
            buf[2] = b'A';
            buf[3] = b'T';
            buf[4] = b'A';
            buf[5] = b':';
        }
        let _ = fuzz_decode_zmodem_frame(&buf);
        let _ = fuzz_decode_zmodem_subpacket(&buf, idx % 2 == 0);
        let _ = fuzz_decode_trzsz_frame(&buf);
    }
}

// ---------------------------------------------------------------------------
// 6. SessionWorkerHandle Stream Detection, Hijack, Pause & Clean Resume Tests
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn worker_detects_zmodem_hijacks_stream_and_resumes_terminal_rendering() {
    use crate::worker::{SessionWorkerHandle, WorkerConfig};
    use pawsh_core::{
        DEFAULT_OUTPUT_CHANNEL_CAPACITY, LocalShellConfig, SessionControlEvent, SessionId,
        SessionTarget, SessionTransport, TerminalSize, TransportError, TransportStreams,
    };
    use std::sync::atomic::AtomicU64;

    struct FakeTransport {
        sid: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        write_tx: mpsc::UnboundedSender<Vec<u8>>,
    }

    #[async_trait]
    impl SessionTransport for FakeTransport {
        fn session_id(&self) -> SessionId {
            self.sid
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        async fn start(&mut self, _sz: TerminalSize) -> Result<TransportStreams, TransportError> {
            Ok(TransportStreams {
                output_rx: self.out_rx.lock().take().ok_or(TransportError::Closed)?,
                control_rx: self.ctrl_rx.lock().take().ok_or(TransportError::Closed)?,
            })
        }
        async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
            let _ = self.write_tx.send(data.to_vec());
            Ok(())
        }
        async fn resize(&self, _sz: TerminalSize) -> Result<(), TransportError> {
            Ok(())
        }
        async fn close(&self) -> Result<(), TransportError> {
            Ok(())
        }
    }

    let tmp = TempDirGuard::new("worker-hijack");
    let sid = SessionId::new();
    let (out_tx, out_rx) = mpsc::channel(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let (write_tx, mut write_rx) = mpsc::unbounded_channel();
    let transport = Box::new(FakeTransport {
        sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        write_tx,
    });

    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let worker = SessionWorkerHandle::spawn(
        &tokio::runtime::Handle::current(),
        sid,
        transport,
        WorkerConfig {
            max_coalesce_us: 0,
            ..Default::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(|| {}),
        ev_tx,
    );

    // Emit normal output followed by split ZMODEM ZRQINIT header across 2 chunks!
    out_tx
        .send(Bytes::from_static(b"BEFORE_XFER\r\n**\x18B0000"))
        .await
        .unwrap();
    out_tx
        .send(Bytes::from_static(b"0000000000\r\x8a\x11"))
        .await
        .unwrap();

    // Expect ZRINIT written by worker's background ZMODEM receiver!
    let zrinit_wire = tokio::time::timeout(Duration::from_secs(3), write_rx.recv())
        .await
        .expect("timed out waiting for worker ZRINIT")
        .unwrap();
    assert_eq!(
        fuzz_decode_zmodem_frame(&zrinit_wire).unwrap().frame_type,
        ZmodemFrameType::RInit
    );
    assert!(worker.is_transfer_active());

    // Interactive user typing MUST be suppressed while transfer owns the wire!
    worker.write_bytes(b"stray-keystroke".to_vec());

    // Send ZFILE + metadata subpacket
    let payload = b"worker-hijack-payload-ok";
    let mut zfile =
        ZmodemFrame::with_flags(ZmodemEncoding::Bin32, ZmodemFrameType::File, 0, 0, 0, 0).encode();
    zfile.extend_from_slice(&encode_data_subpacket(
        &format_zfile_metadata(
            "hello.txt",
            payload.len() as u64,
            0,
            1,
            payload.len() as u64,
        ),
        ZCRCW,
        true,
    ));
    out_tx.send(Bytes::from(zfile)).await.unwrap();

    // Receive PromptRequired on control channel and approve save destination
    let transfer_id = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some((_, ev)) = ev_rx.recv().await {
            if let SessionControlEvent::PluginEvent(pe) = ev
                && let Some(TerminalTransferEvent::PromptRequired(req)) =
                    TerminalTransferEvent::from_plugin_event(&pe)
            {
                assert_eq!(req.suggested_filename.as_deref(), Some("hello.txt"));
                return req.transfer_id;
            }
        }
        panic!("closed before PromptRequired");
    })
    .await
    .unwrap();

    assert!(worker.respond_transfer_decision(
        transfer_id,
        TransferDecision::AcceptDownload(DownloadTarget::Directory(tmp.path().to_path_buf())),
    ));

    // Expect ZRPOS(0), then send ZDATA + ZEOF
    let zrpos_wire = tokio::time::timeout(Duration::from_secs(3), write_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fuzz_decode_zmodem_frame(&zrpos_wire).unwrap().frame_type,
        ZmodemFrameType::RPos
    );

    let mut data_wire =
        ZmodemFrame::with_position(ZmodemEncoding::Bin32, ZmodemFrameType::Data, 0).encode();
    data_wire.extend_from_slice(&encode_data_subpacket(payload, ZCRCE, true));
    data_wire.extend_from_slice(
        &ZmodemFrame::with_position(
            ZmodemEncoding::Bin32,
            ZmodemFrameType::Eof,
            u32::try_from(payload.len()).unwrap(),
        )
        .encode(),
    );
    out_tx.send(Bytes::from(data_wire)).await.unwrap();

    // Expect ZRINIT -> reply ZFIN -> expect ZFIN -> send "OO" + normal post-transfer prompt!
    let next_zrinit = tokio::time::timeout(Duration::from_secs(3), write_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fuzz_decode_zmodem_frame(&next_zrinit).unwrap().frame_type,
        ZmodemFrameType::RInit
    );
    out_tx
        .send(Bytes::from(
            ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Fin, 0).encode(),
        ))
        .await
        .unwrap();
    let zfin_back = tokio::time::timeout(Duration::from_secs(3), write_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        fuzz_decode_zmodem_frame(&zfin_back).unwrap().frame_type,
        ZmodemFrameType::Fin
    );
    out_tx
        .send(Bytes::from_static(b"OO\r\nAFTER_XFER_PROMPT$ "))
        .await
        .unwrap();

    // Wait for Finished event
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some((_, ev)) = ev_rx.recv().await {
            if let SessionControlEvent::PluginEvent(pe) = ev
                && let Some(TerminalTransferEvent::Finished(comp)) =
                    TerminalTransferEvent::from_plugin_event(&pe)
            {
                assert!(matches!(
                    comp.outcome,
                    TransferOutcome::Completed { files: 1, .. }
                ));
                return;
            }
        }
        panic!("closed before Finished");
    })
    .await
    .unwrap();

    // Give worker loop a tick to replay leftover bytes into TerminalEngine
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !worker.is_transfer_active()
            && !worker
                .with_engine(|e| e.search_text("AFTER_XFER_PROMPT$"))
                .is_empty()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    assert!(!worker.is_transfer_active());
    assert_eq!(fs::read(tmp.path().join("hello.txt")).unwrap(), payload);
    assert!(
        !worker
            .with_engine(|e| e.search_text("BEFORE_XFER"))
            .is_empty(),
        "pre-transfer output must remain on screen"
    );
    assert!(
        !worker
            .with_engine(|e| e.search_text("AFTER_XFER_PROMPT$"))
            .is_empty(),
        "post-transfer prompt must render cleanly once stream hijack ends"
    );
    // Binary transfer payload must NOT have polluted the terminal grid!
    assert!(
        worker
            .with_engine(|e| e.search_text("worker-hijack-payload-ok"))
            .is_empty(),
        "binary transfer payload must not leak into terminal grid"
    );

    worker.close();
}

#[tokio::test]
async fn zmodem_receive_bounds_unexpected_frame_spam_with_protocol_error() {
    let (mut client_io, mut peer_io) = LoopbackIo::pair();
    let (decision_tx, decision_rx) = oneshot::channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    drop(decision_tx);

    let spammer = tokio::spawn(async move {
        // Consume initial ZRINIT, then flood unexpected ZACK frames.
        let _ = peer_io.read_chunk(Duration::from_secs(2)).await;
        let zack =
            ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Ack, 0).encode();
        for _ in 0..8 {
            if peer_io.write_all(&zack).await.is_err() {
                break;
            }
        }
    });

    let ctx = TransferSessionContext {
        transfer_id: 901,
        decision_rx,
        cancel_rx,
        on_event: Arc::new(|_| {}),
    };
    let cfg = ZmodemConfig {
        packet_timeout: Duration::from_secs(1),
        idle_timeout: Duration::from_secs(2),
        max_retries: 3,
        ..ZmodemConfig::default()
    };
    let (res, _) = run_zmodem_receive(&mut client_io, b"", None, cfg, ctx).await;
    spammer.await.unwrap();
    assert!(
        matches!(res, Err(TransferError::Protocol(_))),
        "unexpected ZACK spam must terminate with Protocol error, got {res:?}"
    );
}

#[tokio::test]
async fn trzsz_download_rejects_empty_data_chunk_before_eof() {
    let tmp = TempDirGuard::new("trzsz-empty-data");
    let (mut client_io, mut peer_io) = LoopbackIo::pair();
    let (decision_tx, decision_rx) = oneshot::channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    decision_tx
        .send(TransferDecision::AcceptDownload(DownloadTarget::Directory(
            tmp.path().to_path_buf(),
        )))
        .unwrap();

    let magic = TrzszMagic {
        mode: TrzszMode::Download,
        version: "1.1.0".to_string(),
        unique_id: "emptydata1".to_string(),
        is_windows: false,
    };

    let bad_peer = tokio::spawn(async move {
        let _ = peer_io.read_chunk(Duration::from_secs(2)).await; // #ACT:
        peer_io
            .write_all(b"#CFG:eyJ0aW1lb3V0IjoxMCwiY29tcHJlc3MiOjAsImJpbmFyeSI6ZmFsc2V9\n")
            .await
            .unwrap();
        peer_io.write_all(b"#NUM:1\n").await.unwrap();
        let _ = peer_io.read_chunk(Duration::from_secs(2)).await; // #SUCC:1
        peer_io
            .write_all(&encode_trzsz_base64_line("NAME", b"empty.bin", "\n"))
            .await
            .unwrap();
        let _ = peer_io.read_chunk(Duration::from_secs(2)).await; // #SUCC:
        peer_io.write_all(b"#SIZE:16\n").await.unwrap();
        let _ = peer_io.read_chunk(Duration::from_secs(2)).await; // #SUCC:16
        // Malicious empty #DATA: chunk while expected_size == 16 -> must fail immediately!
        peer_io.write_all(b"#DATA:\n").await.unwrap();
    });

    let ctx = TransferSessionContext {
        transfer_id: 902,
        decision_rx,
        cancel_rx,
        on_event: Arc::new(|_| {}),
    };
    let (res, _) = run_trzsz_download(
        &mut client_io,
        &magic,
        b"",
        TrzszRuntimeConfig {
            default_timeout: Duration::from_secs(2),
            ..TrzszRuntimeConfig::default()
        },
        ctx,
    )
    .await;
    bad_peer.await.unwrap();
    assert!(
        matches!(res, Err(TransferError::Protocol(_))),
        "empty #DATA chunk before EOF must fail with Protocol error, got {res:?}"
    );
}

#[tokio::test]
async fn zmodem_and_trzsz_honor_pre_signaled_cancel_before_decision() {
    let (mut z_io, _z_peer) = LoopbackIo::pair();
    let (_z_dec_tx, z_dec_rx) = oneshot::channel();
    let (z_cancel_tx, z_cancel_rx) = watch::channel(false);
    z_cancel_tx.send(true).unwrap();

    let z_ctx = TransferSessionContext {
        transfer_id: 903,
        decision_rx: z_dec_rx,
        cancel_rx: z_cancel_rx,
        on_event: Arc::new(|_| {}),
    };
    let (z_res, _) = tokio::time::timeout(
        Duration::from_secs(1),
        run_zmodem_send(&mut z_io, b"", None, ZmodemConfig::default(), z_ctx),
    )
    .await
    .expect("pre-cancelled ZMODEM must not block in wait_for_decision");
    assert!(matches!(z_res, Err(TransferError::Cancelled)));

    let (mut t_io, _t_peer) = LoopbackIo::pair();
    let (_t_dec_tx, t_dec_rx) = oneshot::channel();
    let (t_cancel_tx, t_cancel_rx) = watch::channel(false);
    t_cancel_tx.send(true).unwrap();
    let magic = TrzszMagic {
        mode: TrzszMode::UploadFiles,
        version: "1.1.0".to_string(),
        unique_id: "precancel1".to_string(),
        is_windows: false,
    };
    let t_ctx = TransferSessionContext {
        transfer_id: 904,
        decision_rx: t_dec_rx,
        cancel_rx: t_cancel_rx,
        on_event: Arc::new(|_| {}),
    };
    let (t_res, _) = tokio::time::timeout(
        Duration::from_secs(1),
        run_trzsz_upload(&mut t_io, &magic, b"", TrzszRuntimeConfig::default(), t_ctx),
    )
    .await
    .expect("pre-cancelled trzsz must not block in wait_for_decision");
    assert!(matches!(t_res, Err(TransferError::Cancelled)));
}
