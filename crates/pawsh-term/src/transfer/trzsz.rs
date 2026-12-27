//! Pure-Rust **trzsz** wire protocol implementation (`trz` upload & `tsz` download).
//!
//! Supports:
//! - `#ACT:`, `#CFG:`, `#NUM:`, `#NAME:`, `#SIZE:`, `#DATA:`, `#MD5:`, `#SUCC:`, `#FAIL:`,
//!   `#EXIT:`, `#OK:` line framing
//! - Base64 and binary escaped data framing + optional zlib/gzip compression via `flate2`
//! - Incremental pure-Rust RFC 1321 MD5 integrity verification per file
//! - Single-file, multi-file, and recursive **directory** upload/download with strict
//!   path-traversal and symlink-escape sanitization
//! - Bounded line/decompression sizes, timeouts, clean cancel (`#FAIL:` + Ctrl+C), and a
//!   fuzz-ready decoder entry point ([`fuzz_decode_trzsz_frame`]).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::read::{GzDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};

use crate::transfer::detect::{TrzszMagic, TrzszMode};
use crate::transfer::util::{
    MAX_RELATIVE_PATH_DEPTH, Md5Hasher, SpeedEstimator, TransferError,
    resolve_safe_destination_path, validate_received_filename, validate_received_relative_path,
};
use crate::transfer::{
    DownloadTarget, TerminalTransferEvent, TransferDecision, TransferDirection, TransferIo,
    TransferOutcome, TransferProgress, TransferPromptRequest, TransferProtocol,
    TransferSessionContext, TransferStage,
};

/// Maximum single `#TAG:VALUE\n` wire line length (`16 MiB`).
pub const MAX_TRZSZ_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum raw file chunk size accepted or emitted per `#DATA:` message (`4 MiB`).
pub const MAX_TRZSZ_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Hard upper bound on decompressed output for a single `#DATA:` chunk (`16 MiB`, anti-zip-bomb).
pub const MAX_TRZSZ_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// Maximum number of files/directories allowed in a single trzsz batch transfer.
pub const MAX_TRZSZ_FILES: usize = 100_000;

/// Default outgoing upload chunk size (`32 KiB`).
const DEFAULT_UPLOAD_CHUNK_BYTES: usize = 32 * 1024;

/// Minimum UI progress update interval.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(60);

/// Local runtime tuning knobs for trzsz transfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrzszRuntimeConfig {
    pub default_timeout: Duration,
    pub max_chunk_bytes: usize,
}

impl Default for TrzszRuntimeConfig {
    fn default() -> Self {
        Self {
            default_timeout: Duration::from_secs(20),
            max_chunk_bytes: DEFAULT_UPLOAD_CHUNK_BYTES,
        }
    }
}

/// Wire message tag in a trzsz `#TAG:VALUE` frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrzszTag {
    Act,
    Cfg,
    Num,
    Name,
    Size,
    Data,
    Md5,
    Succ,
    Fail,
    Exit,
    Ok,
    Unknown(String),
}

impl TrzszTag {
    fn parse(raw: &str) -> Self {
        match raw {
            "ACT" => Self::Act,
            "CFG" => Self::Cfg,
            "NUM" => Self::Num,
            "NAME" => Self::Name,
            "SIZE" => Self::Size,
            "DATA" => Self::Data,
            "MD5" => Self::Md5,
            "SUCC" => Self::Succ,
            "FAIL" | "fail" | "EXIT_FAIL" => Self::Fail,
            "EXIT" => Self::Exit,
            "OK" => Self::Ok,
            other => Self::Unknown(other.to_string()),
        }
    }
}

/// Decoded trzsz `#TAG:VALUE` protocol line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrzszFrame {
    pub tag: TrzszTag,
    pub value: String,
}

/// Client handshake payload sent in `#ACT:<base64(json)>`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrzszAction {
    pub lang: String,
    pub version: String,
    pub confirm: bool,
    pub newline: String,
    #[serde(default)]
    pub protocol: u32,
}

/// Remote server configuration received in `#CFG:<base64(json)>`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrzszConfig {
    #[serde(default)]
    pub quiet: bool,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub directory: bool,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default = "default_trzsz_timeout")]
    pub timeout: u64,
    #[serde(default = "default_trzsz_bufsize")]
    pub bufsize: usize,
    /// `0` = off, `1` = on (zlib), `2` = auto (zlib).
    #[serde(default = "default_trzsz_compress")]
    pub compress: u8,
    #[serde(default)]
    pub protocol: u32,
    #[serde(default)]
    pub escape_chars: Vec<(String, String)>,
}

const fn default_trzsz_timeout() -> u64 {
    20
}

const fn default_trzsz_bufsize() -> usize {
    1024 * 1024
}

const fn default_trzsz_compress() -> u8 {
    1
}

impl Default for TrzszConfig {
    fn default() -> Self {
        Self {
            quiet: false,
            binary: false,
            directory: false,
            overwrite: true,
            timeout: default_trzsz_timeout(),
            bufsize: default_trzsz_bufsize(),
            compress: default_trzsz_compress(),
            protocol: 2,
            escape_chars: Vec::new(),
        }
    }
}

impl TrzszConfig {
    #[must_use]
    pub fn effective_timeout(&self, fallback: Duration) -> Duration {
        if self.timeout == 0 {
            fallback
        } else {
            Duration::from_secs(self.timeout.clamp(2, 300))
        }
    }

    #[must_use]
    pub fn uses_compression(&self) -> bool {
        self.compress != 0
    }
}

/// JSON payload carried inside `#NAME:` during trzsz directory mode (`directory: true`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrzszDirEntry {
    pub path_id: usize,
    pub path_name: Vec<String>,
    pub is_dir: bool,
}

