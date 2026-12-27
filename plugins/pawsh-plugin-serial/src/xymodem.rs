//! Pure-Rust **XMODEM** (128-byte checksum & CRC-16 `'C'`), **XMODEM-1K** (1024-byte `STX`
//! CRC-16), and **YMODEM** (batch header Block 0 with filename/size, 128/1024-byte CRC-16 blocks,
//! empty Block 0 terminator, strict filename sanitization) file transfer protocols for
//! `pawsh.serial`.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use thiserror::Error;

// ---------------------------------------------------------------------------
// Protocol Control Bytes & Constants
// ---------------------------------------------------------------------------

/// Start of 128-byte block header.
pub const SOH: u8 = 0x01;
/// Start of 1024-byte block header (XMODEM-1K / YMODEM).
pub const STX: u8 = 0x02;
/// End of Transmission.
pub const EOT: u8 = 0x04;
/// Positive acknowledgement.
pub const ACK: u8 = 0x06;
/// Negative acknowledgement (also initiates 8-bit checksum XMODEM receive).
pub const NAK: u8 = 0x15;
/// Cancel transfer byte (transmitted twice `[CAN, CAN]` to abort cleanly).
pub const CAN: u8 = 0x18;
/// ASCII `'C'` (0x43) initiating CRC-16 XMODEM / XMODEM-1K / YMODEM receive.
pub const CRC_REQ: u8 = b'C';
/// CP/M EOF padding byte (`0x1A`) filling short final data blocks.
pub const SUB_PAD: u8 = 0x1A;

/// Standard 128-byte block payload size.
pub const BLOCK_SIZE_128: usize = 128;
/// Standard 1024-byte block payload size.
pub const BLOCK_SIZE_1024: usize = 1024;
/// Maximum files accepted in a single YMODEM batch receive.
pub const MAX_YMODEM_BATCH_FILES: usize = 10_000;
/// Maximum filename bytes allowed in a YMODEM Block 0 header.
pub const MAX_YMODEM_FILENAME_BYTES: usize = 255;

/// Supported serial file transfer protocols.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum XyModemProtocol {
    /// 128-byte `SOH` blocks with 8-bit additive checksum (`NAK`-initiated).
    XmodemChecksum,
    /// 128-byte `SOH` blocks with CRC-16/XMODEM (`'C'`-initiated).
    #[default]
    XmodemCrc,
    /// 1024-byte `STX` blocks with CRC-16/XMODEM (`'C'`-initiated).
    Xmodem1k,
    /// YMODEM batch (Block 0 filename + size, 1024/128-byte CRC-16 blocks, empty Block 0 end).
    Ymodem,
}

impl XyModemProtocol {
    /// Short protocol label for toolbar controls and badges.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::XmodemChecksum => "XMODEM",
            Self::XmodemCrc => "XMODEM-CRC",
            Self::Xmodem1k => "XMODEM-1K",
            Self::Ymodem => "YMODEM",
        }
    }

    /// Returns `true` when this protocol transfers a batch of files into a target directory.
    #[inline]
    #[must_use]
    pub const fn is_batch(self) -> bool {
        matches!(self, Self::Ymodem)
    }

    /// Cycles through the 3 user-facing serial transfer protocols (`XMODEM-CRC` -> `XMODEM-1K` -> `YMODEM`).
    #[must_use]
    pub const fn next_ui_protocol(self) -> Self {
        match self {
            Self::XmodemChecksum | Self::XmodemCrc => Self::Xmodem1k,
            Self::Xmodem1k => Self::Ymodem,
            Self::Ymodem => Self::XmodemCrc,
        }
    }
}

/// Direction of a serial X/YMODEM transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SerialTransferDirection {
    Send,
    Receive,
}

/// Destination for a serial receive operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SerialReceiveTarget {
    /// Single target file path (used by XMODEM and XMODEM-1K).
    SingleFile(PathBuf),
    /// Destination directory where YMODEM batch files are saved with sanitized filenames.
    Directory(PathBuf),
}

/// Live progress snapshot published to the serial toolbar UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialTransferProgress {
    pub protocol: XyModemProtocol,
    pub direction: SerialTransferDirection,
    pub file_name: String,
    pub file_index: usize,
    pub total_files: usize,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub speed_bytes_per_sec: u64,
    pub eta_ms: Option<u64>,
    pub retries: usize,
}

/// Final outcome of a completed, cancelled, or failed serial file transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SerialTransferOutcome {
    Completed {
        protocol: XyModemProtocol,
        direction: SerialTransferDirection,
        files: usize,
        bytes: u64,
    },
    Cancelled {
        protocol: XyModemProtocol,
        direction: SerialTransferDirection,
    },
    Failed {
        protocol: XyModemProtocol,
        direction: SerialTransferDirection,
        error: String,
    },
}

/// Errors produced by pure-Rust XMODEM / XMODEM-1K / YMODEM transfers.
#[derive(Debug, Error)]
pub enum XyModemError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("transfer cancelled")]
    Cancelled,
    #[error("transfer timed out: {0}")]
    Timeout(String),
    #[error("maximum retries exceeded ({0})")]
    MaxRetries(usize),
    #[error("unsafe YMODEM filename rejected: {0}")]
    UnsafeFilename(String),
    #[error("serial link closed")]
    Closed,
}

