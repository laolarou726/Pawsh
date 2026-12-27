//! Unit, loopback, corrupted-CRC NAK recovery, YMODEM path-traversal security, and
//! adversarial fuzz-entry tests for `xymodem.rs`.

use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, mpsc};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "pawsh-xymodem-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct DuplexSerialIo {
    rx: mpsc::Receiver<Vec<u8>>,
    tx: mpsc::Sender<Vec<u8>>,
    buf: VecDeque<u8>,
    corrupt_once: Option<Arc<AtomicBool>>,
}

impl DuplexSerialIo {
    fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::channel();
        let (b_tx, a_rx) = mpsc::channel();
        (
            Self {
                rx: a_rx,
                tx: a_tx,
                buf: VecDeque::new(),
                corrupt_once: None,
            },
            Self {
                rx: b_rx,
                tx: b_tx,
                buf: VecDeque::new(),
                corrupt_once: None,
            },
        )
    }
}

impl XyModemIo for DuplexSerialIo {
    fn read_byte(&mut self, timeout: Duration) -> Result<Option<u8>, XyModemError> {
        if let Some(b) = self.buf.pop_front() {
            return Ok(Some(b));
        }
        match self.rx.recv_timeout(timeout) {
            Ok(chunk) => {
                self.buf.extend(chunk);
                Ok(self.buf.pop_front())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(XyModemError::Closed),
        }
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), XyModemError> {
        let mut bytes = data.to_vec();
        if let Some(flag) = &self.corrupt_once
            && bytes.len() >= 132
            && flag.swap(false, Ordering::AcqRel)
        {
            bytes[40] ^= 0xFF;
        }
        self.tx.send(bytes).map_err(|_| XyModemError::Closed)
    }
}

fn fast_cfg() -> XyModemConfig {
    XyModemConfig {
        packet_timeout: Duration::from_millis(250),
        handshake_timeout: Duration::from_secs(3),
        max_retries: 6,
        fallback_to_checksum: false,
    }
}

#[test]
fn xmodem_checksum_and_crc_loopback_with_corrupted_crc_nak_recovery() {
    let tmp = TempDir::new("xmodem-loopback");
    for (proto, corrupt) in [
        (XyModemProtocol::XmodemChecksum, false),
        (XyModemProtocol::XmodemCrc, true),
        (XyModemProtocol::Xmodem1k, true),
    ] {
        let src = tmp.0.join(format!("src-{}.bin", proto.label()));
        let dst = tmp.0.join(format!("dst-{}.bin", proto.label()));
        let payload: Vec<u8> = (0u32..2560)
            .map(|i| u8::try_from((i * 29 + 3) % 256).unwrap())
            .collect();
        std::fs::write(&src, &payload).unwrap();

        let (mut s_io, mut r_io) = DuplexSerialIo::pair();
        if corrupt {
            s_io.corrupt_once = Some(Arc::new(AtomicBool::new(true)));
        }
        let cancel_s = Arc::new(AtomicBool::new(false));
        let cancel_r = Arc::new(AtomicBool::new(false));
        let dst_clone = dst.clone();
        let cfg = fast_cfg();

        let sender_handle = std::thread::spawn(move || {
            xymodem_send(&mut s_io, proto, &[src], cfg, &cancel_s, |_| {})
        });
        let recv_res = xymodem_receive(
            &mut r_io,
            proto,
            &SerialReceiveTarget::SingleFile(dst_clone),
            cfg,
            &cancel_r,
            |_| {},
        )
        .expect("receive must succeed even with corrupted CRC recovery");
        let send_res = sender_handle.join().unwrap().expect("send must succeed");

        assert_eq!(send_res.0, 1);
        assert_eq!(recv_res.0, 1);
        let got = std::fs::read(&dst).unwrap();
        assert_eq!(&got[..payload.len()], payload.as_slice());
    }
}

#[test]
fn ymodem_batch_loopback_preserves_exact_sizes_and_rejects_traversal() {
    let tmp = TempDir::new("ymodem-batch");
    let src_dir = tmp.0.join("src");
    let dst_dir = tmp.0.join("dst");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&dst_dir).unwrap();

    let f1 = src_dir.join("boot.bin");
    let f2 = src_dir.join("config.json");
    let data1: Vec<u8> = (0u32..1337)
        .map(|i| u8::try_from(i % 251).unwrap())
        .collect();
    let data2 = b"{\"baud\":115200,\"ymodem\":true}".to_vec();
    std::fs::write(&f1, &data1).unwrap();
    std::fs::write(&f2, &data2).unwrap();

    let (mut s_io, mut r_io) = DuplexSerialIo::pair();
    s_io.corrupt_once = Some(Arc::new(AtomicBool::new(true)));
    let cancel_s = Arc::new(AtomicBool::new(false));
    let cancel_r = Arc::new(AtomicBool::new(false));
    let cfg = fast_cfg();
    let files = vec![f1, f2];
    let dst_clone = dst_dir.clone();

    let sender_handle = std::thread::spawn(move || {
        xymodem_send(
            &mut s_io,
            XyModemProtocol::Ymodem,
            &files,
            cfg,
            &cancel_s,
            |_| {},
        )
    });
    let (rx_files, rx_bytes) = xymodem_receive(
        &mut r_io,
        XyModemProtocol::Ymodem,
        &SerialReceiveTarget::Directory(dst_clone),
        cfg,
        &cancel_r,
        |_| {},
    )
    .expect("YMODEM batch receive must succeed");
    let (tx_files, tx_bytes) = sender_handle.join().unwrap().unwrap();

