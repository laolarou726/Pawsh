//! Pure-Rust CRC-16/XMODEM, CRC-32 (IEEE), RFC 1321 MD5, strict path-traversal
//! sanitization, symlink-escape verification, and rolling throughput/ETA helpers
//! shared by ZMODEM and trzsz file transfers.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;

/// Maximum length of a single received path component (in UTF-8 bytes).
pub const MAX_FILENAME_BYTES: usize = 255;

/// Maximum nested directory depth accepted for recursive transfers.
pub const MAX_RELATIVE_PATH_DEPTH: usize = 64;

/// Maximum total relative path length accepted for recursive transfers.
pub const MAX_RELATIVE_PATH_BYTES: usize = 4096;

/// Errors returned by ZMODEM, trzsz, and stream-transfer helpers.
#[derive(Debug, Error)]
pub enum TransferError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("CRC check failed")]
    CrcMismatch,
    #[error("MD5 checksum mismatch")]
    Md5Mismatch,
    #[error("transfer cancelled")]
    Cancelled,
    #[error("transfer timed out: {0}")]
    Timeout(String),
    #[error("unsafe filename rejected: {0}")]
    UnsafeFilename(String),
    #[error("wire frame size limit exceeded: {0}")]
    SizeLimitExceeded(String),
    #[error("remote error: {0}")]
    RemoteError(String),
    #[error("transport stream closed")]
    Closed,
}

// ---------------------------------------------------------------------------
// CRC-16/XMODEM (poly 0x1021, init 0x0000, MSB-first — used by ZMODEM & X/YMODEM)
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

/// Updates a running CRC-16/XMODEM state with one byte.
#[inline]
#[must_use]
pub const fn crc16_xmodem_update(crc: u16, byte: u8) -> u16 {
    let idx = (crc.to_be_bytes()[0] ^ byte) as usize;
    (crc << 8) ^ CRC16_TABLE[idx]
}

/// Computes CRC-16/XMODEM over `data`.
#[must_use]
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc = crc16_xmodem_update(crc, b);
    }
    crc
}

// ---------------------------------------------------------------------------
// CRC-32 IEEE 802.3 (reflected poly 0xEDB88320 — used by ZMODEM ZBIN32)
// ---------------------------------------------------------------------------

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0u16;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0usize;
        while bit < 8 {
            if (c & 1) != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            bit += 1;
        }
        table[i as usize] = c;
        i += 1;
    }
    table
};

/// Updates a running un-finalized CRC-32 state (initialized to `0xFFFF_FFFF`) with one byte.
#[inline]
#[must_use]
pub const fn crc32_ieee_update(crc: u32, byte: u8) -> u32 {
    let idx = (crc.to_le_bytes()[0] ^ byte) as usize;
    CRC32_TABLE[idx] ^ (crc >> 8)
}

/// Computes standard finalized IEEE 802.3 CRC-32 over `data`.
#[must_use]
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = crc32_ieee_update(crc, b);
    }
    !crc
}

// ---------------------------------------------------------------------------
// Pure-Rust RFC 1321 MD5 (incremental, zero external dependencies)
// Used solely for trzsz wire-protocol `#MD5:` integrity verification.
// ---------------------------------------------------------------------------

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

/// Streaming pure-Rust RFC 1321 MD5 hasher for trzsz `#MD5:` transfer verification.
#[derive(Clone, Debug)]
pub struct Md5Hasher {
    state: [u32; 4],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Default for Md5Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Md5Hasher {
    /// Creates a new MD5 hasher initialized with RFC 1321 IV constants.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    /// Absorbs `data` into the MD5 digest state.
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);

        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }

        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    /// Finalizes the MD5 computation and returns the 16-byte digest.
    #[must_use]
    pub fn finalize(mut self) -> [u8; 16] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;

        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }

        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_le_bytes());
        let final_block = self.buf;
        self.compress(&final_block);

        let mut out = [0u8; 16];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            m[i] = u32::from_le_bytes(*chunk);
        }

        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
            a = temp;
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

/// Computes the 16-byte RFC 1321 MD5 digest of `data`.
#[must_use]
pub fn md5_digest(data: &[u8]) -> [u8; 16] {
    let mut h = Md5Hasher::new();
    h.update(data);
    h.finalize()
}

// ---------------------------------------------------------------------------
// Strict Received Filename & Path-Traversal Sanitization
// ---------------------------------------------------------------------------