/// Runtime timeouts and retry limits for XMODEM / XMODEM-1K / YMODEM transfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XyModemConfig {
    pub packet_timeout: Duration,
    pub handshake_timeout: Duration,
    pub max_retries: usize,
    pub fallback_to_checksum: bool,
}

impl Default for XyModemConfig {
    fn default() -> Self {
        Self {
            packet_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(30),
            max_retries: 10,
            fallback_to_checksum: false,
        }
    }
}

/// Blocking byte-oriented transport abstraction used by X/YMODEM background worker threads
/// and deterministic in-memory loopback unit tests.
pub trait XyModemIo {
    /// Reads one byte before `timeout` elapses, returning `Ok(None)` on timeout.
    fn read_byte(&mut self, timeout: Duration) -> Result<Option<u8>, XyModemError>;

    /// Reads `buf.len()` bytes before `timeout` elapses, returning `Ok(true)` if all bytes arrived
    /// or `Ok(false)` on timeout.
    fn read_exact(&mut self, buf: &mut [u8], timeout: Duration) -> Result<bool, XyModemError> {
        let deadline = Instant::now() + timeout;
        let mut filled = 0usize;
        while filled < buf.len() {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(false);
            };
            match self.read_byte(remaining)? {
                Some(b) => {
                    buf[filled] = b;
                    filled += 1;
                }
                None => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Writes all bytes in `data` to the serial peer.
    fn write_all(&mut self, data: &[u8]) -> Result<(), XyModemError>;

    /// Discards any pending unread noise bytes on the receive buffer after a framing error.
    fn drain_input(&mut self) {
        while let Ok(Some(_)) = self.read_byte(Duration::from_millis(5)) {}
    }
}

// ---------------------------------------------------------------------------
// CRC-16/XMODEM & 8-bit Checksum
// ---------------------------------------------------------------------------

const CRC16_TABLE: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0u16;
    while i < 256 {
        let mut crc = i << 8;
        let mut bit = 0usize;
        while bit < 8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
            bit += 1;
        }
        table[i as usize] = crc;
        i += 1;
    }
    table
};

/// Computes CRC-16/XMODEM (poly `0x1021`, init `0x0000`, big-endian) over `data`.
#[must_use]
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        let idx = (crc.to_be_bytes()[0] ^ b) as usize;
        crc = (crc << 8) ^ CRC16_TABLE[idx];
    }
    crc
}

/// Computes the classic 8-bit additive XMODEM checksum (sum of all bytes mod 256).
#[must_use]
pub fn checksum8(data: &[u8]) -> u8 {
    let mut sum = 0u8;
    for &b in data {
        sum = sum.wrapping_add(b);
    }
    sum
}

/// Transmits the standard 2-byte cancel sequence (`[CAN, CAN]`) to abort cleanly.
pub fn send_cancel<IO: XyModemIo>(io: &mut IO) {
    let _ = io.write_all(&[CAN, CAN]);
}

// ---------------------------------------------------------------------------
// Strict YMODEM Block 0 Filename Sanitization
// ---------------------------------------------------------------------------

fn is_windows_reserved_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Strictly validates a received YMODEM Block 0 filename, rejecting path traversal (`..`, `.`),
/// path separators (`/` and `\`), Windows drive qualifiers (`:`), NULs, control chars,
/// trailing dots/spaces, and Windows reserved device names.
pub fn sanitize_ymodem_filename(raw: &str) -> Result<String, XyModemError> {
    if raw.is_empty() {
        return Err(XyModemError::UnsafeFilename("empty filename".to_string()));
    }
    if raw.len() > MAX_YMODEM_FILENAME_BYTES {
        return Err(XyModemError::UnsafeFilename(format!(
            "filename exceeds {MAX_YMODEM_FILENAME_BYTES} bytes"
        )));
    }
    if raw.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7F) {
        return Err(XyModemError::UnsafeFilename(
            "filename contains NUL or control characters".to_string(),
        ));
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains(':') {
        return Err(XyModemError::UnsafeFilename(format!(
            "path separator or drive letter rejected: {raw}"
        )));
    }
    if raw == "." || raw == ".." {
        return Err(XyModemError::UnsafeFilename(format!(
            "directory traversal segment rejected: {raw}"
        )));
    }
    if raw.ends_with('.') || raw.ends_with(' ') {
        return Err(XyModemError::UnsafeFilename(format!(
            "trailing dot or space rejected: {raw}"
        )));
    }
    if is_windows_reserved_device(raw) {
        return Err(XyModemError::UnsafeFilename(format!(
            "reserved device filename rejected: {raw}"
        )));
    }
    Ok(raw.to_string())
}