/// Encodes a trzsz `#TAG:VALUE` wire line with newline (`\n`).
#[must_use]
pub fn encode_trzsz_line(tag: &str, value: &str, newline: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(tag.len() + value.len() + newline.len() + 2);
    out.push(b'#');
    out.extend_from_slice(tag.as_bytes());
    out.push(b':');
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(newline.as_bytes());
    out
}

/// Encodes a base64-wrapped trzsz string line (`#TAG:<base64(text)>\n`).
#[must_use]
pub fn encode_trzsz_base64_line(tag: &str, text: &[u8], newline: &str) -> Vec<u8> {
    let b64 = BASE64.encode(text);
    encode_trzsz_line(tag, &b64, newline)
}

/// Parses a single trzsz wire line (without trailing `\r`/`\n`) into [`TrzszFrame`].
pub fn parse_trzsz_line(raw_line: &[u8]) -> Result<TrzszFrame, TransferError> {
    if raw_line.len() > MAX_TRZSZ_LINE_BYTES {
        return Err(TransferError::SizeLimitExceeded(format!(
            "trzsz line exceeds {MAX_TRZSZ_LINE_BYTES} bytes"
        )));
    }
    let line_str = std::str::from_utf8(raw_line)
        .map_err(|_| TransferError::Protocol("non-UTF-8 trzsz frame line".to_string()))?;
    let trimmed = line_str.trim_end_matches(['\r', '\n']);
    // Skip any leading ANSI/terminal noise before `#TAG:` that intermediaries may inject.
    let hash_pos = trimmed
        .find('#')
        .ok_or_else(|| TransferError::Protocol("missing '#' prefix in trzsz line".to_string()))?;
    let body = &trimmed[hash_pos + 1..];
    let (tag_str, value) = body.split_once(':').ok_or_else(|| {
        TransferError::Protocol("missing ':' delimiter in trzsz line".to_string())
    })?;
    if tag_str.is_empty()
        || tag_str.len() > 16
        || !tag_str
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(TransferError::Protocol(format!(
            "invalid trzsz tag: {tag_str}"
        )));
    }
    Ok(TrzszFrame {
        tag: TrzszTag::parse(tag_str),
        value: value.to_string(),
    })
}

/// Encodes a `#DATA:` chunk using optional zlib compression + standard base64.
pub fn encode_trzsz_data_chunk(data: &[u8], compress: bool) -> Result<String, TransferError> {
    if data.len() > MAX_TRZSZ_CHUNK_BYTES {
        return Err(TransferError::SizeLimitExceeded(format!(
            "trzsz chunk exceeds {MAX_TRZSZ_CHUNK_BYTES} bytes"
        )));
    }
    if compress {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data)?;
        let compressed = encoder.finish()?;
        Ok(BASE64.encode(compressed))
    } else {
        Ok(BASE64.encode(data))
    }
}

/// Decodes a base64 `#DATA:` chunk with optional bounded zlib/gzip decompression.
///
/// Enforces `max_out` during decompression so hostile zip bombs can never cause unbounded RAM growth.
pub fn decode_trzsz_data_chunk(
    encoded: &str,
    decompress: bool,
    max_out: usize,
) -> Result<Vec<u8>, TransferError> {
    let max_b64 = max_out.saturating_mul(2).max(4096);
    if encoded.len() > max_b64 {
        return Err(TransferError::SizeLimitExceeded(
            "base64 trzsz chunk exceeds limit".to_string(),
        ));
    }
    let decoded = BASE64
        .decode(encoded.trim())
        .map_err(|err| TransferError::Protocol(format!("invalid base64 in #DATA: {err}")))?;
    if !decompress {
        if decoded.len() > max_out {
            return Err(TransferError::SizeLimitExceeded(format!(
                "raw trzsz chunk exceeds {max_out} bytes"
            )));
        }
        return Ok(decoded);
    }

    // Support both zlib (standard trzsz `0x78 ...`) and gzip (`0x1F 0x8B ...`) streams cleanly,
    // reading at most `max_out + 1` bytes to detect oversize/zip-bomb payloads safely.
    if decoded.len() >= 2 && decoded[0] == 0x1F && decoded[1] == 0x8B {
        read_bounded_decompress(GzDecoder::new(decoded.as_slice()), max_out)
    } else {
        read_bounded_decompress(ZlibDecoder::new(decoded.as_slice()), max_out)
    }
}

fn read_bounded_decompress<R: Read>(
    mut reader: R,
    max_out: usize,
) -> Result<Vec<u8>, TransferError> {
    let mut out = Vec::new();
    let mut limited = reader.by_ref().take((max_out as u64).saturating_add(1));
    limited
        .read_to_end(&mut out)
        .map_err(|err| TransferError::Protocol(format!("trzsz decompression failed: {err}")))?;
    if out.len() > max_out {
        return Err(TransferError::SizeLimitExceeded(format!(
            "decompressed trzsz chunk exceeded {max_out} bytes"
        )));
    }
    Ok(out)
}

/// Escapes binary chunk bytes using trzsz's `0xEE` escape sequence table for `binary: true` mode.
#[must_use]
pub fn escape_trzsz_binary(data: &[u8], escape_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    for &b in data {
        if b == 0xEE || escape_bytes.contains(&b) {
            out.push(0xEE);
            out.push(b ^ 0x40);
        } else {
            out.push(b);
        }
    }
    out
}