fn is_windows_reserved_device_name(name: &str) -> bool {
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

/// Strictly validates a single untrusted remote filename (single path segment).
///
/// Rejects directory traversal (`..`, `.`), path separators (`/` and `\`), Windows drive
/// letters (`:`), NUL bytes, ASCII control characters, trailing dots/spaces, oversized names,
/// and Windows reserved device names (`CON`, `NUL`, `COM1`, etc.).
pub fn validate_received_filename(raw: &str) -> Result<String, TransferError> {
    if raw.is_empty() {
        return Err(TransferError::UnsafeFilename("empty filename".to_string()));
    }
    if raw.len() > MAX_FILENAME_BYTES {
        return Err(TransferError::UnsafeFilename(format!(
            "filename exceeds {MAX_FILENAME_BYTES} bytes"
        )));
    }
    if raw.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7f) {
        return Err(TransferError::UnsafeFilename(
            "filename contains NUL or control characters".to_string(),
        ));
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains(':') {
        return Err(TransferError::UnsafeFilename(format!(
            "filename contains path separator or drive qualifier: {raw}"
        )));
    }
    if raw == "." || raw == ".." {
        return Err(TransferError::UnsafeFilename(format!(
            "directory traversal segment rejected: {raw}"
        )));
    }
    if raw.ends_with('.') || raw.ends_with(' ') {
        return Err(TransferError::UnsafeFilename(format!(
            "trailing dot or space rejected: {raw}"
        )));
    }
    if is_windows_reserved_device_name(raw) {
        return Err(TransferError::UnsafeFilename(format!(
            "reserved device filename rejected: {raw}"
        )));
    }
    Ok(raw.to_string())
}

/// Strictly validates a multi-segment relative path (e.g., trzsz directory transfer `path_name`).
///
/// Every segment is validated with [`validate_received_filename`], preventing any `../`, absolute
/// path, drive letter, NUL, or control-character escape outside the destination root.
pub fn validate_received_relative_path(components: &[String]) -> Result<PathBuf, TransferError> {
    if components.is_empty() {
        return Err(TransferError::UnsafeFilename(
            "empty relative path".to_string(),
        ));
    }
    if components.len() > MAX_RELATIVE_PATH_DEPTH {
        return Err(TransferError::UnsafeFilename(format!(
            "directory nesting depth exceeds {MAX_RELATIVE_PATH_DEPTH}"
        )));
    }

    let mut total_bytes = 0usize;
    let mut out = PathBuf::new();
    for segment in components {
        let clean = validate_received_filename(segment)?;
        total_bytes = total_bytes.saturating_add(clean.len() + 1);
        if total_bytes > MAX_RELATIVE_PATH_BYTES {
            return Err(TransferError::UnsafeFilename(format!(
                "relative path exceeds {MAX_RELATIVE_PATH_BYTES} bytes"
            )));
        }
        out.push(clean);
    }
    Ok(out)
}

/// Joins `relative` onto `dest_root` and rejects any existing symlink along the subpath so a
/// malicious remote transfer can never follow a symlink outside `dest_root`.
pub fn resolve_safe_destination_path(
    dest_root: &Path,
    relative: &Path,
) -> Result<PathBuf, TransferError> {
    let mut current = dest_root.to_path_buf();
    for comp in relative.components() {
        let std::path::Component::Normal(os_seg) = comp else {
            return Err(TransferError::UnsafeFilename(
                "non-normal path component rejected".to_string(),
            ));
        };
        let seg_str = os_seg.to_str().ok_or_else(|| {
            TransferError::UnsafeFilename("non-UTF-8 path component rejected".to_string())
        })?;
        let clean = validate_received_filename(seg_str)?;
        current.push(clean);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(TransferError::UnsafeFilename(format!(
                    "refusing to write through symlink: {}",
                    current.display()
                )));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(TransferError::Io(err)),
        }
    }
    Ok(current)
}

// ---------------------------------------------------------------------------
// Rolling Speed & ETA Estimator
// ---------------------------------------------------------------------------

/// Lightweight EWMA throughput and ETA estimator for transfer progress reporting.
#[derive(Clone, Debug)]
pub struct SpeedEstimator {
    started_at: Instant,
    last_sample_at: Instant,
    last_bytes: u64,
    ewma_bps: u64,
    last_emit_at: Option<Instant>,
}

impl SpeedEstimator {
    /// Creates a new estimator starting at `now` with `initial_bytes` (non-zero when resuming).
    #[must_use]
    pub fn new(now: Instant, initial_bytes: u64) -> Self {
        Self {
            started_at: now,
            last_sample_at: now,
            last_bytes: initial_bytes,
            ewma_bps: 0,
            last_emit_at: None,
        }
    }

    /// Returns `true` when at least `min_interval` has elapsed since the previous progress emit.
    pub fn should_emit(&self, now: Instant, min_interval: Duration) -> bool {
        self.last_emit_at
            .is_none_or(|prev| now.saturating_duration_since(prev) >= min_interval)
    }

    /// Records `current_bytes` at `now` and returns `(speed_bytes_per_sec, eta_ms)`.
    pub fn sample(
        &mut self,
        now: Instant,
        current_bytes: u64,
        total_bytes: Option<u64>,
    ) -> (u64, Option<u64>) {
        self.last_emit_at = Some(now);
        let dt = now.saturating_duration_since(self.last_sample_at);
        let delta = current_bytes.saturating_sub(self.last_bytes);
        if dt >= Duration::from_millis(50) && delta > 0 {
            let dt_ms = dt.as_millis().max(1);
            let inst_bps =
                u64::try_from(u128::from(delta).saturating_mul(1_000) / dt_ms).unwrap_or(u64::MAX);
            if self.ewma_bps == 0 {
                self.ewma_bps = inst_bps;
            } else {
                self.ewma_bps = u64::try_from(
                    (u128::from(inst_bps)
                        .saturating_mul(35)
                        .saturating_add(u128::from(self.ewma_bps).saturating_mul(65)))
                        / 100,
                )
                .unwrap_or(u64::MAX);
            }
            self.last_sample_at = now;
            self.last_bytes = current_bytes;
        } else if self.ewma_bps == 0 {
            let total_dt = now.saturating_duration_since(self.started_at);
            if total_dt >= Duration::from_millis(10) && delta > 0 {
                let total_ms = total_dt.as_millis().max(1);
                self.ewma_bps = u64::try_from(u128::from(delta).saturating_mul(1_000) / total_ms)
                    .unwrap_or(u64::MAX);
            }
        }

        let speed = self.ewma_bps;
        let eta_ms = total_bytes.and_then(|total| {
            let rem = total.saturating_sub(current_bytes);
            if rem == 0 {
                return Some(0);
            }
            if speed == 0 {
                return None;
            }
            let ms = u128::from(rem).saturating_mul(1_000) / u128::from(speed);
            u64::try_from(ms).ok().filter(|&v| v < 31_536_000_000)
        });

        (speed, eta_ms)
    }
}