fn resolve_safe_ymodem_path(dest_dir: &Path, clean_name: &str) -> Result<PathBuf, XyModemError> {
    let dest = dest_dir.join(clean_name);
    match std::fs::symlink_metadata(&dest) {
        Ok(meta) if meta.file_type().is_symlink() => Err(XyModemError::UnsafeFilename(format!(
            "refusing to write through symlink: {}",
            dest.display()
        ))),
        Ok(_) => Ok(dest),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(dest),
        Err(err) => Err(XyModemError::Io(err)),
    }
}

// ---------------------------------------------------------------------------
// Block Encoding, Block 0 Metadata & Fuzz-Entry Decoder
// ---------------------------------------------------------------------------

/// Decoded XMODEM / XMODEM-1K / YMODEM wire block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XyModemBlock {
    pub block_num: u8,
    pub is_1k: bool,
    pub used_crc16: bool,
    pub data: Vec<u8>,
}

/// Parsed YMODEM Block 0 metadata (`filename\0size [mtime ...]\0`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YmodemHeaderMeta {
    pub raw_name: String,
    pub size: Option<u64>,
}

/// Encodes a single `SOH` (128B) or `STX` (1024B) block with 8-bit checksum or CRC-16.
#[must_use]
pub fn encode_xymodem_block(
    block_num: u8,
    payload: &[u8],
    use_1k: bool,
    use_crc16: bool,
    pad_byte: u8,
) -> Vec<u8> {
    let block_len = if use_1k {
        BLOCK_SIZE_1024
    } else {
        BLOCK_SIZE_128
    };
    let trailer_len = if use_crc16 { 2 } else { 1 };
    let mut out = Vec::with_capacity(3 + block_len + trailer_len);
    out.push(if use_1k { STX } else { SOH });
    out.push(block_num);
    out.push(255u8.wrapping_sub(block_num));

    let copy_len = payload.len().min(block_len);
    out.extend_from_slice(&payload[..copy_len]);
    out.resize(3 + block_len, pad_byte);

    let body = &out[3..3 + block_len];
    if use_crc16 {
        let crc = crc16_xmodem(body);
        out.extend_from_slice(&crc.to_be_bytes());
    } else {
        out.push(checksum8(body));
    }
    out
}

/// Builds a YMODEM Block 0 payload (`"{name}\0{size}\0"` zero-padded to 128 or 1024 bytes).
#[must_use]
pub fn build_ymodem_block0(file_name: &str, size: u64) -> Vec<u8> {
    let mut meta = Vec::with_capacity(file_name.len() + 32);
    meta.extend_from_slice(file_name.as_bytes());
    meta.push(0);
    meta.extend_from_slice(size.to_string().as_bytes());
    meta.push(0);
    let use_1k = meta.len() > BLOCK_SIZE_128;
    encode_xymodem_block(0, &meta, use_1k, true, 0x00)
}

/// Builds the empty 128-byte YMODEM batch-terminator Block 0 (`0x00` × 128, CRC-16).
#[must_use]
pub fn build_ymodem_empty_block0() -> Vec<u8> {
    encode_xymodem_block(0, &[], false, true, 0x00)
}

/// Parses YMODEM Block 0 payload into `Ok(None)` for the empty batch terminator, or
/// `Ok(Some(YmodemHeaderMeta))` for a file entry.
pub fn parse_ymodem_block0(payload: &[u8]) -> Result<Option<YmodemHeaderMeta>, XyModemError> {
    if payload.is_empty() || payload[0] == 0 {
        return Ok(None);
    }
    let nul = payload
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(payload.len());
    let raw_name = std::str::from_utf8(&payload[..nul])
        .map_err(|_| XyModemError::UnsafeFilename("non-UTF-8 YMODEM filename".to_string()))?
        .to_string();

    let mut size = None;
    if nul + 1 < payload.len() {
        let rest_end = payload[nul + 1..]
            .iter()
            .position(|&b| b == 0)
            .map_or(payload.len(), |off| nul + 1 + off);
        if let Ok(meta_str) = std::str::from_utf8(&payload[nul + 1..rest_end])
            && let Some(first_tok) = meta_str.split_whitespace().next()
        {
            size = first_tok.parse::<u64>().ok();
        }
    }

    Ok(Some(YmodemHeaderMeta { raw_name, size }))
}

/// Fuzz-ready pure decoder for a single XMODEM / XMODEM-1K / YMODEM wire block.
///
/// Validates `SOH`/`STX` marker, block number complement (`blk ^ inv == 0xFF`), CRC-16 first
/// then 8-bit checksum fallback, and parses Block 0 metadata when `block_num == 0`.
/// Guarantees zero panics and bounded allocations on arbitrary untrusted wire inputs.
#[must_use]
pub fn fuzz_decode_xymodem_block(input: &[u8]) -> Option<XyModemBlock> {
    if input.len() < 3 {
        return None;
    }
    let (is_1k, block_len) = match input[0] {
        SOH => (false, BLOCK_SIZE_128),
        STX => (true, BLOCK_SIZE_1024),
        _ => return None,
    };
    let blk = input[1];
    let inv = input[2];
    if blk.wrapping_add(inv) != 0xFF {
        return None;
    }
    if input.len() < 3 + block_len + 1 {
        return None;
    }
    let body = &input[3..3 + block_len];

    // Prefer CRC-16 when at least 2 trailer bytes are present and match.
    if input.len() >= 3 + block_len + 2 {
        let expected_crc = u16::from_be_bytes([input[3 + block_len], input[3 + block_len + 1]]);
        if crc16_xmodem(body) == expected_crc {
            if blk == 0
                && let Ok(Some(meta)) = parse_ymodem_block0(body)
            {
                let _ = sanitize_ymodem_filename(&meta.raw_name);
            }
            return Some(XyModemBlock {
                block_num: blk,
                is_1k,
                used_crc16: true,
                data: body.to_vec(),
            });
        }
    }

    // Check 8-bit checksum mode.
    let expected_sum = input[3 + block_len];
    if checksum8(body) == expected_sum {
        return Some(XyModemBlock {
            block_num: blk,
            is_1k,
            used_crc16: false,
            data: body.to_vec(),
        });
    }

    None
}