/// Reverses [`escape_trzsz_binary`] with a strict output size cap.
pub fn unescape_trzsz_binary(data: &[u8], max_out: usize) -> Result<Vec<u8>, TransferError> {
    let mut out = Vec::with_capacity(data.len().min(max_out));
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        i += 1;
        let actual = if b == 0xEE {
            if i >= data.len() {
                return Err(TransferError::Protocol(
                    "truncated 0xEE escape in binary trzsz chunk".to_string(),
                ));
            }
            let next = data[i];
            i += 1;
            next ^ 0x40
        } else {
            b
        };
        if out.len() >= max_out {
            return Err(TransferError::SizeLimitExceeded(
                "unescaped binary trzsz chunk exceeded limit".to_string(),
            ));
        }
        out.push(actual);
    }
    Ok(out)
}

/// Fuzz-ready pure decoder for arbitrary trzsz frames (`#TAG:VALUE`), exercising line parsing,
/// base64/JSON sub-decoders (`#CFG:`, `#NAME:`, `#ACT:`), and bounded zlib decompression (`#DATA:`).
///
/// Guarantees zero panics and bounded allocations on arbitrary untrusted wire inputs.
#[must_use]
pub fn fuzz_decode_trzsz_frame(input: &[u8]) -> Option<TrzszFrame> {
    let capped = &input[..input.len().min(64 * 1024)];
    let line_end = capped
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(capped.len());
    let frame = parse_trzsz_line(&capped[..line_end]).ok()?;
    match frame.tag {
        TrzszTag::Cfg => {
            if let Ok(bytes) = BASE64.decode(frame.value.trim()) {
                let _ = serde_json::from_slice::<TrzszConfig>(&bytes);
            }
        }
        TrzszTag::Act => {
            if let Ok(bytes) = BASE64.decode(frame.value.trim()) {
                let _ = serde_json::from_slice::<TrzszAction>(&bytes);
            }
        }
        TrzszTag::Name => {
            if let Ok(bytes) = BASE64.decode(frame.value.trim()) {
                if let Ok(dir_entry) = serde_json::from_slice::<TrzszDirEntry>(&bytes) {
                    let _ = validate_received_relative_path(&dir_entry.path_name);
                } else if let Ok(name) = std::str::from_utf8(&bytes) {
                    let _ = validate_received_filename(name);
                }
            }
        }
        TrzszTag::Data => {
            let _ = decode_trzsz_data_chunk(&frame.value, true, 64 * 1024);
            let _ = decode_trzsz_data_chunk(&frame.value, false, 64 * 1024);
        }
        TrzszTag::Md5 | TrzszTag::Succ | TrzszTag::Fail | TrzszTag::Exit | TrzszTag::Ok => {
            let _ = BASE64.decode(frame.value.trim());
        }
        TrzszTag::Num | TrzszTag::Size => {
            let _ = frame.value.trim().parse::<u64>();
        }
        TrzszTag::Unknown(_) => {}
    }
    Some(frame)
}

// ---------------------------------------------------------------------------
// Buffered Async Line Reader
// ---------------------------------------------------------------------------

struct TrzszWireReader<'a, IO: TransferIo> {
    io: &'a mut IO,
    buf: Vec<u8>,
    pos: usize,
}

impl<'a, IO: TransferIo> TrzszWireReader<'a, IO> {
    fn new(io: &'a mut IO, initial_bytes: &[u8]) -> Self {
        Self {
            io,
            buf: initial_bytes.to_vec(),
            pos: 0,
        }
    }

    fn take_remaining(&mut self) -> Vec<u8> {
        if self.pos >= self.buf.len() {
            self.buf.clear();
            self.pos = 0;
            Vec::new()
        } else {
            let rem = self.buf[self.pos..].to_vec();
            self.buf.clear();
            self.pos = 0;
            rem
        }
    }

