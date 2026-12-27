//! Pure-Rust in-band terminal file transfer protocols (**ZMODEM** and **trzsz**),
//! streaming chunk-boundary-safe magic detection, and worker I/O orchestration.
//!
//! Works identically over local PTY and SSH (or any other [`pawsh_core::SessionTransport`])
//! by inspecting incoming terminal output bytes inside the background session worker,
//! hijacking the byte stream cleanly during active transfers, and restoring normal terminal
//! rendering immediately upon completion, cancel, or error.

pub mod detect;
pub mod trzsz;
pub mod util;
pub mod zmodem;
pub mod zmodem_codec;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use pawsh_core::{SessionId, TransportPluginEvent};
use tokio::sync::{mpsc, oneshot, watch};

pub use detect::{
    DETECT_CANDIDATE_TIMEOUT, DetectResult, DetectedTransfer, TransferDetector, TrzszMagic,
    TrzszMode,
};
pub use trzsz::{
    MAX_TRZSZ_CHUNK_BYTES, MAX_TRZSZ_DECOMPRESSED_BYTES, MAX_TRZSZ_FILES, MAX_TRZSZ_LINE_BYTES,
    TrzszConfig, TrzszDirEntry, TrzszFrame, TrzszRuntimeConfig, TrzszTag, fuzz_decode_trzsz_frame,
    run_trzsz_download, run_trzsz_upload,
};
pub use util::{
    MAX_FILENAME_BYTES, MAX_RELATIVE_PATH_BYTES, MAX_RELATIVE_PATH_DEPTH, Md5Hasher,
    SpeedEstimator, TransferError, crc16_xmodem, crc16_xmodem_update, crc32_ieee,
    crc32_ieee_update, md5_digest, resolve_safe_destination_path, validate_received_filename,
    validate_received_relative_path,
};
pub use zmodem::{
    CANFC32, CANFDX, CANOVIO, MAX_ZMODEM_FILE_META_LEN, MAX_ZMODEM_RETRIES,
    MAX_ZMODEM_SUBPACKET_LEN, ZBIN, ZBIN32, ZCAN_SEQ, ZCRCE, ZCRCG, ZCRCQ, ZCRCW, ZDLE, ZHEX, ZPAD,
    ZmodemConfig, ZmodemEncoding, ZmodemFrame, ZmodemFrameType, fuzz_decode_zmodem_frame,
    fuzz_decode_zmodem_subpacket, run_zmodem_receive, run_zmodem_send,
};

/// `TransportPluginEvent::transport_id` source identifier for terminal file transfer events.
pub const TERMINAL_TRANSFER_EVENT_SOURCE: &str = "terminal.transfer";

/// `TransportPluginEvent::kind` for typed [`TerminalTransferEvent`] notifications.
pub const TERMINAL_TRANSFER_EVENT_KIND: &str = "terminal.transfer.event";

/// Supported in-band terminal file transfer protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferProtocol {
    Zmodem,
    Trzsz,
}

impl TransferProtocol {
    /// Short protocol badge text.
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Zmodem => "ZMODEM",
            Self::Trzsz => "trzsz",
        }
    }
}

/// Direction of an in-band transfer from the local Pawsh client's perspective.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferDirection {
    /// Local client sends files to remote (`rz`, `trz`, `trz -d`).
    Upload,
    /// Local client receives files from remote (`sz`, `tsz`, `tsz -d`).
    Download,
}

/// Lifecycle phase of an active terminal transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferStage {
    AwaitingSelection,
    Negotiating,
    Transferring,
    Completed,
    Cancelled,
    Failed,
}

/// User-selected destination for an incoming download transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadTarget {
    /// Save all received files/trees inside this directory (standard for `tsz` and multi-file).
    Directory(PathBuf),
    /// Save the first file to `preferred_file` (from `prompt_for_new_path`) and any subsequent
    /// batch files inside `fallback_dir` using strictly sanitized filenames.
    SingleFileOrDir {
        preferred_file: PathBuf,
        fallback_dir: PathBuf,
    },
}