// ---------------------------------------------------------------------------
// Progress & Speed Tracking Helper
// ---------------------------------------------------------------------------

struct ProgressTracker {
    started_at: Instant,
    last_emit: Option<Instant>,
}

impl ProgressTracker {
    fn new() -> Self {
        Self {
            started_at: Instant::now(),
            last_emit: None,
        }
    }

    fn compute_rate_eta(
        &self,
        now: Instant,
        transferred: u64,
        total: Option<u64>,
    ) -> (u64, Option<u64>) {
        let elapsed = now.saturating_duration_since(self.started_at);
        let speed = if elapsed >= Duration::from_millis(20) && transferred > 0 {
            let ms = elapsed.as_millis().max(1);
            u64::try_from(u128::from(transferred).saturating_mul(1_000) / ms).unwrap_or(u64::MAX)
        } else {
            0
        };
        let eta = total.and_then(|tot| {
            let rem = tot.saturating_sub(transferred);
            if rem == 0 {
                return Some(0);
            }
            if speed == 0 {
                return None;
            }
            let ms = u128::from(rem).saturating_mul(1_000) / u128::from(speed);
            u64::try_from(ms).ok().filter(|&v| v < 31_536_000_000)
        });
        (speed, eta)
    }

    fn should_emit(&mut self, now: Instant, force: bool) -> bool {
        if force
            || self
                .last_emit
                .is_none_or(|prev| now.saturating_duration_since(prev) >= Duration::from_millis(60))
        {
            self.last_emit = Some(now);
            true
        } else {
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust Send State Machine (XMODEM, XMODEM-1K, YMODEM)
// ---------------------------------------------------------------------------

/// Sends one or more files over `io` using XMODEM (checksum or CRC), XMODEM-1K, or YMODEM.
pub fn xymodem_send<IO, F>(
    io: &mut IO,
    protocol: XyModemProtocol,
    paths: &[PathBuf],
    config: XyModemConfig,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    if paths.is_empty() {
        return Err(XyModemError::Protocol(
            "no files selected to send".to_string(),
        ));
    }
    let files_to_send: Vec<&PathBuf> = if protocol.is_batch() {
        paths.iter().collect()
    } else {
        paths.iter().take(1).collect()
    };

    let res = match protocol {
        XyModemProtocol::Ymodem => {
            send_ymodem_batch(io, &files_to_send, config, cancel, &mut on_progress)
        }
        XyModemProtocol::XmodemChecksum
        | XyModemProtocol::XmodemCrc
        | XyModemProtocol::Xmodem1k => send_xmodem_single(
            io,
            protocol,
            files_to_send[0],
            config,
            cancel,
            &mut on_progress,
        ),
    };

    if matches!(res, Err(XyModemError::Cancelled)) {
        send_cancel(io);
    }
    res
}

fn wait_for_start_signal<IO: XyModemIo>(
    io: &mut IO,
    allow_nak_checksum: bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<bool, XyModemError> {
    let deadline = Instant::now() + timeout;
    let mut can_count = 0usize;

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(XyModemError::Timeout(
                "timed out waiting for receiver start signal ('C' or NAK)".to_string(),
            ));
        };
        let step = remaining.min(Duration::from_millis(100));
        match io.read_byte(step)? {
            Some(CRC_REQ) => return Ok(true),
            Some(NAK) if allow_nak_checksum => return Ok(false),
            Some(CAN) => {
                can_count += 1;
                if can_count >= 2 {
                    return Err(XyModemError::Cancelled);
                }
            }
            Some(_) => {
                can_count = 0;
            }
            None => {}
        }
    }
}

fn send_block_with_retries<IO: XyModemIo>(
    io: &mut IO,
    block_bytes: &[u8],
    config: XyModemConfig,
    cancel: &AtomicBool,
    retry_counter: &mut usize,
) -> Result<(), XyModemError> {
    let mut attempts = 0usize;
    let mut can_count = 0usize;

    while attempts <= config.max_retries {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        io.write_all(block_bytes)?;

        let deadline = Instant::now() + config.packet_timeout;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(XyModemError::Cancelled);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break; // Packet ACK timed out -> retransmit block.
            };
            let step = remaining.min(Duration::from_millis(100));
            match io.read_byte(step)? {
                Some(ACK) => return Ok(()),
                Some(NAK) => {
                    *retry_counter += 1;
                    break;
                }
                Some(CAN) => {
                    can_count += 1;
                    if can_count >= 2 {
                        return Err(XyModemError::Cancelled);
                    }
                }
                Some(_) => {
                    can_count = 0;
                }
                None => {}
            }
        }
        attempts += 1;
    }