    assert_eq!(tx_files, 2);
    assert_eq!(rx_files, 2);
    assert_eq!(tx_bytes, (data1.len() + data2.len()) as u64);
    assert_eq!(rx_bytes, (data1.len() + data2.len()) as u64);
    assert_eq!(std::fs::read(dst_dir.join("boot.bin")).unwrap(), data1);
    assert_eq!(std::fs::read(dst_dir.join("config.json")).unwrap(), data2);

    // Path traversal in Block 0 MUST be rejected before opening any file!
    let (mut evil_tx, mut victim_rx) = DuplexSerialIo::pair();
    let evil_dir = tmp.0.join("victim");
    let cancel_v = Arc::new(AtomicBool::new(false));
    let evil_thread = std::thread::spawn(move || {
        let _ = evil_tx.read_byte(Duration::from_secs(2));
        let evil_b0 = build_ymodem_block0("../../etc/passwd", 12);
        let _ = evil_tx.write_all(&evil_b0);
        let c1 = evil_tx.read_byte(Duration::from_secs(2)).unwrap();
        let c2 = evil_tx.read_byte(Duration::from_secs(2)).unwrap();
        assert_eq!((c1, c2), (Some(CAN), Some(CAN)));
    });
    let err = xymodem_receive(
        &mut victim_rx,
        XyModemProtocol::Ymodem,
        &SerialReceiveTarget::Directory(evil_dir),
        cfg,
        &cancel_v,
        |_| {},
    )
    .unwrap_err();
    evil_thread.join().unwrap();
    assert!(matches!(err, XyModemError::UnsafeFilename(_)));
}

#[test]
fn fuzz_decode_xymodem_block_is_panic_free_on_adversarial_inputs() {
    assert_eq!(crc16_xmodem(b"123456789"), 0x31C3);
    let valid_128 = encode_xymodem_block(1, b"hello", false, true, SUB_PAD);
    let dec = fuzz_decode_xymodem_block(&valid_128).unwrap();
    assert_eq!(dec.block_num, 1);
    assert!(!dec.is_1k);
    assert!(dec.used_crc16);

    let valid_chk = encode_xymodem_block(2, b"world", false, false, SUB_PAD);
    let dec_chk = fuzz_decode_xymodem_block(&valid_chk).unwrap();
    assert_eq!(dec_chk.block_num, 2);
    assert!(!dec_chk.used_crc16);

    let valid_1k = encode_xymodem_block(3, &[0xAB; 1024], true, true, SUB_PAD);
    let dec_1k = fuzz_decode_xymodem_block(&valid_1k).unwrap();
    assert!(dec_1k.is_1k);
    assert!(dec_1k.used_crc16);

    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    for idx in 0..1_000usize {
        let len = (idx % 1100) + 1;
        let mut buf = Vec::with_capacity(len);
        for _ in 0..len {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            buf.push((seed >> 56) as u8);
        }
        if idx % 2 == 0 {
            buf[0] = if idx % 4 == 0 { SOH } else { STX };
            if buf.len() >= 3 {
                buf[2] = 255u8.wrapping_sub(buf[1]);
            }
        }
        let _ = fuzz_decode_xymodem_block(&buf);
    }
}

#[test]
fn xmodem_crc_sender_falls_back_to_checksum_when_receiver_sends_nak() {
    let tmp = TempDir::new("xmodem-crc-nak-fallback");
    let src = tmp.0.join("legacy.bin");
    let dst = tmp.0.join("legacy.out");
    let payload: Vec<u8> = (0..384u32)
        .map(|i| u8::try_from((i * 17 + 5) % 256).unwrap())
        .collect();
    std::fs::write(&src, &payload).unwrap();

    let (mut tx_io, mut rx_io) = DuplexSerialIo::pair();
    let cfg = XyModemConfig {
        handshake_timeout: Duration::from_secs(2),
        packet_timeout: Duration::from_secs(1),
        max_retries: 4,
        ..XyModemConfig::default()
    };
    let cancel_s = Arc::new(AtomicBool::new(false));
    let cancel_r = Arc::new(AtomicBool::new(false));
    let sender = std::thread::spawn(move || {
        xymodem_send(
            &mut tx_io,
            XyModemProtocol::XmodemCrc,
            &[src],
            cfg,
            &cancel_s,
            |_| {},
        )
    });

    // Checksum-only receiver initiates with NAK (not 'C'); XmodemCrc sender must fall back to
    // 1-byte arithmetic checksum blocks!
    let (rx_files, rx_bytes) = xymodem_receive(
        &mut rx_io,
        XyModemProtocol::XmodemChecksum,
        &SerialReceiveTarget::SingleFile(dst.clone()),
        cfg,
        &cancel_r,
        |_| {},
    )
    .expect("XmodemCrc sender must interoperate cleanly with XmodemChecksum (NAK) receiver");
    let (tx_files, tx_bytes) = sender.join().unwrap().unwrap();

    assert_eq!((tx_files, rx_files), (1, 1));
    assert_eq!(tx_bytes, payload.len() as u64);
    assert_eq!(rx_bytes, payload.len() as u64);
    assert_eq!(std::fs::read(&dst).unwrap(), payload);
}