    fn compact_if_needed(&mut self) {
        if self.pos > 0 && (self.pos >= 4096 || self.pos == self.buf.len()) {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
    }

    async fn read_line_bytes(
        &mut self,
        timeout: Duration,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<Vec<u8>, TransferError> {
        let deadline = Instant::now() + timeout;
        loop {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }
            if let Some(rel) = memchr::memchr(b'\n', &self.buf[self.pos..]) {
                let end = self.pos + rel;
                if rel > MAX_TRZSZ_LINE_BYTES {
                    return Err(TransferError::SizeLimitExceeded(
                        "trzsz line exceeded size cap".to_string(),
                    ));
                }
                let line = self.buf[self.pos..end].to_vec();
                self.pos = end + 1;
                self.compact_if_needed();
                return Ok(line);
            }
            if self.buf.len().saturating_sub(self.pos) > MAX_TRZSZ_LINE_BYTES {
                return Err(TransferError::SizeLimitExceeded(
                    "unterminated trzsz line exceeded size cap".to_string(),
                ));
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(TransferError::Timeout(
                    "timed out waiting for trzsz frame".to_string(),
                ));
            };
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        return Err(TransferError::Cancelled);
                    }
                }
                res = self.io.read_chunk(remaining) => {
                    match res? {
                        Some(chunk) if !chunk.is_empty() => {
                            self.buf.extend_from_slice(&chunk);
                        }
                        Some(_) => {}
                        None => {
                            return Err(TransferError::Timeout(
                                "timed out waiting for trzsz frame".to_string(),
                            ));
                        }
                    }
                }
            }
        }
    }

    async fn read_exact_bytes(
        &mut self,
        len: usize,
        timeout: Duration,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<Vec<u8>, TransferError> {
        if len > MAX_TRZSZ_LINE_BYTES {
            return Err(TransferError::SizeLimitExceeded(
                "binary trzsz block exceeded cap".to_string(),
            ));
        }
        let deadline = Instant::now() + timeout;
        while self.buf.len().saturating_sub(self.pos) < len {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(TransferError::Timeout(
                    "timed out waiting for trzsz binary chunk".to_string(),
                ));
            };
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        return Err(TransferError::Cancelled);
                    }
                }
                res = self.io.read_chunk(remaining) => {
                    match res? {
                        Some(chunk) if !chunk.is_empty() => {
                            self.buf.extend_from_slice(&chunk);
                        }
                        Some(_) => {}
                        None => {
                            return Err(TransferError::Timeout(
                                "timed out waiting for trzsz binary chunk".to_string(),
                            ));
                        }
                    }
                }
            }
        }
        let out = self.buf[self.pos..self.pos + len].to_vec();
        self.pos += len;
        self.compact_if_needed();
        Ok(out)
    }

    async fn read_frame(
        &mut self,
        timeout: Duration,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<TrzszFrame, TransferError> {
        let deadline = Instant::now() + timeout;
        let mut skipped_blank_lines = 0usize;
        loop {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(TransferError::Timeout(
                    "timed out waiting for trzsz frame".to_string(),
                ));
            };
            let raw = self.read_line_bytes(remaining, cancel_rx).await?;
            // Skip blank lines or echoed carriage returns between frames.
            if raw.iter().all(u8::is_ascii_whitespace) {
                skipped_blank_lines += 1;
                if skipped_blank_lines > 256 {
                    return Err(TransferError::Protocol(
                        "too many consecutive blank lines before trzsz frame".to_string(),
                    ));
                }
                continue;
            }
            let frame = parse_trzsz_line(&raw)?;
            if matches!(frame.tag, TrzszTag::Fail) {
                let msg = BASE64
                    .decode(frame.value.trim())
                    .ok()
                    .and_then(|b| String::from_utf8(b).ok())
                    .unwrap_or(frame.value);
                return Err(TransferError::RemoteError(msg));
            }
            return Ok(frame);
        }
    }

    async fn expect_tag(
        &mut self,
        expected: &TrzszTag,
        timeout: Duration,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<TrzszFrame, TransferError> {
        let frame = self.read_frame(timeout, cancel_rx).await?;
        if &frame.tag == expected
            || (matches!(expected, TrzszTag::Succ) && matches!(frame.tag, TrzszTag::Ok))
        {
            Ok(frame)
        } else {
            Err(TransferError::Protocol(format!(
                "expected trzsz {:?}, got {:?}",
                expected, frame.tag
            )))
        }
    }
}

async fn send_trzsz_fail<IO: TransferIo>(io: &mut IO, msg: &str, newline: &str) {
    let line = encode_trzsz_base64_line("FAIL", msg.as_bytes(), newline);
    let _ = io.write_all(&line).await;
    let _ = io.write_all(&[0x03]).await; // Ctrl+C fallback abort
}

async fn wait_for_decision(
    decision_rx: &mut Option<oneshot::Receiver<TransferDecision>>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<TransferDecision, TransferError> {
    if *cancel_rx.borrow() {
        return Err(TransferError::Cancelled);
    }
    let Some(rx) = decision_rx.take() else {
        return Err(TransferError::Cancelled);
    };
    tokio::select! {
        biased;
        _ = cancel_rx.changed() => Err(TransferError::Cancelled),
        res = rx => res.map_err(|_| TransferError::Cancelled),
    }
}

// ---------------------------------------------------------------------------
// Recursive Upload Directory Traversal (loop-safe & bounded)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct UploadEntry {
    local_path: PathBuf,
    path_id: usize,
    path_name: Vec<String>,
    is_dir: bool,
    size: u64,
}

fn collect_upload_entries(
    roots: &[PathBuf],
    allow_directories: bool,
) -> Result<Vec<UploadEntry>, TransferError> {
    let mut entries = Vec::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();

    for (path_id, root) in roots.iter().enumerate() {
        let meta = std::fs::metadata(root)?;
        let base_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| TransferError::UnsafeFilename("invalid local path name".to_string()))?
            .to_string();

        if meta.is_file() {
            entries.push(UploadEntry {
                local_path: root.clone(),
                path_id,
                path_name: vec![base_name],
                is_dir: false,
                size: meta.len(),
            });
        } else if meta.is_dir() && allow_directories {
            walk_upload_dir(
                root,
                path_id,
                &[base_name],
                0,
                &mut visited_dirs,
                &mut entries,
            )?;
        }
        if entries.len() > MAX_TRZSZ_FILES {
            return Err(TransferError::SizeLimitExceeded(format!(
                "upload batch exceeded {MAX_TRZSZ_FILES} entries"
            )));
        }
    }
    Ok(entries)
}