    Err(XyModemError::MaxRetries(config.max_retries))
}

fn send_eot_with_retries<IO: XyModemIo>(
    io: &mut IO,
    config: XyModemConfig,
    cancel: &AtomicBool,
) -> Result<(), XyModemError> {
    let mut attempts = 0usize;
    let mut can_count = 0usize;
    while attempts <= config.max_retries {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        io.write_all(&[EOT])?;
        let deadline = Instant::now() + config.packet_timeout;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(XyModemError::Cancelled);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let step = remaining.min(Duration::from_millis(100));
            match io.read_byte(step)? {
                Some(ACK) => return Ok(()),
                Some(NAK) => break, // YMODEM or XMODEM NAK on first EOT -> send EOT again.
                Some(CAN) => {
                    can_count += 1;
                    if can_count >= 2 {
                        return Err(XyModemError::Cancelled);
                    }
                }
                Some(_) => {
                    can_count = 0;
                }
                None => {}
            }
        }
        attempts += 1;
    }
    Err(XyModemError::MaxRetries(config.max_retries))
}

fn send_xmodem_single<IO, F>(
    io: &mut IO,
    protocol: XyModemProtocol,
    path: &Path,
    config: XyModemConfig,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    let meta = std::fs::metadata(path)?;
    let total_bytes = meta.len();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let mut file = File::open(path)?;

    let allow_nak = !matches!(protocol, XyModemProtocol::Xmodem1k);
    let negotiated_crc = wait_for_start_signal(io, allow_nak, config.handshake_timeout, cancel)?;
    let use_crc16 = negotiated_crc;
    let prefer_1k = matches!(protocol, XyModemProtocol::Xmodem1k);

    let mut tracker = ProgressTracker::new();
    let mut retries = 0usize;
    let mut sent_bytes = 0u64;
    let mut block_num = 1u8;
    let mut buf = vec![
        0u8;
        if prefer_1k {
            BLOCK_SIZE_1024
        } else {
            BLOCK_SIZE_128
        }
    ];

    on_progress(SerialTransferProgress {
        protocol,
        direction: SerialTransferDirection::Send,
        file_name: file_name.clone(),
        file_index: 1,
        total_files: 1,
        bytes_transferred: 0,
        total_bytes: Some(total_bytes),
        speed_bytes_per_sec: 0,
        eta_ms: None,
        retries: 0,
    });

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        let n = read_full_chunk(&mut file, &mut buf)?;
        if n == 0 {
            break;
        }
        let use_1k = prefer_1k && n > BLOCK_SIZE_128;
        let frame = encode_xymodem_block(block_num, &buf[..n], use_1k, use_crc16, SUB_PAD);
        send_block_with_retries(io, &frame, config, cancel, &mut retries)?;

        sent_bytes = sent_bytes.saturating_add(n as u64);
        block_num = block_num.wrapping_add(1);
        let now = Instant::now();
        let is_done = sent_bytes >= total_bytes;
        if tracker.should_emit(now, is_done) {
            let (speed, eta) = tracker.compute_rate_eta(now, sent_bytes, Some(total_bytes));
            on_progress(SerialTransferProgress {
                protocol,
                direction: SerialTransferDirection::Send,
                file_name: file_name.clone(),
                file_index: 1,
                total_files: 1,
                bytes_transferred: sent_bytes,
                total_bytes: Some(total_bytes),
                speed_bytes_per_sec: speed,
                eta_ms: eta,
                retries,
            });
        }
    }

    send_eot_with_retries(io, config, cancel)?;
    Ok((1, sent_bytes))
}