/// User response delivered from the UI layer to an active transfer awaiting file selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferDecision {
    AcceptUpload(Vec<PathBuf>),
    AcceptDownload(DownloadTarget),
    Cancel,
}

/// Prompt emitted to the UI when a detected remote transfer needs local file or save selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferPromptRequest {
    pub transfer_id: u64,
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub allow_directories: bool,
    pub suggested_filename: Option<String>,
    pub file_size: Option<u64>,
}

/// Throttled live progress snapshot emitted by a running transfer task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    pub transfer_id: u64,
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub stage: TransferStage,
    pub file_name: String,
    pub file_index: usize,
    pub total_files: usize,
    pub bytes_transferred: u64,
    pub total_bytes: Option<u64>,
    pub speed_bytes_per_sec: u64,
    pub eta_ms: Option<u64>,
    pub resumed_from_bytes: u64,
    pub error: Option<String>,
}

/// Final outcome of a completed, cancelled, or failed transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferOutcome {
    Completed {
        files: usize,
        bytes: u64,
        saved_path: Option<PathBuf>,
    },
    Cancelled,
    Failed(String),
}

/// Completion notification emitted when the transfer releases the terminal byte stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferCompletion {
    pub transfer_id: u64,
    pub protocol: TransferProtocol,
    pub direction: TransferDirection,
    pub outcome: TransferOutcome,
}

/// Typed events emitted over [`pawsh_core::SessionControlEvent::PluginEvent`] by `pawsh-term`'s
/// background transfer worker without modifying `pawsh-core`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalTransferEvent {
    PromptRequired(TransferPromptRequest),
    Progress(TransferProgress),
    Finished(TransferCompletion),
}

impl TerminalTransferEvent {
    /// Wraps this event into a [`TransportPluginEvent`] for [`pawsh_core::SessionControlEvent::PluginEvent`].
    #[must_use]
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        TransportPluginEvent::new(
            TERMINAL_TRANSFER_EVENT_SOURCE,
            session_id,
            TERMINAL_TRANSFER_EVENT_KIND,
            self,
        )
    }

    /// Downcasts a [`TransportPluginEvent`] if it originated from `pawsh-term` file transfers.
    #[must_use]
    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != TERMINAL_TRANSFER_EVENT_SOURCE {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }
}

/// Asynchronous byte-stream interface consumed by ZMODEM and trzsz transfer engines.
#[async_trait]
pub trait TransferIo: Send {
    /// Reads the next chunk of incoming remote bytes, returning `Ok(None)` on timeout.
    async fn read_chunk(&mut self, timeout: Duration) -> Result<Option<Bytes>, TransferError>;

    /// Writes `data` to the remote transport in FIFO order.
    async fn write_all(&mut self, data: &[u8]) -> Result<(), TransferError>;
}

/// Channel-backed [`TransferIo`] used by `SessionWorkerHandle` during active stream hijacking.
pub struct ChannelTransferIo {
    rx: mpsc::Receiver<Bytes>,
    write_fn: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
}

impl ChannelTransferIo {
    /// Constructs a new [`ChannelTransferIo`] over the hijacked worker stream and write sink.
    pub fn new(rx: mpsc::Receiver<Bytes>, write_fn: Arc<dyn Fn(Vec<u8>) + Send + Sync>) -> Self {
        Self { rx, write_fn }
    }

    /// Drains any unread buffered chunks that arrived after the transfer finished so they can
    /// be replayed into [`crate::engine::TerminalEngine`] without losing shell prompts.
    pub fn drain_remaining(&mut self) -> Vec<u8> {
        let mut leftover = Vec::new();
        while let Ok(chunk) = self.rx.try_recv() {
            leftover.extend_from_slice(&chunk);
        }
        leftover
    }
}

#[async_trait]
impl TransferIo for ChannelTransferIo {
    async fn read_chunk(&mut self, timeout: Duration) -> Result<Option<Bytes>, TransferError> {
        match tokio::time::timeout(timeout, self.rx.recv()).await {
            Ok(Some(chunk)) => Ok(Some(chunk)),
            Ok(None) => Err(TransferError::Closed),
            Err(_) => Ok(None),
        }
    }

