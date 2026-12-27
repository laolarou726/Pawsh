//! Pure-Rust ZMODEM async send (`rz`) and receive (`sz`) state machines.
//!
//! Codec primitives live in [`crate::transfer::zmodem_codec`] and are re-exported here so
//! callers have a single cohesive ZMODEM API while keeping every file compact (< 1,500 lines).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::transfer::util::{
    SpeedEstimator, TransferError, crc16_xmodem, crc16_xmodem_update, crc32_ieee,
    crc32_ieee_update, resolve_safe_destination_path, validate_received_filename,
};
use crate::transfer::{
    DownloadTarget, TerminalTransferEvent, TransferDecision, TransferDirection, TransferIo,
    TransferOutcome, TransferProgress, TransferPromptRequest, TransferProtocol,
    TransferSessionContext, TransferStage,
};

pub use crate::transfer::zmodem_codec::{
    CANFC32, CANFDX, CANOVIO, MAX_ZMODEM_FILE_META_LEN, MAX_ZMODEM_SUBPACKET_LEN, XOFF, XON, ZBIN,
    ZBIN32, ZCAN_SEQ, ZCRCE, ZCRCG, ZCRCQ, ZCRCW, ZDLE, ZDLEE, ZFileMetadata, ZHEX, ZPAD, ZRUB0,
    ZRUB1, ZmodemEncoding, ZmodemFrame, ZmodemFrameType, encode_data_subpacket,
    format_zfile_metadata, fuzz_decode_zmodem_frame, fuzz_decode_zmodem_subpacket,
    parse_zfile_metadata, zdle_escape_byte,
};
use crate::transfer::zmodem_codec::{MAX_HEADER_SCAN_BYTES, parse_hex_byte};

/// Maximum consecutive retry attempts per header or subpacket before aborting.
pub const MAX_ZMODEM_RETRIES: usize = 10;

/// Default outgoing data subpacket chunk size (`4 KiB`).
const DEFAULT_SEND_SUBPACKET_SIZE: usize = 4096;

/// How many nonstop `ZCRCG` subpackets to send before requesting a `ZCRCQ` checkpoint `ZACK`.
const SEND_ZCRCQ_INTERVAL: usize = 16;

/// Minimum UI progress update interval.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(60);

/// Runtime configuration for ZMODEM send and receive sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZmodemConfig {
    pub packet_timeout: Duration,
    pub idle_timeout: Duration,
    pub max_retries: usize,
    pub subpacket_size: usize,
    pub resume_partial: bool,
}