fn send_ymodem_batch<IO, F>(
    io: &mut IO,
    paths: &[&PathBuf],
    config: XyModemConfig,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    let total_files = paths.len();
    let mut files_sent = 0usize;
    let mut total_bytes_sent = 0u64;
    let mut buf = vec![0u8; BLOCK_SIZE_1024];

    for (idx, path) in paths.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        let meta = std::fs::metadata(path)?;
        let file_len = meta.len();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let mut file = File::open(path)?;

        // 1. Wait for receiver `'C'` and transmit Block 0 metadata.
        let _ = wait_for_start_signal(io, false, config.handshake_timeout, cancel)?;
        let mut retries = 0usize;
        let block0 = build_ymodem_block0(&file_name, file_len);
        send_block_with_retries(io, &block0, config, cancel, &mut retries)?;

        // 2. Wait for second `'C'` requesting data blocks.
        let _ = wait_for_start_signal(io, false, config.handshake_timeout, cancel)?;

        let mut tracker = ProgressTracker::new();
        let mut sent = 0u64;
        let mut block_num = 1u8;

        on_progress(SerialTransferProgress {
            protocol: XyModemProtocol::Ymodem,
            direction: SerialTransferDirection::Send,
            file_name: file_name.clone(),
            file_index: idx + 1,
            total_files,
            bytes_transferred: 0,
            total_bytes: Some(file_len),
            speed_bytes_per_sec: 0,
            eta_ms: None,
            retries,
        });

        while sent < file_len {
            if cancel.load(Ordering::Acquire) {
                return Err(XyModemError::Cancelled);
            }
            let n = read_full_chunk(&mut file, &mut buf)?;
            if n == 0 {
                break;
            }
            let use_1k = n > BLOCK_SIZE_128;
            let frame = encode_xymodem_block(block_num, &buf[..n], use_1k, true, SUB_PAD);
            send_block_with_retries(io, &frame, config, cancel, &mut retries)?;

            sent = sent.saturating_add(n as u64);
            block_num = block_num.wrapping_add(1);
            let now = Instant::now();
            let done = sent >= file_len;
            if tracker.should_emit(now, done) {
                let (speed, eta) = tracker.compute_rate_eta(now, sent, Some(file_len));
                on_progress(SerialTransferProgress {
                    protocol: XyModemProtocol::Ymodem,
                    direction: SerialTransferDirection::Send,
                    file_name: file_name.clone(),
                    file_index: idx + 1,
                    total_files,
                    bytes_transferred: sent,
                    total_bytes: Some(file_len),
                    speed_bytes_per_sec: speed,
                    eta_ms: eta,
                    retries,
                });
            }
        }

        // 3. Terminate file with EOT.
        send_eot_with_retries(io, config, cancel)?;
        files_sent += 1;
        total_bytes_sent = total_bytes_sent.saturating_add(sent);
    }

    // 4. Send empty Block 0 batch terminator after receiver's final `'C'`.
    let _ = wait_for_start_signal(io, false, config.handshake_timeout, cancel)?;
    let mut end_retries = 0usize;
    let empty_b0 = build_ymodem_empty_block0();
    send_block_with_retries(io, &empty_b0, config, cancel, &mut end_retries)?;

    Ok((files_sent, total_bytes_sent))
}

fn read_full_chunk(file: &mut File, buf: &mut [u8]) -> Result<usize, std::io::Error> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

// ---------------------------------------------------------------------------
// Pure-Rust Receive State Machine (XMODEM, XMODEM-1K, YMODEM)
// ---------------------------------------------------------------------------

enum BlockReadResult {
    Block { block_num: u8, payload: Vec<u8> },
    Eot,
    Cancelled,
    BadBlock,
    Timeout,
}

fn read_one_block<IO: XyModemIo>(
    io: &mut IO,
    use_crc16: bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<BlockReadResult, XyModemError> {
    let deadline = Instant::now() + timeout;
    let mut can_count = 0usize;

    let marker = loop {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(BlockReadResult::Timeout);
        };
        let step = remaining.min(Duration::from_millis(100));
        match io.read_byte(step)? {
            Some(SOH) => break SOH,
            Some(STX) => break STX,
            Some(EOT) => return Ok(BlockReadResult::Eot),
            Some(CAN) => {
                can_count += 1;
                if can_count >= 2 {
                    return Ok(BlockReadResult::Cancelled);
                }
            }
            Some(_) => {
                can_count = 0;
            }
            None => {}
        }
    };

    let block_len = if marker == STX {
        BLOCK_SIZE_1024
    } else {
        BLOCK_SIZE_128
    };
    let trailer_len = if use_crc16 { 2 } else { 1 };
    let mut rest = vec![0u8; 2 + block_len + trailer_len];
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .unwrap_or_else(|| Duration::from_millis(250));
    if !io.read_exact(&mut rest, remaining)? {
        return Ok(BlockReadResult::Timeout);
    }

    let blk = rest[0];
    let inv = rest[1];
    if blk.wrapping_add(inv) != 0xFF {
        io.drain_input();
        return Ok(BlockReadResult::BadBlock);
    }

    let payload = &rest[2..2 + block_len];
    let valid = if use_crc16 {
        let expected = u16::from_be_bytes([rest[2 + block_len], rest[2 + block_len + 1]]);
        crc16_xmodem(payload) == expected
    } else {
        checksum8(payload) == rest[2 + block_len]
    };

    if !valid {
        io.drain_input();
        return Ok(BlockReadResult::BadBlock);
    }

    Ok(BlockReadResult::Block {
        block_num: blk,
        payload: payload.to_vec(),
    })
}