    async fn write_all(&mut self, data: &[u8]) -> Result<(), TransferError> {
        if !data.is_empty() {
            (self.write_fn)(data.to_vec());
        }
        Ok(())
    }
}

/// Runtime context passed from `SessionWorkerHandle` into a spawned transfer task.
pub struct TransferSessionContext {
    pub transfer_id: u64,
    pub decision_rx: oneshot::Receiver<TransferDecision>,
    pub cancel_rx: watch::Receiver<bool>,
    pub on_event: Arc<dyn Fn(TerminalTransferEvent) + Send + Sync>,
}

impl TransferSessionContext {
    /// Emits a [`TerminalTransferEvent`] to the owning session's control channel.
    pub fn emit(&self, event: TerminalTransferEvent) {
        (self.on_event)(event);
    }

    /// Returns `true` if cancellation has already been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        *self.cancel_rx.borrow()
    }
}

/// Runs a newly detected ZMODEM or trzsz transfer to completion, returning any trailing bytes
/// received after protocol termination so the worker can resume normal terminal rendering.
pub async fn run_detected_transfer(
    detected: DetectedTransfer,
    mut io: ChannelTransferIo,
    ctx: TransferSessionContext,
) -> Vec<u8> {
    let transfer_id = ctx.transfer_id;
    let protocol = detected.protocol;
    let direction = detected.direction;
    let emit_final = Arc::clone(&ctx.on_event);

    let (outcome, leftover_from_proto) = match (protocol, direction) {
        (TransferProtocol::Zmodem, TransferDirection::Download) => {
            let (res, extra) = run_zmodem_receive(
                &mut io,
                &detected.initial_wire_bytes,
                detected.zmodem_frame,
                ZmodemConfig::default(),
                ctx,
            )
            .await;
            (map_transfer_result(res), extra)
        }
        (TransferProtocol::Zmodem, TransferDirection::Upload) => {
            let (res, extra) = run_zmodem_send(
                &mut io,
                &detected.initial_wire_bytes,
                detected.zmodem_frame,
                ZmodemConfig::default(),
                ctx,
            )
            .await;
            (map_transfer_result(res), extra)
        }
        (TransferProtocol::Trzsz, TransferDirection::Upload) => {
            let Some(magic) = detected.trzsz_magic else {
                emit_final(TerminalTransferEvent::Finished(TransferCompletion {
                    transfer_id,
                    protocol,
                    direction,
                    outcome: TransferOutcome::Failed("missing trzsz magic metadata".to_string()),
                }));
                return io.drain_remaining();
            };
            let (res, extra) = run_trzsz_upload(
                &mut io,
                &magic,
                &detected.initial_wire_bytes,
                TrzszRuntimeConfig::default(),
                ctx,
            )
            .await;
            (map_transfer_result(res), extra)
        }
        (TransferProtocol::Trzsz, TransferDirection::Download) => {
            let Some(magic) = detected.trzsz_magic else {
                emit_final(TerminalTransferEvent::Finished(TransferCompletion {
                    transfer_id,
                    protocol,
                    direction,
                    outcome: TransferOutcome::Failed("missing trzsz magic metadata".to_string()),
                }));
                return io.drain_remaining();
            };
            let (res, extra) = run_trzsz_download(
                &mut io,
                &magic,
                &detected.initial_wire_bytes,
                TrzszRuntimeConfig::default(),
                ctx,
            )
            .await;
            (map_transfer_result(res), extra)
        }
    };

    emit_final(TerminalTransferEvent::Finished(TransferCompletion {
        transfer_id,
        protocol,
        direction,
        outcome,
    }));

    let mut combined = leftover_from_proto;
    combined.extend_from_slice(&io.drain_remaining());
    combined
}

fn map_transfer_result(res: Result<TransferOutcome, TransferError>) -> TransferOutcome {
    match res {
        Ok(outcome) => outcome,
        Err(TransferError::Cancelled) => TransferOutcome::Cancelled,
        Err(err) => TransferOutcome::Failed(err.to_string()),
    }
}