impl Default for ZmodemConfig {
    fn default() -> Self {
        Self {
            packet_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(60),
            max_retries: MAX_ZMODEM_RETRIES,
            subpacket_size: DEFAULT_SEND_SUBPACKET_SIZE,
            resume_partial: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Buffered Async Wire Reader
// ---------------------------------------------------------------------------

enum SubpacketOutcome {
    Data { payload: Vec<u8>, frame_end: u8 },
    CrcError,
    Cancelled,
}

enum ZdleByte {
    Byte(u8),
    FrameEnd(u8),
    Cancelled,
}

struct ZmodemWireReader<'a, IO: TransferIo> {
    io: &'a mut IO,
    buf: Vec<u8>,
    pos: usize,
    can_streak: usize,
}

impl<'a, IO: TransferIo> ZmodemWireReader<'a, IO> {
    fn new(io: &'a mut IO, initial_bytes: &[u8]) -> Self {
        Self {
            io,
            buf: initial_bytes.to_vec(),
            pos: 0,
            can_streak: 0,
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

    async fn read_byte(
        &mut self,
        deadline: Instant,
        cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<Option<u8>, TransferError> {
        loop {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }
            if self.pos < self.buf.len() {
                let b = self.buf[self.pos];
                self.pos += 1;
                self.compact_if_needed();
                return Ok(Some(b));
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(None);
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
                        None => return Ok(None),
                    }
                }
            }
        }
    }

    async fn read_zdle_data_byte(
        &mut self,
        deadline: Instant,
        cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<Option<ZdleByte>, TransferError> {
        loop {
            let Some(b) = self.read_byte(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            if matches!(b, XON | XOFF | 0x91 | 0x93) {
                continue;
            }
            if b != ZDLE {
                self.can_streak = 0;
                return Ok(Some(ZdleByte::Byte(b)));
            }
            self.can_streak += 1;
            if self.can_streak >= 5 {
                return Ok(Some(ZdleByte::Cancelled));
            }
            loop {
                let Some(next) = self.read_byte(deadline, cancel_rx).await? else {
                    return Ok(None);
                };
                if matches!(next, XON | XOFF | 0x91 | 0x93) {
                    continue;
                }
                if next == ZDLE {
                    self.can_streak += 1;
                    if self.can_streak >= 5 {
                        return Ok(Some(ZdleByte::Cancelled));
                    }
                    continue;
                }
                self.can_streak = 0;
                return match next {
                    ZCRCE | ZCRCG | ZCRCQ | ZCRCW => Ok(Some(ZdleByte::FrameEnd(next))),
                    ZRUB0 => Ok(Some(ZdleByte::Byte(0x7F))),
                    ZRUB1 => Ok(Some(ZdleByte::Byte(0xFF))),
                    other => Ok(Some(ZdleByte::Byte(other ^ 0x40))),
                };
            }
        }
    }

    async fn read_frame(
        &mut self,
        timeout: Duration,
        cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<Option<ZmodemFrame>, TransferError> {
        let deadline = Instant::now() + timeout;
        let mut scanned = 0usize;

        while scanned < MAX_HEADER_SCAN_BYTES {
            let Some(b) = self.read_byte(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            scanned += 1;

            if b == ZDLE {
                self.can_streak += 1;
                if self.can_streak >= 5 {
                    return Ok(Some(ZmodemFrame::zcan()));
                }
                continue;
            }
            self.can_streak = 0;

            if b != ZPAD {
                continue;
            }

            let Some(mut next) = self.read_byte(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            while next == ZPAD {
                scanned += 1;
                if scanned >= MAX_HEADER_SCAN_BYTES {
                    return Err(TransferError::SizeLimitExceeded(
                        "excessive ZPAD bytes".to_string(),
                    ));
                }
                let Some(v) = self.read_byte(deadline, cancel_rx).await? else {
                    return Ok(None);
                };
                next = v;
            }
            if next != ZDLE {
                continue;
            }

            let Some(enc) = self.read_byte(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            match enc {
                ZHEX => {
                    let mut hex_chars = [0u8; 14];
                    for slot in &mut hex_chars {
                        let Some(ch) = self.read_byte(deadline, cancel_rx).await? else {
                            return Ok(None);
                        };
                        *slot = ch;
                    }
                    let mut raw = [0u8; 7];
                    let mut hex_ok = true;
                    for (idx, slot) in raw.iter_mut().enumerate() {
                        if let Some(val) =
                            parse_hex_byte(hex_chars[idx * 2], hex_chars[idx * 2 + 1])
                        {
                            *slot = val;
                        } else {
                            hex_ok = false;
                            break;
                        }
                    }
                    if !hex_ok {
                        continue;
                    }
                    let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
                    let expected_crc = u16::from_be_bytes([raw[5], raw[6]]);
                    if crc16_xmodem(&header) != expected_crc {
                        return Err(TransferError::CrcMismatch);
                    }
                    let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or_else(|| {
                        TransferError::Protocol(format!("unknown ZHEX frame type {}", header[0]))
                    })?;
                    return Ok(Some(ZmodemFrame {
                        encoding: ZmodemEncoding::Hex,
                        frame_type,
                        params: [header[1], header[2], header[3], header[4]],
                    }));
                }
                ZBIN => {
                    let Some(raw) = self.read_exact_zdle::<7>(deadline, cancel_rx).await? else {
                        return Ok(None);
                    };
                    let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
                    let expected_crc = u16::from_be_bytes([raw[5], raw[6]]);
                    if crc16_xmodem(&header) != expected_crc {
                        return Err(TransferError::CrcMismatch);
                    }
                    let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or_else(|| {
                        TransferError::Protocol(format!("unknown ZBIN frame type {}", header[0]))
                    })?;
                    return Ok(Some(ZmodemFrame {
                        encoding: ZmodemEncoding::Bin16,
                        frame_type,
                        params: [header[1], header[2], header[3], header[4]],
                    }));
                }
                ZBIN32 => {
                    let Some(raw) = self.read_exact_zdle::<9>(deadline, cancel_rx).await? else {
                        return Ok(None);
                    };
                    let header = [raw[0], raw[1], raw[2], raw[3], raw[4]];
                    let expected_crc = u32::from_le_bytes([raw[5], raw[6], raw[7], raw[8]]);
                    if crc32_ieee(&header) != expected_crc {
                        return Err(TransferError::CrcMismatch);
                    }
                    let frame_type = ZmodemFrameType::from_u8(header[0]).ok_or_else(|| {
                        TransferError::Protocol(format!("unknown ZBIN32 frame type {}", header[0]))
                    })?;
                    return Ok(Some(ZmodemFrame {
                        encoding: ZmodemEncoding::Bin32,
                        frame_type,
                        params: [header[1], header[2], header[3], header[4]],
                    }));
                }
                ZDLE => {
                    self.can_streak = 2;
                }
                _ => {}
            }
        }

        Err(TransferError::SizeLimitExceeded(
            "exceeded ZMODEM header scan limit".to_string(),
        ))
    }

    async fn read_exact_zdle<const N: usize>(
        &mut self,
        deadline: Instant,
        cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<Option<[u8; N]>, TransferError> {
        let mut out = [0u8; N];
        for slot in &mut out {
            match self.read_zdle_data_byte(deadline, cancel_rx).await? {
                Some(ZdleByte::Byte(b)) => *slot = b,
                Some(ZdleByte::Cancelled) => return Err(TransferError::Cancelled),
                Some(ZdleByte::FrameEnd(_)) => {
                    return Err(TransferError::Protocol(
                        "unexpected subpacket end inside header/CRC".to_string(),
                    ));
                }
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    async fn read_subpacket(
        &mut self,
        use_crc32: bool,
        max_len: usize,
        timeout: Duration,
        cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<Option<SubpacketOutcome>, TransferError> {
        let deadline = Instant::now() + timeout;
        let mut payload = Vec::with_capacity(max_len.min(4096));

        let frame_end = loop {
            match self.read_zdle_data_byte(deadline, cancel_rx).await? {
                Some(ZdleByte::Byte(b)) => {
                    if payload.len() >= max_len {
                        return Err(TransferError::SizeLimitExceeded(format!(
                            "ZMODEM subpacket exceeded {max_len} bytes"
                        )));
                    }
                    payload.push(b);
                }
                Some(ZdleByte::FrameEnd(end)) => break end,
                Some(ZdleByte::Cancelled) => return Ok(Some(SubpacketOutcome::Cancelled)),
                None => return Ok(None),
            }
        };

        if use_crc32 {
            let Some(crc_bytes) = self.read_exact_zdle::<4>(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            let expected = u32::from_le_bytes(crc_bytes);
            let mut calc = 0xFFFF_FFFFu32;
            for &b in &payload {
                calc = crc32_ieee_update(calc, b);
            }
            calc = !crc32_ieee_update(calc, frame_end);
            if calc != expected {
                return Ok(Some(SubpacketOutcome::CrcError));
            }
        } else {
            let Some(crc_bytes) = self.read_exact_zdle::<2>(deadline, cancel_rx).await? else {
                return Ok(None);
            };
            let expected = u16::from_be_bytes(crc_bytes);
            let mut calc = 0u16;
            for &b in &payload {
                calc = crc16_xmodem_update(calc, b);
            }
            calc = crc16_xmodem_update(calc, frame_end);
            if calc != expected {
                return Ok(Some(SubpacketOutcome::CrcError));
            }
        }

        Ok(Some(SubpacketOutcome::Data { payload, frame_end }))
    }

    async fn drain_over_and_out(&mut self, cancel_rx: &mut tokio::sync::watch::Receiver<bool>) {
        let deadline = Instant::now() + Duration::from_millis(250);
        let mut saw_first_o = false;
        while let Ok(Some(b)) = self.read_byte(deadline, cancel_rx).await {
            if b == b'O' {
                if saw_first_o {
                    break;
                }
                saw_first_o = true;
            } else {
                saw_first_o = false;
            }
        }
    }
}

async fn send_zcan<IO: TransferIo>(io: &mut IO) {
    let _ = io.write_all(&ZCAN_SEQ).await;
}

async fn wait_for_decision(
    decision_rx: &mut Option<tokio::sync::oneshot::Receiver<TransferDecision>>,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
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
// ZMODEM Receive State Machine (remote `sz` -> local download)
// ---------------------------------------------------------------------------

/// Drives a complete ZMODEM receive session (`sz` on remote) over `io`.
pub async fn run_zmodem_receive<IO: TransferIo>(
    io: &mut IO,
    initial_wire_bytes: &[u8],
    _initial_frame: Option<ZmodemFrame>,
    config: ZmodemConfig,
    ctx: TransferSessionContext,
) -> (Result<TransferOutcome, TransferError>, Vec<u8>) {
    let mut reader = ZmodemWireReader::new(io, initial_wire_bytes);
    let mut decision_rx = Some(ctx.decision_rx);
    let mut cancel_rx = ctx.cancel_rx;
    let transfer_id = ctx.transfer_id;
    let on_event = ctx.on_event;

    let result = run_zmodem_receive_inner(
        &mut reader,
        config,
        transfer_id,
        &mut decision_rx,
        &mut cancel_rx,
        &on_event,
    )
    .await;

    if matches!(
        result,
        Err(TransferError::Cancelled | TransferError::UnsafeFilename(_))
    ) {
        send_zcan(reader.io).await;
    }
    let leftover = reader.take_remaining();
    (result, leftover)
}

async fn run_zmodem_receive_inner<IO: TransferIo>(
    reader: &mut ZmodemWireReader<'_, IO>,
    config: ZmodemConfig,
    transfer_id: u64,
    decision_rx: &mut Option<tokio::sync::oneshot::Receiver<TransferDecision>>,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    on_event: &std::sync::Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
) -> Result<TransferOutcome, TransferError> {
    let zrinit = ZmodemFrame::zrinit_default().encode();
    reader.io.write_all(&zrinit).await?;

    let mut download_target: Option<DownloadTarget> = None;
    let mut files_completed = 0usize;
    let mut total_bytes_completed = 0u64;
    let mut last_saved_path: Option<PathBuf> = None;
    let mut retries = 0usize;
    let mut sinit_seen = false;
    let mut last_activity = Instant::now();

    loop {
        if *cancel_rx.borrow() {
            return Err(TransferError::Cancelled);
        }
        if last_activity.elapsed() > config.idle_timeout {
            return Err(TransferError::Timeout(
                "ZMODEM receive idle timeout".to_string(),
            ));
        }

        let frame = match reader.read_frame(config.packet_timeout, cancel_rx).await {
            Ok(Some(f)) => f,
            Ok(None) => {
                retries += 1;
                if retries > config.max_retries {
                    return Err(TransferError::Timeout(
                        "timed out waiting for ZMODEM sender frame".to_string(),
                    ));
                }
                reader.io.write_all(&zrinit).await?;
                continue;
            }
            Err(TransferError::CrcMismatch) => {
                retries += 1;
                if retries > config.max_retries {
                    return Err(TransferError::CrcMismatch);
                }
                let nak = ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Nak, 0)
                    .encode();
                reader.io.write_all(&nak).await?;
                continue;
            }
            Err(err) => return Err(err),
        };

        match frame.frame_type {
            ZmodemFrameType::RqInit => {
                retries += 1;
                if retries > config.max_retries {
                    return Err(TransferError::Protocol(
                        "too many repeated ZRQINIT frames without ZFILE".to_string(),
                    ));
                }
                reader.io.write_all(&zrinit).await?;
            }
            ZmodemFrameType::SInit => {
                let _ = reader
                    .read_subpacket(
                        frame.uses_crc32(),
                        MAX_ZMODEM_FILE_META_LEN,
                        config.packet_timeout,
                        cancel_rx,
                    )
                    .await?;
                if sinit_seen {
                    retries += 1;
                    if retries > config.max_retries {
                        return Err(TransferError::Protocol(
                            "too many repeated ZSINIT frames".to_string(),
                        ));
                    }
                } else {
                    sinit_seen = true;
                    last_activity = Instant::now();
                }
                let ack = ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Ack, 0)
                    .encode();
                reader.io.write_all(&ack).await?;
            }
            ZmodemFrameType::File => {
                let sub = reader
                    .read_subpacket(
                        frame.uses_crc32(),
                        MAX_ZMODEM_FILE_META_LEN,
                        config.packet_timeout,
                        cancel_rx,
                    )
                    .await?;
                let meta_bytes = match sub {
                    Some(SubpacketOutcome::Data { payload, .. }) => payload,
                    Some(SubpacketOutcome::CrcError) | None => {
                        retries += 1;
                        if retries > config.max_retries {
                            return Err(TransferError::CrcMismatch);
                        }
                        let nak = ZmodemFrame::with_position(
                            ZmodemEncoding::Hex,
                            ZmodemFrameType::Nak,
                            0,
                        )
                        .encode();
                        reader.io.write_all(&nak).await?;
                        continue;
                    }
                    Some(SubpacketOutcome::Cancelled) => return Err(TransferError::Cancelled),
                };

                let meta = parse_zfile_metadata(&meta_bytes)?;
                let clean_name = validate_received_filename(&meta.raw_name)?;

                if download_target.is_none() {
                    on_event(TerminalTransferEvent::PromptRequired(
                        TransferPromptRequest {
                            transfer_id,
                            protocol: TransferProtocol::Zmodem,
                            direction: TransferDirection::Download,
                            allow_directories: false,
                            suggested_filename: Some(clean_name.clone()),
                            file_size: meta.size,
                        },
                    ));
                    match wait_for_decision(decision_rx, cancel_rx).await? {
                        TransferDecision::AcceptDownload(target) => {
                            download_target = Some(target);
                        }
                        TransferDecision::AcceptUpload(_) | TransferDecision::Cancel => {
                            return Err(TransferError::Cancelled);
                        }
                    }
                }

                let dest_path = resolve_zmodem_file_path(
                    download_target.as_ref().ok_or(TransferError::Cancelled)?,
                    &clean_name,
                    files_completed,
                )?;
                if let Some(parent) = dest_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }

                let (mut file, mut offset, resumed_from) =
                    open_receive_file_with_resume(&dest_path, meta.size, config.resume_partial)?;

                let mut estimator = SpeedEstimator::new(Instant::now(), offset);
                emit_zmodem_progress(
                    on_event,
                    ZmodemProgressUpdate {
                        transfer_id,
                        direction: TransferDirection::Download,
                        stage: TransferStage::Transferring,
                        file_name: &clean_name,
                        file_index: files_completed + 1,
                        total_files: 0,
                        bytes_transferred: offset,
                        total_bytes: meta.size,
                        speed_bytes_per_sec: 0,
                        eta_ms: None,
                        resumed_from_bytes: resumed_from,
                    },
                );

                let zrpos = ZmodemFrame::with_position(
                    ZmodemEncoding::Hex,
                    ZmodemFrameType::RPos,
                    u32::try_from(offset).unwrap_or(u32::MAX),
                )
                .encode();
                reader.io.write_all(&zrpos).await?;

                let mut recv_state = ZmodemFileReceiveState {
                    file: &mut file,
                    offset: &mut offset,
                    resumed_from,
                    file_name: &clean_name,
                    file_index: files_completed + 1,
                    expected_size: meta.size,
                    config,
                    transfer_id,
                    estimator: &mut estimator,
                };
                let file_bytes =
                    receive_single_zmodem_file(reader, &mut recv_state, cancel_rx, on_event)
                        .await?;
                file.flush()?;
                drop(file);

                files_completed += 1;
                total_bytes_completed = total_bytes_completed.saturating_add(file_bytes);
                last_saved_path = Some(dest_path);
                retries = 0;
                last_activity = Instant::now();

                reader.io.write_all(&zrinit).await?;
            }
            ZmodemFrameType::Fin => {
                let zfin = ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Fin, 0)
                    .encode();
                reader.io.write_all(&zfin).await?;
                reader.drain_over_and_out(cancel_rx).await;
                return Ok(TransferOutcome::Completed {
                    files: files_completed,
                    bytes: total_bytes_completed,
                    saved_path: last_saved_path,
                });
            }
            ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                return Err(TransferError::Cancelled);
            }
            ZmodemFrameType::FErr => {
                return Err(TransferError::RemoteError(
                    "remote sender reported file error (ZFERR)".to_string(),
                ));
            }
            other => {
                retries += 1;
                if retries > config.max_retries {
                    return Err(TransferError::Protocol(format!(
                        "too many unexpected ZMODEM frames in receive loop ({other:?})"
                    )));
                }
            }
        }
    }
}

fn resolve_zmodem_file_path(
    target: &DownloadTarget,
    clean_name: &str,
    file_index: usize,
) -> Result<PathBuf, TransferError> {
    match target {
        DownloadTarget::Directory(dir) => resolve_safe_destination_path(dir, Path::new(clean_name)),
        DownloadTarget::SingleFileOrDir {
            preferred_file,
            fallback_dir,
        } => {
            if file_index == 0 {
                if let Ok(meta) = std::fs::symlink_metadata(preferred_file)
                    && meta.file_type().is_symlink()
                {
                    return Err(TransferError::UnsafeFilename(format!(
                        "refusing to overwrite symlink: {}",
                        preferred_file.display()
                    )));
                }
                Ok(preferred_file.clone())
            } else {
                resolve_safe_destination_path(fallback_dir, Path::new(clean_name))
            }
        }
    }
}

fn open_receive_file_with_resume(
    path: &Path,
    expected_size: Option<u64>,
    resume_partial: bool,
) -> Result<(File, u64, u64), TransferError> {
    if resume_partial
        && let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.is_file()
    {
        let existing_len = meta.len();
        let can_resume = existing_len > 0
            && existing_len < u64::from(u32::MAX)
            && expected_size.is_none_or(|exp| existing_len < exp);
        if can_resume {
            let mut f = OpenOptions::new().read(true).write(true).open(path)?;
            f.seek(SeekFrom::Start(existing_len))?;
            return Ok((f, existing_len, existing_len));
        }
    }

    let f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)?;
    Ok((f, 0, 0))
}

struct ZmodemFileReceiveState<'a> {
    file: &'a mut File,
    offset: &'a mut u64,
    resumed_from: u64,
    file_name: &'a str,
    file_index: usize,
    expected_size: Option<u64>,
    config: ZmodemConfig,
    transfer_id: u64,
    estimator: &'a mut SpeedEstimator,
}

async fn receive_single_zmodem_file<IO: TransferIo>(
    reader: &mut ZmodemWireReader<'_, IO>,
    state: &mut ZmodemFileReceiveState<'_>,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    on_event: &std::sync::Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
) -> Result<u64, TransferError> {
    let mut retries = 0usize;
    let mut last_activity = Instant::now();

    loop {
        if *cancel_rx.borrow() {
            return Err(TransferError::Cancelled);
        }
        if last_activity.elapsed() > state.config.idle_timeout {
            return Err(TransferError::Timeout(
                "ZMODEM file receive idle timeout".to_string(),
            ));
        }

        let frame = match reader
            .read_frame(state.config.packet_timeout, cancel_rx)
            .await
        {
            Ok(Some(f)) => f,
            Ok(None) | Err(TransferError::CrcMismatch) => {
                retries += 1;
                if retries > state.config.max_retries {
                    return Err(TransferError::Timeout(
                        "too many retries waiting for ZDATA/ZEOF".to_string(),
                    ));
                }
                let zrpos = ZmodemFrame::with_position(
                    ZmodemEncoding::Hex,
                    ZmodemFrameType::RPos,
                    u32::try_from(*state.offset).unwrap_or(u32::MAX),
                )
                .encode();
                reader.io.write_all(&zrpos).await?;
                continue;
            }
            Err(err) => return Err(err),
        };

        match frame.frame_type {
            ZmodemFrameType::Data => {
                let data_pos = u64::from(frame.position());
                if data_pos != *state.offset {
                    retries += 1;
                    if retries > state.config.max_retries {
                        return Err(TransferError::Protocol(format!(
                            "ZDATA offset mismatch (expected {}, got {data_pos})",
                            *state.offset
                        )));
                    }
                    let zrpos = ZmodemFrame::with_position(
                        ZmodemEncoding::Hex,
                        ZmodemFrameType::RPos,
                        u32::try_from(*state.offset).unwrap_or(u32::MAX),
                    )
                    .encode();
                    reader.io.write_all(&zrpos).await?;
                    continue;
                }

                let use_crc32 = frame.uses_crc32();
                loop {
                    match reader
                        .read_subpacket(
                            use_crc32,
                            MAX_ZMODEM_SUBPACKET_LEN,
                            state.config.packet_timeout,
                            cancel_rx,
                        )
                        .await?
                    {
                        Some(SubpacketOutcome::Data { payload, frame_end }) => {
                            if payload.is_empty() {
                                retries += 1;
                                if retries > state.config.max_retries {
                                    return Err(TransferError::Protocol(
                                        "too many empty ZMODEM ZDATA subpackets".to_string(),
                                    ));
                                }
                            } else {
                                retries = 0;
                                last_activity = Instant::now();
                                state.file.write_all(&payload)?;
                                *state.offset = state.offset.saturating_add(payload.len() as u64);
                            }
                            let now = Instant::now();
                            if state.estimator.should_emit(now, PROGRESS_EMIT_INTERVAL) {
                                let (speed, eta) =
                                    state
                                        .estimator
                                        .sample(now, *state.offset, state.expected_size);
                                emit_zmodem_progress(
                                    on_event,
                                    ZmodemProgressUpdate {
                                        transfer_id: state.transfer_id,
                                        direction: TransferDirection::Download,
                                        stage: TransferStage::Transferring,
                                        file_name: state.file_name,
                                        file_index: state.file_index,
                                        total_files: 0,
                                        bytes_transferred: *state.offset,
                                        total_bytes: state.expected_size,
                                        speed_bytes_per_sec: speed,
                                        eta_ms: eta,
                                        resumed_from_bytes: state.resumed_from,
                                    },
                                );
                            }
                            if matches!(frame_end, ZCRCQ | ZCRCW) {
                                let zack = ZmodemFrame::with_position(
                                    ZmodemEncoding::Hex,
                                    ZmodemFrameType::Ack,
                                    u32::try_from(*state.offset).unwrap_or(u32::MAX),
                                )
                                .encode();
                                reader.io.write_all(&zack).await?;
                            }
                            if matches!(frame_end, ZCRCE | ZCRCW) {
                                break;
                            }
                        }
                        Some(SubpacketOutcome::CrcError) | None => {
                            retries += 1;
                            if retries > state.config.max_retries {
                                return Err(TransferError::CrcMismatch);
                            }
                            let zrpos = ZmodemFrame::with_position(
                                ZmodemEncoding::Hex,
                                ZmodemFrameType::RPos,
                                u32::try_from(*state.offset).unwrap_or(u32::MAX),
                            )
                            .encode();
                            reader.io.write_all(&zrpos).await?;
                            break;
                        }
                        Some(SubpacketOutcome::Cancelled) => return Err(TransferError::Cancelled),
                    }
                }
            }
            ZmodemFrameType::Eof => {
                let eof_pos = u64::from(frame.position());
                if eof_pos != *state.offset {
                    retries += 1;
                    if retries > state.config.max_retries {
                        return Err(TransferError::Protocol(format!(
                            "ZEOF position mismatch (expected {}, got {eof_pos})",
                            *state.offset
                        )));
                    }
                    let zrpos = ZmodemFrame::with_position(
                        ZmodemEncoding::Hex,
                        ZmodemFrameType::RPos,
                        u32::try_from(*state.offset).unwrap_or(u32::MAX),
                    )
                    .encode();
                    reader.io.write_all(&zrpos).await?;
                    continue;
                }
                let now = Instant::now();
                let (speed, _) = state
                    .estimator
                    .sample(now, *state.offset, Some(*state.offset));
                emit_zmodem_progress(
                    on_event,
                    ZmodemProgressUpdate {
                        transfer_id: state.transfer_id,
                        direction: TransferDirection::Download,
                        stage: TransferStage::Transferring,
                        file_name: state.file_name,
                        file_index: state.file_index,
                        total_files: 0,
                        bytes_transferred: *state.offset,
                        total_bytes: Some(*state.offset),
                        speed_bytes_per_sec: speed,
                        eta_ms: Some(0),
                        resumed_from_bytes: state.resumed_from,
                    },
                );
                return Ok(*state.offset);
            }
            ZmodemFrameType::File => {
                let _ = reader
                    .read_subpacket(
                        frame.uses_crc32(),
                        MAX_ZMODEM_FILE_META_LEN,
                        state.config.packet_timeout,
                        cancel_rx,
                    )
                    .await?;
                retries += 1;
                if retries > state.config.max_retries {
                    return Err(TransferError::Protocol(
                        "too many repeated ZFILE frames during file receive".to_string(),
                    ));
                }
                let zrpos = ZmodemFrame::with_position(
                    ZmodemEncoding::Hex,
                    ZmodemFrameType::RPos,
                    u32::try_from(*state.offset).unwrap_or(u32::MAX),
                )
                .encode();
                reader.io.write_all(&zrpos).await?;
            }
            ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                return Err(TransferError::Cancelled);
            }
            ZmodemFrameType::FErr => {
                return Err(TransferError::RemoteError(
                    "remote sender reported file error (ZFERR)".to_string(),
                ));
            }
            other => {
                retries += 1;
                if retries > state.config.max_retries {
                    return Err(TransferError::Protocol(format!(
                        "too many unexpected ZMODEM frames during file receive ({other:?})"
                    )));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// ZMODEM Send State Machine (remote `rz` -> local upload)
// ---------------------------------------------------------------------------

/// Drives a complete ZMODEM send session (`rz` on remote) over `io`.
pub async fn run_zmodem_send<IO: TransferIo>(
    io: &mut IO,
    initial_wire_bytes: &[u8],
    initial_frame: Option<ZmodemFrame>,
    config: ZmodemConfig,
    ctx: TransferSessionContext,
) -> (Result<TransferOutcome, TransferError>, Vec<u8>) {
    let mut reader = ZmodemWireReader::new(io, initial_wire_bytes);
    let mut decision_rx = Some(ctx.decision_rx);
    let mut cancel_rx = ctx.cancel_rx;
    let transfer_id = ctx.transfer_id;
    let on_event = ctx.on_event;

    let result = run_zmodem_send_inner(
        &mut reader,
        initial_frame,
        config,
        transfer_id,
        &mut decision_rx,
        &mut cancel_rx,
        &on_event,
    )
    .await;

    if matches!(result, Err(TransferError::Cancelled)) {
        send_zcan(reader.io).await;
    }
    let leftover = reader.take_remaining();
    (result, leftover)
}

async fn run_zmodem_send_inner<IO: TransferIo>(
    reader: &mut ZmodemWireReader<'_, IO>,
    initial_frame: Option<ZmodemFrame>,
    config: ZmodemConfig,
    transfer_id: u64,
    decision_rx: &mut Option<tokio::sync::oneshot::Receiver<TransferDecision>>,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
    on_event: &std::sync::Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
) -> Result<TransferOutcome, TransferError> {
    on_event(TerminalTransferEvent::PromptRequired(
        TransferPromptRequest {
            transfer_id,
            protocol: TransferProtocol::Zmodem,
            direction: TransferDirection::Upload,
            allow_directories: false,
            suggested_filename: None,
            file_size: None,
        },
    ));

    let paths = match wait_for_decision(decision_rx, cancel_rx).await? {
        TransferDecision::AcceptUpload(p) if !p.is_empty() => p,
        _ => return Err(TransferError::Cancelled),
    };

    let mut files_to_send: Vec<(PathBuf, String, u64, u64)> = Vec::with_capacity(paths.len());
    let mut total_batch_bytes = 0u64;
    for p in paths {
        let meta = std::fs::metadata(&p)?;
        if !meta.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| TransferError::UnsafeFilename("invalid local filename".to_string()))?
            .to_string();
        let len = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        total_batch_bytes = total_batch_bytes.saturating_add(len);
        files_to_send.push((p, name, len, mtime));
    }

    if files_to_send.is_empty() {
        return Err(TransferError::Cancelled);
    }

    let mut receiver_zrinit = initial_frame.filter(|f| f.frame_type == ZmodemFrameType::RInit);
    if receiver_zrinit.is_none() {
        let zrqinit =
            ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::RqInit, 0).encode();
        for _ in 0..=config.max_retries {
            reader.io.write_all(&zrqinit).await?;
            match reader.read_frame(config.packet_timeout, cancel_rx).await? {
                Some(f) if f.frame_type == ZmodemFrameType::RInit => {
                    receiver_zrinit = Some(f);
                    break;
                }
                Some(f)
                    if matches!(f.frame_type, ZmodemFrameType::Can | ZmodemFrameType::Abort) =>
                {
                    return Err(TransferError::Cancelled);
                }
                _ => {}
            }
        }
    }

    let zrinit = receiver_zrinit
        .ok_or_else(|| TransferError::Timeout("timed out waiting for remote ZRINIT".to_string()))?;
    let use_crc32 = (zrinit.zf0() & CANFC32) != 0;
    let bin_encoding = if use_crc32 {
        ZmodemEncoding::Bin32
    } else {
        ZmodemEncoding::Bin16
    };

    let total_files = files_to_send.len();
    let mut files_sent = 0usize;
    let mut total_bytes_sent = 0u64;
    let mut remaining_bytes = total_batch_bytes;

    for (idx, (path, name, file_len, mtime)) in files_to_send.into_iter().enumerate() {
        if *cancel_rx.borrow() {
            return Err(TransferError::Cancelled);
        }
        let files_remaining = total_files.saturating_sub(idx);
        let zfile_hdr =
            ZmodemFrame::with_flags(bin_encoding, ZmodemFrameType::File, 0, 0, 0, 0).encode();
        let meta_payload =
            format_zfile_metadata(&name, file_len, mtime, files_remaining, remaining_bytes);
        let meta_sub = encode_data_subpacket(&meta_payload, ZCRCW, use_crc32);

        let mut start_offset: Option<u64> = None;
        let mut skipped = false;
        for _ in 0..=config.max_retries {
            reader.io.write_all(&zfile_hdr).await?;
            reader.io.write_all(&meta_sub).await?;

            let resp = match reader.read_frame(config.packet_timeout, cancel_rx).await {
                Ok(Some(f)) => f,
                Ok(None) | Err(TransferError::CrcMismatch) => continue,
                Err(err) => return Err(err),
            };
            match resp.frame_type {
                ZmodemFrameType::RPos => {
                    let requested = u64::from(resp.position());
                    if requested > file_len {
                        return Err(TransferError::Protocol(format!(
                            "remote ZRPOS {requested} exceeds file size {file_len}"
                        )));
                    }
                    start_offset = Some(requested);
                    break;
                }
                ZmodemFrameType::Skip => {
                    skipped = true;
                    break;
                }
                ZmodemFrameType::RInit => {
                    if let Ok(Some(f2)) = reader.read_frame(config.packet_timeout, cancel_rx).await
                    {
                        match f2.frame_type {
                            ZmodemFrameType::RPos => {
                                let requested = u64::from(f2.position());
                                if requested > file_len {
                                    return Err(TransferError::Protocol(format!(
                                        "remote ZRPOS {requested} exceeds file size {file_len}"
                                    )));
                                }
                                start_offset = Some(requested);
                                break;
                            }
                            ZmodemFrameType::Skip => {
                                skipped = true;
                                break;
                            }
                            ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                                return Err(TransferError::Cancelled);
                            }
                            _ => {}
                        }
                    }
                }
                ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                    return Err(TransferError::Cancelled);
                }
                _ => {}
            }
        }

        remaining_bytes = remaining_bytes.saturating_sub(file_len);
        if skipped {
            continue;
        }
        let mut offset = start_offset.ok_or_else(|| {
            TransferError::Timeout("timed out waiting for ZRPOS after ZFILE".to_string())
        })?;
        let resumed_from = offset;

        let mut file = File::open(&path)?;
        if offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }

        let mut estimator = SpeedEstimator::new(Instant::now(), offset);
        emit_zmodem_progress(
            on_event,
            ZmodemProgressUpdate {
                transfer_id,
                direction: TransferDirection::Upload,
                stage: TransferStage::Transferring,
                file_name: &name,
                file_index: idx + 1,
                total_files,
                bytes_transferred: offset,
                total_bytes: Some(file_len),
                speed_bytes_per_sec: 0,
                eta_ms: None,
                resumed_from_bytes: resumed_from,
            },
        );

        let sub_size = config
            .subpacket_size
            .clamp(128, MAX_ZMODEM_SUBPACKET_LEN.min(16 * 1024));
        let mut chunk_buf = vec![0u8; sub_size];
        let mut retries = 0usize;

        'file_transfer: loop {
            if *cancel_rx.borrow() {
                return Err(TransferError::Cancelled);
            }

            if offset < file_len {
                let zdata = ZmodemFrame::with_position(
                    bin_encoding,
                    ZmodemFrameType::Data,
                    u32::try_from(offset).unwrap_or(u32::MAX),
                )
                .encode();
                reader.io.write_all(&zdata).await?;

                let mut subpackets_since_ack = 0usize;
                while offset < file_len {
                    if *cancel_rx.borrow() {
                        return Err(TransferError::Cancelled);
                    }
                    let n = file.read(&mut chunk_buf)?;
                    if n == 0 {
                        break;
                    }
                    let next_offset = offset.saturating_add(n as u64);
                    subpackets_since_ack += 1;
                    let is_eof = next_offset >= file_len;
                    let frame_end = if is_eof {
                        ZCRCE
                    } else if subpackets_since_ack >= SEND_ZCRCQ_INTERVAL {
                        subpackets_since_ack = 0;
                        ZCRCQ
                    } else {
                        ZCRCG
                    };

                    let encoded = encode_data_subpacket(&chunk_buf[..n], frame_end, use_crc32);
                    reader.io.write_all(&encoded).await?;
                    offset = next_offset;

                    let now = Instant::now();
                    if estimator.should_emit(now, PROGRESS_EMIT_INTERVAL) || is_eof {
                        let (speed, eta) = estimator.sample(now, offset, Some(file_len));
                        emit_zmodem_progress(
                            on_event,
                            ZmodemProgressUpdate {
                                transfer_id,
                                direction: TransferDirection::Upload,
                                stage: TransferStage::Transferring,
                                file_name: &name,
                                file_index: idx + 1,
                                total_files,
                                bytes_transferred: offset,
                                total_bytes: Some(file_len),
                                speed_bytes_per_sec: speed,
                                eta_ms: eta,
                                resumed_from_bytes: resumed_from,
                            },
                        );
                    }

                    if frame_end == ZCRCQ {
                        match reader.read_frame(config.packet_timeout, cancel_rx).await {
                            Ok(Some(resp)) => match resp.frame_type {
                                ZmodemFrameType::Ack => {
                                    retries = 0;
                                }
                                ZmodemFrameType::RPos => {
                                    let rewind = u64::from(resp.position());
                                    if rewind > file_len {
                                        return Err(TransferError::Protocol(format!(
                                            "remote rewind ZRPOS {rewind} exceeds file size {file_len}"
                                        )));
                                    }
                                    retries += 1;
                                    if retries > config.max_retries {
                                        return Err(TransferError::CrcMismatch);
                                    }
                                    offset = rewind;
                                    file.seek(SeekFrom::Start(offset))?;
                                    continue 'file_transfer;
                                }
                                ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                                    return Err(TransferError::Cancelled);
                                }
                                other => {
                                    retries += 1;
                                    if retries > config.max_retries {
                                        return Err(TransferError::Protocol(format!(
                                            "too many unexpected ZMODEM frames awaiting ZACK ({other:?})"
                                        )));
                                    }
                                }
                            },
                            Ok(None) => {
                                retries += 1;
                                if retries > config.max_retries {
                                    return Err(TransferError::Timeout(
                                        "timed out waiting for ZACK".to_string(),
                                    ));
                                }
                            }
                            Err(TransferError::CrcMismatch) => {
                                retries += 1;
                                if retries > config.max_retries {
                                    return Err(TransferError::CrcMismatch);
                                }
                            }
                            Err(err) => return Err(err),
                        }
                    }
                }
            }

            let zeof = ZmodemFrame::with_position(
                bin_encoding,
                ZmodemFrameType::Eof,
                u32::try_from(offset).unwrap_or(u32::MAX),
            )
            .encode();
            reader.io.write_all(&zeof).await?;

            match reader.read_frame(config.packet_timeout, cancel_rx).await {
                Ok(Some(resp)) => match resp.frame_type {
                    ZmodemFrameType::RInit => break 'file_transfer,
                    ZmodemFrameType::RPos => {
                        let rewind = u64::from(resp.position());
                        if rewind > file_len {
                            return Err(TransferError::Protocol(format!(
                                "remote ZRPOS {rewind} exceeds file size {file_len}"
                            )));
                        }
                        retries += 1;
                        if retries > config.max_retries {
                            return Err(TransferError::CrcMismatch);
                        }
                        offset = rewind;
                        file.seek(SeekFrom::Start(offset))?;
                    }
                    ZmodemFrameType::Can | ZmodemFrameType::Abort => {
                        return Err(TransferError::Cancelled);
                    }
                    other => {
                        retries += 1;
                        if retries > config.max_retries {
                            return Err(TransferError::Protocol(format!(
                                "too many unexpected ZMODEM frames after ZEOF ({other:?})"
                            )));
                        }
                    }
                },
                Ok(None) | Err(TransferError::CrcMismatch) => {
                    retries += 1;
                    if retries > config.max_retries {
                        return Err(TransferError::Timeout(
                            "timed out waiting for ZRINIT after ZEOF".to_string(),
                        ));
                    }
                }
                Err(err) => return Err(err),
            }
        }

        files_sent += 1;
        total_bytes_sent = total_bytes_sent.saturating_add(file_len);
    }

    let zfin = ZmodemFrame::with_position(ZmodemEncoding::Hex, ZmodemFrameType::Fin, 0).encode();
    for _ in 0..=3 {
        reader.io.write_all(&zfin).await?;
        if let Ok(Some(resp)) = reader.read_frame(config.packet_timeout, cancel_rx).await
            && resp.frame_type == ZmodemFrameType::Fin
        {
            reader.io.write_all(b"OO").await?;
            break;
        }
    }

    Ok(TransferOutcome::Completed {
        files: files_sent,
        bytes: total_bytes_sent,
        saved_path: None,
    })
}

#[derive(Clone, Copy)]
struct ZmodemProgressUpdate<'a> {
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
    resumed_from_bytes: u64,
}

fn emit_zmodem_progress(
    on_event: &std::sync::Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
    u: ZmodemProgressUpdate<'_>,
) {
    on_event(TerminalTransferEvent::Progress(TransferProgress {
        transfer_id: u.transfer_id,
        protocol: TransferProtocol::Zmodem,
        direction: u.direction,
        stage: u.stage,
        file_name: u.file_name.to_string(),
        file_index: u.file_index,
        total_files: u.total_files,
        bytes_transferred: u.bytes_transferred,
        total_bytes: u.total_bytes,
        speed_bytes_per_sec: u.speed_bytes_per_sec,
        eta_ms: u.eta_ms,
        resumed_from_bytes: u.resumed_from_bytes,
        error: None,
    }));
}