/// Receives one file (XMODEM / XMODEM-1K) or a batch of files (YMODEM) over `io`.
pub fn xymodem_receive<IO, F>(
    io: &mut IO,
    protocol: XyModemProtocol,
    target: &SerialReceiveTarget,
    config: XyModemConfig,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    let res = match protocol {
        XyModemProtocol::Ymodem => {
            let dest_dir = match target {
                SerialReceiveTarget::Directory(d) => d.as_path(),
                SerialReceiveTarget::SingleFile(p) => p.parent().unwrap_or_else(|| Path::new(".")),
            };
            receive_ymodem_batch(io, dest_dir, config, cancel, &mut on_progress)
        }
        XyModemProtocol::XmodemChecksum
        | XyModemProtocol::XmodemCrc
        | XyModemProtocol::Xmodem1k => {
            let dest_file = match target {
                SerialReceiveTarget::SingleFile(p) => p.clone(),
                SerialReceiveTarget::Directory(d) => d.join("xmodem_received.bin"),
            };
            receive_xmodem_single(io, protocol, &dest_file, config, cancel, &mut on_progress)
        }
    };

    if matches!(
        res,
        Err(XyModemError::Cancelled | XyModemError::UnsafeFilename(_))
    ) {
        send_cancel(io);
    }
    res
}

fn receive_xmodem_single<IO, F>(
    io: &mut IO,
    protocol: XyModemProtocol,
    dest_path: &Path,
    config: XyModemConfig,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    if let Ok(meta) = std::fs::symlink_metadata(dest_path)
        && meta.file_type().is_symlink()
    {
        return Err(XyModemError::UnsafeFilename(format!(
            "refusing to write through symlink: {}",
            dest_path.display()
        )));
    }
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dest_path)?;
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("received.bin")
        .to_string();

    let mut use_crc16 = !matches!(protocol, XyModemProtocol::XmodemChecksum);
    let mut expected_block = 1u8;
    let mut received_bytes = 0u64;
    let mut retries = 0usize;
    let mut total_retries = 0usize;
    let mut started = false;
    let mut tracker = ProgressTracker::new();

    // Send initial start character ('C' for CRC/1K, NAK for checksum).
    io.write_all(&[if use_crc16 { CRC_REQ } else { NAK }])?;

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }

        match read_one_block(io, use_crc16, config.packet_timeout, cancel)? {
            BlockReadResult::Block { block_num, payload } => {
                if block_num == expected_block {
                    started = true;
                    retries = 0;
                    file.write_all(&payload)?;
                    received_bytes = received_bytes.saturating_add(payload.len() as u64);
                    expected_block = expected_block.wrapping_add(1);
                    io.write_all(&[ACK])?;

                    let now = Instant::now();
                    if tracker.should_emit(now, false) {
                        let (speed, _) = tracker.compute_rate_eta(now, received_bytes, None);
                        on_progress(SerialTransferProgress {
                            protocol,
                            direction: SerialTransferDirection::Receive,
                            file_name: file_name.clone(),
                            file_index: 1,
                            total_files: 1,
                            bytes_transferred: received_bytes,
                            total_bytes: None,
                            speed_bytes_per_sec: speed,
                            eta_ms: None,
                            retries: total_retries,
                        });
                    }
                } else if started && block_num == expected_block.wrapping_sub(1) {
                    // Duplicate of previous block -> ACK cleanly without duplicating data.
                    io.write_all(&[ACK])?;
                } else {
                    retries += 1;
                    total_retries += 1;
                    if retries > config.max_retries {
                        return Err(XyModemError::MaxRetries(config.max_retries));
                    }
                    io.write_all(&[NAK])?;
                }
            }
            BlockReadResult::Eot => {
                io.write_all(&[ACK])?;
                file.flush()?;
                let now = Instant::now();
                let (speed, _) =
                    tracker.compute_rate_eta(now, received_bytes, Some(received_bytes));
                on_progress(SerialTransferProgress {
                    protocol,
                    direction: SerialTransferDirection::Receive,
                    file_name,
                    file_index: 1,
                    total_files: 1,
                    bytes_transferred: received_bytes,
                    total_bytes: Some(received_bytes),
                    speed_bytes_per_sec: speed,
                    eta_ms: Some(0),
                    retries: total_retries,
                });
                return Ok((1, received_bytes));
            }
            BlockReadResult::Cancelled => return Err(XyModemError::Cancelled),
            BlockReadResult::BadBlock | BlockReadResult::Timeout => {
                retries += 1;
                total_retries += 1;
                if retries > config.max_retries {
                    return Err(XyModemError::MaxRetries(config.max_retries));
                }
                if started {
                    io.write_all(&[NAK])?;
                } else {
                    if use_crc16 && config.fallback_to_checksum && retries >= 3 {
                        use_crc16 = false;
                    }
                    io.write_all(&[if use_crc16 { CRC_REQ } else { NAK }])?;
                }
            }
        }
    }
}