fn walk_upload_dir(
    dir: &Path,
    path_id: usize,
    rel_names: &[String],
    depth: usize,
    visited_dirs: &mut HashSet<PathBuf>,
    entries: &mut Vec<UploadEntry>,
) -> Result<(), TransferError> {
    if depth > MAX_RELATIVE_PATH_DEPTH {
        return Err(TransferError::SizeLimitExceeded(format!(
            "directory nesting depth exceeded {MAX_RELATIVE_PATH_DEPTH}"
        )));
    }
    if let Ok(canon) = std::fs::canonicalize(dir)
        && !visited_dirs.insert(canon)
    {
        return Ok(()); // Prevent symlink cycles.
    }

    entries.push(UploadEntry {
        local_path: dir.to_path_buf(),
        path_id,
        path_name: rel_names.to_vec(),
        is_dir: true,
        size: 0,
    });
    if entries.len() > MAX_TRZSZ_FILES {
        return Err(TransferError::SizeLimitExceeded(format!(
            "upload batch exceeded {MAX_TRZSZ_FILES} entries"
        )));
    }

    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    children.sort();

    for child in children {
        let sym_meta = std::fs::symlink_metadata(&child)?;
        if sym_meta.file_type().is_symlink() {
            continue; // Do not follow arbitrary symlinks out of the uploaded directory tree.
        }
        let Some(name) = child.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let mut child_rel = rel_names.to_vec();
        child_rel.push(name.to_string());
        if sym_meta.is_dir() {
            walk_upload_dir(
                &child,
                path_id,
                &child_rel,
                depth + 1,
                visited_dirs,
                entries,
            )?;
        } else if sym_meta.is_file() {
            entries.push(UploadEntry {
                local_path: child,
                path_id,
                path_name: child_rel,
                is_dir: false,
                size: sym_meta.len(),
            });
            if entries.len() > MAX_TRZSZ_FILES {
                return Err(TransferError::SizeLimitExceeded(format!(
                    "upload batch exceeded {MAX_TRZSZ_FILES} entries"
                )));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// trzsz Upload State Machine (remote `trz` / `trz -d` -> local sends)
// ---------------------------------------------------------------------------

/// Runs a complete trzsz upload (`trz` / `trz -d` on remote) over `io`.
pub async fn run_trzsz_upload<IO: TransferIo>(
    io: &mut IO,
    magic: &TrzszMagic,
    initial_wire_bytes: &[u8],
    runtime_cfg: TrzszRuntimeConfig,
    ctx: TransferSessionContext,
) -> (Result<TransferOutcome, TransferError>, Vec<u8>) {
    let mut reader = TrzszWireReader::new(io, initial_wire_bytes);
    let newline = if magic.is_windows { "!\n" } else { "\n" };
    let mut params = TrzszUploadParams {
        magic,
        runtime_cfg,
        newline,
        transfer_id: ctx.transfer_id,
        decision_rx: Some(ctx.decision_rx),
        cancel_rx: ctx.cancel_rx,
        on_event: ctx.on_event,
    };

    let result = run_trzsz_upload_inner(&mut reader, &mut params).await;

    if matches!(result, Err(TransferError::Cancelled)) {
        send_trzsz_fail(reader.io, "Cancelled", newline).await;
    }
    let leftover = reader.take_remaining();
    (result, leftover)
}

struct TrzszUploadParams<'a> {
    magic: &'a TrzszMagic,
    runtime_cfg: TrzszRuntimeConfig,
    newline: &'a str,
    transfer_id: u64,
    decision_rx: Option<oneshot::Receiver<TransferDecision>>,
    cancel_rx: watch::Receiver<bool>,
    on_event: Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
}

async fn run_trzsz_upload_inner<IO: TransferIo>(
    reader: &mut TrzszWireReader<'_, IO>,
    params: &mut TrzszUploadParams<'_>,
) -> Result<TransferOutcome, TransferError> {
    let magic = params.magic;
    let runtime_cfg = params.runtime_cfg;
    let newline = params.newline;
    let transfer_id = params.transfer_id;
    let decision_rx = &mut params.decision_rx;
    let cancel_rx = &mut params.cancel_rx;
    let on_event = &params.on_event;
    let allow_directories = magic.mode == TrzszMode::UploadDir;
    on_event(TerminalTransferEvent::PromptRequired(
        TransferPromptRequest {
            transfer_id,
            protocol: TransferProtocol::Trzsz,
            direction: TransferDirection::Upload,
            allow_directories,
            suggested_filename: None,
            file_size: None,
        },
    ));

    let chosen_paths = match wait_for_decision(decision_rx, cancel_rx).await {
        Ok(TransferDecision::AcceptUpload(paths)) if !paths.is_empty() => paths,
        _ => {
            let act = TrzszAction {
                lang: "en".to_string(),
                version: "1.1.0".to_string(),
                confirm: false,
                newline: newline.to_string(),
                protocol: 2,
            };
            if let Ok(json) = serde_json::to_vec(&act) {
                let _ = reader
                    .io
                    .write_all(&encode_trzsz_base64_line("ACT", &json, newline))
                    .await;
            }
            return Err(TransferError::Cancelled);
        }
    };

    // Confirm start with `#ACT:`
    let act = TrzszAction {
        lang: "en".to_string(),
        version: "1.1.0".to_string(),
        confirm: true,
        newline: newline.to_string(),
        protocol: 2,
    };
    let act_json = serde_json::to_vec(&act)
        .map_err(|err| TransferError::Protocol(format!("serialize #ACT failed: {err}")))?;
    reader
        .io
        .write_all(&encode_trzsz_base64_line("ACT", &act_json, newline))
        .await?;

    // Receive `#CFG:` from remote trz
    let cfg_frame = reader
        .expect_tag(&TrzszTag::Cfg, runtime_cfg.default_timeout, cancel_rx)
        .await?;
    let cfg_bytes = BASE64
        .decode(cfg_frame.value.trim())
        .map_err(|err| TransferError::Protocol(format!("invalid base64 in #CFG: {err}")))?;
    let remote_cfg: TrzszConfig = serde_json::from_slice(&cfg_bytes)
        .map_err(|err| TransferError::Protocol(format!("invalid JSON in #CFG: {err}")))?;

    let timeout = remote_cfg.effective_timeout(runtime_cfg.default_timeout);
    let dir_mode = allow_directories || remote_cfg.directory;
    let entries = collect_upload_entries(&chosen_paths, dir_mode)?;
    if entries.is_empty() {
        return Err(TransferError::Cancelled);
    }

    // `#NUM:<count>`
    let count_str = entries.len().to_string();
    reader
        .io
        .write_all(&encode_trzsz_line("NUM", &count_str, newline))
        .await?;
    let _ = reader
        .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
        .await?;

    let chunk_size = remote_cfg
        .bufsize
        .min(runtime_cfg.max_chunk_bytes)
        .clamp(1024, MAX_TRZSZ_CHUNK_BYTES);
    let compress = remote_cfg.uses_compression();
    let total_files = entries.iter().filter(|e| !e.is_dir).count();
    let mut files_done = 0usize;
    let mut total_bytes_sent = 0u64;
    let mut read_buf = vec![0u8; chunk_size];

    for entry in entries {
        if *cancel_rx.borrow() {
            return Err(TransferError::Cancelled);
        }

        let display_name = entry.path_name.join("/");
        if dir_mode {
            let dir_payload = TrzszDirEntry {
                path_id: entry.path_id,
                path_name: entry.path_name.clone(),
                is_dir: entry.is_dir,
            };
            let json = serde_json::to_vec(&dir_payload)
                .map_err(|err| TransferError::Protocol(format!("serialize #NAME failed: {err}")))?;
            reader
                .io
                .write_all(&encode_trzsz_base64_line("NAME", &json, newline))
                .await?;
        } else {
            let file_name = entry
                .path_name
                .last()
                .map_or(display_name.as_str(), String::as_str);
            reader
                .io
                .write_all(&encode_trzsz_base64_line(
                    "NAME",
                    file_name.as_bytes(),
                    newline,
                ))
                .await?;
        }
        let _ = reader
            .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
            .await?;

        if entry.is_dir {
            continue;
        }

        let size_str = entry.size.to_string();
        reader
            .io
            .write_all(&encode_trzsz_line("SIZE", &size_str, newline))
            .await?;
        let _ = reader
            .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
            .await?;

        let mut file = File::open(&entry.local_path)?;
        let mut hasher = Md5Hasher::new();
        let mut sent = 0u64;
        let mut estimator = SpeedEstimator::new(Instant::now(), 0);
        emit_trzsz_progress(
            on_event,
            TrzszProgressUpdate {
                transfer_id,
                direction: TransferDirection::Upload,
                stage: TransferStage::Transferring,
                file_name: &display_name,
                file_index: files_done + 1,
                total_files,
                bytes_transferred: 0,
                total_bytes: Some(entry.size),
                speed_bytes_per_sec: 0,
                eta_ms: None,
            },
        );

        while sent < entry.size {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }
            let n = file.read(&mut read_buf)?;
            if n == 0 {
                break;
            }
            let slice = &read_buf[..n];
            hasher.update(slice);

            if remote_cfg.binary {
                let escaped = escape_trzsz_binary(slice, &[]);
                let hdr = encode_trzsz_line("DATA", &escaped.len().to_string(), newline);
                reader.io.write_all(&hdr).await?;
                reader.io.write_all(&escaped).await?;
            } else {
                let encoded = encode_trzsz_data_chunk(slice, compress)?;
                reader
                    .io
                    .write_all(&encode_trzsz_line("DATA", &encoded, newline))
                    .await?;
            }
            let _ = reader
                .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
                .await?;

            sent = sent.saturating_add(n as u64);
            let now = Instant::now();
            if estimator.should_emit(now, PROGRESS_EMIT_INTERVAL) || sent >= entry.size {
                let (speed, eta) = estimator.sample(now, sent, Some(entry.size));
                emit_trzsz_progress(
                    on_event,
                    TrzszProgressUpdate {
                        transfer_id,
                        direction: TransferDirection::Upload,
                        stage: TransferStage::Transferring,
                        file_name: &display_name,
                        file_index: files_done + 1,
                        total_files,
                        bytes_transferred: sent,
                        total_bytes: Some(entry.size),
                        speed_bytes_per_sec: speed,
                        eta_ms: eta,
                    },
                );
            }
        }

        let digest = hasher.finalize();
        reader
            .io
            .write_all(&encode_trzsz_base64_line("MD5", &digest, newline))
            .await?;
        let md5_resp = reader
            .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
            .await?;
        let remote_digest = BASE64
            .decode(md5_resp.value.trim())
            .map_err(|_| TransferError::Md5Mismatch)?;
        if remote_digest.as_slice() != digest {
            return Err(TransferError::Md5Mismatch);
        }

        files_done += 1;
        total_bytes_sent = total_bytes_sent.saturating_add(sent);
    }

    let exit_msg = format!("Uploaded {files_done} file(s)");
    reader
        .io
        .write_all(&encode_trzsz_base64_line(
            "EXIT",
            exit_msg.as_bytes(),
            newline,
        ))
        .await?;
    let _ = reader
        .expect_tag(&TrzszTag::Succ, timeout, cancel_rx)
        .await?;

    Ok(TransferOutcome::Completed {
        files: files_done,
        bytes: total_bytes_sent,
        saved_path: None,
    })
}

// ---------------------------------------------------------------------------
// trzsz Download State Machine (remote `tsz` / `tsz -d` -> local receives)
// ---------------------------------------------------------------------------

/// Runs a complete trzsz download (`tsz` / `tsz -d` on remote) over `io`.
pub async fn run_trzsz_download<IO: TransferIo>(
    io: &mut IO,
    magic: &TrzszMagic,
    initial_wire_bytes: &[u8],
    runtime_cfg: TrzszRuntimeConfig,
    ctx: TransferSessionContext,
) -> (Result<TransferOutcome, TransferError>, Vec<u8>) {
    let mut reader = TrzszWireReader::new(io, initial_wire_bytes);
    let mut decision_rx = Some(ctx.decision_rx);
    let mut cancel_rx = ctx.cancel_rx;
    let transfer_id = ctx.transfer_id;
    let on_event = ctx.on_event;
    let newline = if magic.is_windows { "!\n" } else { "\n" };

    let result = run_trzsz_download_inner(
        &mut reader,
        runtime_cfg,
        newline,
        transfer_id,
        &mut decision_rx,
        &mut cancel_rx,
        &on_event,
    )
    .await;

    if matches!(
        result,
        Err(TransferError::Cancelled
            | TransferError::UnsafeFilename(_)
            | TransferError::Md5Mismatch)
    ) {
        let msg = match &result {
            Err(err) => err.to_string(),
            Ok(_) => "Cancelled".to_string(),
        };
        send_trzsz_fail(reader.io, &msg, newline).await;
    }
    let leftover = reader.take_remaining();
    (result, leftover)
}

async fn run_trzsz_download_inner<IO: TransferIo>(
    reader: &mut TrzszWireReader<'_, IO>,
    runtime_cfg: TrzszRuntimeConfig,
    newline: &str,
    transfer_id: u64,
    decision_rx: &mut Option<oneshot::Receiver<TransferDecision>>,
    cancel_rx: &mut watch::Receiver<bool>,
    on_event: &Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
) -> Result<TransferOutcome, TransferError> {
    on_event(TerminalTransferEvent::PromptRequired(
        TransferPromptRequest {
            transfer_id,
            protocol: TransferProtocol::Trzsz,
            direction: TransferDirection::Download,
            allow_directories: true,
            suggested_filename: None,
            file_size: None,
        },
    ));

    let dest_root = match wait_for_decision(decision_rx, cancel_rx).await {
        Ok(TransferDecision::AcceptDownload(DownloadTarget::Directory(dir))) => dir,
        Ok(TransferDecision::AcceptDownload(DownloadTarget::SingleFileOrDir {
            fallback_dir,
            ..
        })) => fallback_dir,
        _ => {
            let act = TrzszAction {
                lang: "en".to_string(),
                version: "1.1.0".to_string(),
                confirm: false,
                newline: newline.to_string(),
                protocol: 2,
            };
            if let Ok(json) = serde_json::to_vec(&act) {
                let _ = reader
                    .io
                    .write_all(&encode_trzsz_base64_line("ACT", &json, newline))
                    .await;
            }
            return Err(TransferError::Cancelled);
        }
    };

    std::fs::create_dir_all(&dest_root)?;

    let act = TrzszAction {
        lang: "en".to_string(),
        version: "1.1.0".to_string(),
        confirm: true,
        newline: newline.to_string(),
        protocol: 2,
    };
    let act_json = serde_json::to_vec(&act)
        .map_err(|err| TransferError::Protocol(format!("serialize #ACT failed: {err}")))?;
    reader
        .io
        .write_all(&encode_trzsz_base64_line("ACT", &act_json, newline))
        .await?;

    let cfg_frame = reader
        .expect_tag(&TrzszTag::Cfg, runtime_cfg.default_timeout, cancel_rx)
        .await?;
    let cfg_bytes = BASE64
        .decode(cfg_frame.value.trim())
        .map_err(|err| TransferError::Protocol(format!("invalid base64 in #CFG: {err}")))?;
    let remote_cfg: TrzszConfig = serde_json::from_slice(&cfg_bytes)
        .map_err(|err| TransferError::Protocol(format!("invalid JSON in #CFG: {err}")))?;
    let timeout = remote_cfg.effective_timeout(runtime_cfg.default_timeout);

    let num_frame = reader
        .expect_tag(&TrzszTag::Num, timeout, cancel_rx)
        .await?;
    let total_entries: usize = num_frame
        .value
        .trim()
        .parse()
        .map_err(|_| TransferError::Protocol("invalid #NUM value".to_string()))?;
    if total_entries > MAX_TRZSZ_FILES {
        return Err(TransferError::SizeLimitExceeded(format!(
            "trzsz download count {total_entries} exceeds {MAX_TRZSZ_FILES}"
        )));
    }
    reader
        .io
        .write_all(&encode_trzsz_line(
            "SUCC",
            &total_entries.to_string(),
            newline,
        ))
        .await?;

    let compress = remote_cfg.uses_compression();
    let mut files_received = 0usize;
    let mut total_bytes_received = 0u64;
    let mut last_saved_path: Option<PathBuf> = None;

    for idx in 0..total_entries {
        if *cancel_rx.borrow() {
            return Err(TransferError::Cancelled);
        }

        let name_frame = reader
            .expect_tag(&TrzszTag::Name, timeout, cancel_rx)
            .await?;
        let name_bytes = BASE64
            .decode(name_frame.value.trim())
            .map_err(|err| TransferError::Protocol(format!("invalid base64 in #NAME: {err}")))?;

        let (dest_path, display_name, is_dir) = if remote_cfg.directory {
            let entry: TrzszDirEntry = serde_json::from_slice(&name_bytes).map_err(|err| {
                TransferError::Protocol(format!("invalid directory #NAME JSON: {err}"))
            })?;
            let rel = validate_received_relative_path(&entry.path_name)?;
            let safe_path = resolve_safe_destination_path(&dest_root, &rel)?;
            let label = entry.path_name.join("/");
            (safe_path, label, entry.is_dir)
        } else {
            let raw_name = std::str::from_utf8(&name_bytes)
                .map_err(|_| TransferError::UnsafeFilename("non-UTF-8 #NAME".to_string()))?;
            let clean = validate_received_filename(raw_name)?;
            let safe_path = resolve_safe_destination_path(&dest_root, Path::new(&clean))?;
            (safe_path, clean, false)
        };

        if is_dir {
            std::fs::create_dir_all(&dest_path)?;
            reader
                .io
                .write_all(&encode_trzsz_base64_line(
                    "SUCC",
                    display_name.as_bytes(),
                    newline,
                ))
                .await?;
            continue;
        }

        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        reader
            .io
            .write_all(&encode_trzsz_base64_line(
                "SUCC",
                display_name.as_bytes(),
                newline,
            ))
            .await?;

        let size_frame = reader
            .expect_tag(&TrzszTag::Size, timeout, cancel_rx)
            .await?;
        let expected_size: u64 = size_frame
            .value
            .trim()
            .parse()
            .map_err(|_| TransferError::Protocol("invalid #SIZE value".to_string()))?;
        reader
            .io
            .write_all(&encode_trzsz_line(
                "SUCC",
                &expected_size.to_string(),
                newline,
            ))
            .await?;

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&dest_path)?;
        let mut hasher = Md5Hasher::new();
        let mut received = 0u64;
        let mut estimator = SpeedEstimator::new(Instant::now(), 0);

        emit_trzsz_progress(
            on_event,
            TrzszProgressUpdate {
                transfer_id,
                direction: TransferDirection::Download,
                stage: TransferStage::Transferring,
                file_name: &display_name,
                file_index: idx + 1,
                total_files: total_entries,
                bytes_transferred: 0,
                total_bytes: Some(expected_size),
                speed_bytes_per_sec: 0,
                eta_ms: None,
            },
        );

        while received < expected_size {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }
            let data_frame = reader
                .expect_tag(&TrzszTag::Data, timeout, cancel_rx)
                .await?;
            let chunk = if remote_cfg.binary {
                let raw_len: usize = data_frame.value.trim().parse().map_err(|_| {
                    TransferError::Protocol("invalid binary #DATA length".to_string())
                })?;
                let raw = reader.read_exact_bytes(raw_len, timeout, cancel_rx).await?;
                unescape_trzsz_binary(&raw, MAX_TRZSZ_DECOMPRESSED_BYTES)?
            } else {
                decode_trzsz_data_chunk(&data_frame.value, compress, MAX_TRZSZ_DECOMPRESSED_BYTES)?
            };

            if chunk.is_empty() {
                return Err(TransferError::Protocol(
                    "received empty trzsz #DATA chunk before file EOF".to_string(),
                ));
            }

            let next_received = received.saturating_add(chunk.len() as u64);
            if next_received > expected_size {
                return Err(TransferError::SizeLimitExceeded(format!(
                    "received bytes ({next_received}) exceed declared #SIZE ({expected_size})"
                )));
            }
            file.write_all(&chunk)?;
            hasher.update(&chunk);
            received = next_received;

            reader
                .io
                .write_all(&encode_trzsz_line(
                    "SUCC",
                    &chunk.len().to_string(),
                    newline,
                ))
                .await?;

            let now = Instant::now();
            if estimator.should_emit(now, PROGRESS_EMIT_INTERVAL) || received >= expected_size {
                let (speed, eta) = estimator.sample(now, received, Some(expected_size));
                emit_trzsz_progress(
                    on_event,
                    TrzszProgressUpdate {
                        transfer_id,
                        direction: TransferDirection::Download,
                        stage: TransferStage::Transferring,
                        file_name: &display_name,
                        file_index: idx + 1,
                        total_files: total_entries,
                        bytes_transferred: received,
                        total_bytes: Some(expected_size),
                        speed_bytes_per_sec: speed,
                        eta_ms: eta,
                    },
                );
            }
        }
        file.flush()?;
        drop(file);

        let md5_frame = reader
            .expect_tag(&TrzszTag::Md5, timeout, cancel_rx)
            .await?;
        let remote_md5 = BASE64
            .decode(md5_frame.value.trim())
            .map_err(|_| TransferError::Md5Mismatch)?;
        let local_md5 = hasher.finalize();
        if remote_md5.as_slice() != local_md5 {
            return Err(TransferError::Md5Mismatch);
        }
        reader
            .io
            .write_all(&encode_trzsz_base64_line("SUCC", &local_md5, newline))
            .await?;

        files_received += 1;
        total_bytes_received = total_bytes_received.saturating_add(received);
        last_saved_path = Some(dest_path);
    }

    let exit_frame = reader
        .expect_tag(&TrzszTag::Exit, timeout, cancel_rx)
        .await?;
    reader
        .io
        .write_all(&encode_trzsz_line("SUCC", exit_frame.value.trim(), newline))
        .await?;

    Ok(TransferOutcome::Completed {
        files: files_received,
        bytes: total_bytes_received,
        saved_path: last_saved_path.or(Some(dest_root)),
    })
}

#[derive(Clone, Copy)]
struct TrzszProgressUpdate<'a> {
    transfer_id: u64,
    direction: TransferDirection,
    stage: TransferStage,
    file_name: &'a str,
    file_index: usize,
    total_files: usize,
    bytes_transferred: u64,
    total_bytes: Option<u64>,
    speed_bytes_per_sec: u64,
    eta_ms: Option<u64>,
}

fn emit_trzsz_progress(
    on_event: &Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
    u: TrzszProgressUpdate<'_>,
) {
    on_event(TerminalTransferEvent::Progress(TransferProgress {
        transfer_id: u.transfer_id,
        protocol: TransferProtocol::Trzsz,
        direction: u.direction,
        stage: u.stage,
        file_name: u.file_name.to_string(),
        file_index: u.file_index,
        total_files: u.total_files,
        bytes_transferred: u.bytes_transferred,
        total_bytes: u.total_bytes,
        speed_bytes_per_sec: u.speed_bytes_per_sec,
        eta_ms: u.eta_ms,
        resumed_from_bytes: 0,
        error: None,
    }));
}