fn receive_ymodem_batch<IO, F>(
    io: &mut IO,
    dest_dir: &Path,
    config: XyModemConfig,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(usize, u64), XyModemError>
where
    IO: XyModemIo,
    F: FnMut(SerialTransferProgress),
{
    std::fs::create_dir_all(dest_dir)?;

    let mut files_received = 0usize;
    let mut total_bytes_received = 0u64;

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        if files_received >= MAX_YMODEM_BATCH_FILES {
            return Err(XyModemError::Protocol(format!(
                "YMODEM batch exceeded {MAX_YMODEM_BATCH_FILES} files"
            )));
        }

        // 1. Request Block 0 via `'C'` and validate metadata.
        let mut hdr_retries = 0usize;
        let header_meta = loop {
            if cancel.load(Ordering::Acquire) {
                return Err(XyModemError::Cancelled);
            }
            io.write_all(&[CRC_REQ])?;
            match read_one_block(io, true, config.packet_timeout, cancel)? {
                BlockReadResult::Block {
                    block_num: 0,
                    payload,
                } => {
                    let parsed = parse_ymodem_block0(&payload)?;
                    break parsed;
                }
                BlockReadResult::Cancelled => return Err(XyModemError::Cancelled),
                BlockReadResult::Block { .. }
                | BlockReadResult::Eot
                | BlockReadResult::BadBlock
                | BlockReadResult::Timeout => {
                    hdr_retries += 1;
                    if hdr_retries > config.max_retries {
                        return Err(XyModemError::MaxRetries(config.max_retries));
                    }
                }
            }
        };

        // Empty Block 0 terminates the YMODEM batch cleanly!
        let Some(meta) = header_meta else {
            io.write_all(&[ACK])?;
            return Ok((files_received, total_bytes_received));
        };

        let clean_name = sanitize_ymodem_filename(&meta.raw_name)?;
        let dest_path = resolve_safe_ymodem_path(dest_dir, &clean_name)?;
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&dest_path)?;

        // Acknowledge Block 0, then request data blocks with `'C'`.
        io.write_all(&[ACK, CRC_REQ])?;

        let mut expected_block = 1u8;
        let mut received = 0u64;
        let mut retries = 0usize;
        let mut total_retries = 0usize;
        let mut started_data = false;
        let mut tracker = ProgressTracker::new();

        on_progress(SerialTransferProgress {
            protocol: XyModemProtocol::Ymodem,
            direction: SerialTransferDirection::Receive,
            file_name: clean_name.clone(),
            file_index: files_received + 1,
            total_files: 0,
            bytes_transferred: 0,
            total_bytes: meta.size,
            speed_bytes_per_sec: 0,
            eta_ms: None,
            retries: 0,
        });

        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(XyModemError::Cancelled);
            }
            match read_one_block(io, true, config.packet_timeout, cancel)? {
                BlockReadResult::Block { block_num, payload } => {
                    if block_num == expected_block {
                        started_data = true;
                        retries = 0;
                        let write_len = match meta.size {
                            Some(expected_total) => {
                                let rem = expected_total.saturating_sub(received);
                                usize::try_from(rem).map_or(payload.len(), |r| payload.len().min(r))
                            }
                            None => payload.len(),
                        };
                        if write_len > 0 {
                            file.write_all(&payload[..write_len])?;
                            received = received.saturating_add(write_len as u64);
                        }
                        expected_block = expected_block.wrapping_add(1);
                        io.write_all(&[ACK])?;

                        let now = Instant::now();
                        if tracker.should_emit(now, false) {
                            let (speed, eta) = tracker.compute_rate_eta(now, received, meta.size);
                            on_progress(SerialTransferProgress {
                                protocol: XyModemProtocol::Ymodem,
                                direction: SerialTransferDirection::Receive,
                                file_name: clean_name.clone(),
                                file_index: files_received + 1,
                                total_files: 0,
                                bytes_transferred: received,
                                total_bytes: meta.size,
                                speed_bytes_per_sec: speed,
                                eta_ms: eta,
                                retries: total_retries,
                            });
                        }
                    } else if started_data && block_num == expected_block.wrapping_sub(1) {
                        io.write_all(&[ACK])?;
                    } else {
                        retries += 1;
                        total_retries += 1;
                        if retries > config.max_retries {
                            return Err(XyModemError::MaxRetries(config.max_retries));
                        }
                        io.write_all(&[NAK])?;
                    }
                }
                BlockReadResult::Eot => {
                    io.write_all(&[ACK])?;
                    file.flush()?;
                    let now = Instant::now();
                    let (speed, _) = tracker.compute_rate_eta(now, received, Some(received));
                    on_progress(SerialTransferProgress {
                        protocol: XyModemProtocol::Ymodem,
                        direction: SerialTransferDirection::Receive,
                        file_name: clean_name,
                        file_index: files_received + 1,
                        total_files: 0,
                        bytes_transferred: received,
                        total_bytes: Some(received),
                        speed_bytes_per_sec: speed,
                        eta_ms: Some(0),
                        retries: total_retries,
                    });
                    break;
                }
                BlockReadResult::Cancelled => return Err(XyModemError::Cancelled),
                BlockReadResult::BadBlock | BlockReadResult::Timeout => {
                    retries += 1;
                    total_retries += 1;
                    if retries > config.max_retries {
                        return Err(XyModemError::MaxRetries(config.max_retries));
                    }
                    io.write_all(&[if started_data { NAK } else { CRC_REQ }])?;
                }
            }
        }

        files_received += 1;
        total_bytes_received = total_bytes_received.saturating_add(received);
    }
}

#[cfg(test)]
#[path = "xymodem_tests.rs"]
mod tests;
