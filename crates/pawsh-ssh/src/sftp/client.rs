//! Pipelined asynchronous SFTP v3 client with multiplexed request/response dispatch.

use crate::session::{LiveSshSession, SshClient, SshConnectOptions};
use crate::sftp::protocol::{
    EXT_POSIX_RENAME, FileAttributes, PacketReader, PacketWriter, RawPacket, SSH_FX_EOF, SSH_FX_OK,
    SSH_FXF_CREAT, SSH_FXF_READ, SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_ATTRS, SSH_FXP_CLOSE,
    SSH_FXP_DATA, SSH_FXP_EXTENDED, SSH_FXP_HANDLE, SSH_FXP_LSTAT, SSH_FXP_MKDIR, SSH_FXP_NAME,
    SSH_FXP_OPEN, SSH_FXP_OPENDIR, SSH_FXP_READ, SSH_FXP_READDIR, SSH_FXP_READLINK,
    SSH_FXP_REALPATH, SSH_FXP_REMOVE, SSH_FXP_RENAME, SSH_FXP_RMDIR, SSH_FXP_SETSTAT, SSH_FXP_STAT,
    SSH_FXP_STATUS, SSH_FXP_VERSION, SSH_FXP_WRITE, ServerVersion, decode_server_version,
    encode_init, read_packet, write_packet,
};
use crate::sftp::{
    SftpBinding, SftpDirEntry, SftpError, SftpFileKind, SftpMetadata, TransferCancelToken,
    TransferProgress, join_remote_path,
};
use crate::types::SshProfile;
use parking_lot::{Mutex, RwLock as SyncRwLock};
use pawsh_core::TransportError;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{
    AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, BufReader, BufWriter,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// Default SFTP read/write chunk size (32 KiB, universally supported by OpenSSH and dropbear).
pub const SFTP_CHUNK_SIZE: usize = 32 * 1024;

/// Maximum concurrent in-flight SFTP read/write requests during pipelined file transfers.
pub const SFTP_PIPELINE_DEPTH: usize = 16;

/// Default per-request SFTP RPC timeout in seconds.
pub const DEFAULT_SFTP_REQUEST_TIMEOUT_SECS: u64 = 30;

/// Default per-request SFTP RPC timeout (30 seconds).
pub const DEFAULT_SFTP_REQUEST_TIMEOUT: Duration =
    Duration::from_secs(DEFAULT_SFTP_REQUEST_TIMEOUT_SECS);

/// Minimum user-configurable per-request SFTP timeout in seconds.
pub const MIN_SFTP_REQUEST_TIMEOUT_SECS: u64 = 5;

/// Maximum user-configurable per-request SFTP timeout in seconds.
pub const MAX_SFTP_REQUEST_TIMEOUT_SECS: u64 = 300;

/// Upper bound on best-effort `SSH_FXP_CLOSE` cleanup after cooperative cancellation.
const SFTP_CANCEL_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Buffer capacity for the SFTP transport's `BufReader` and `BufWriter`.
const SFTP_IO_BUF_CAPACITY: usize = 64 * 1024;

/// Minimum wall-clock interval between intermediate `on_progress` updates on slower links.
const SFTP_PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(50);

/// Minimum byte delta floor between intermediate `on_progress` updates on fast links.
const SFTP_PROGRESS_MIN_BYTES: u64 = 128 * 1024;

/// Maximum nested directory depth walked when building a recursive SFTP upload plan.
const MAX_SFTP_UPLOAD_DEPTH: usize = 64;

/// Summary returned after an SFTP multi-path upload completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpTransferSummary {
    pub bytes_transferred: u64,
    pub files_transferred: usize,
    pub directories_created: usize,
}

/// Result returned by offset-resumable SFTP upload and download operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResumableTransferResult {
    /// Bytes actually sent or received during this invocation (excluding previously transferred prefix).
    pub bytes_transferred: u64,
    /// Verified byte offset from which the transfer resumed (`0` for a fresh transfer).
    pub resumed_from_offset: u64,
    /// Total file size in bytes.
    pub total_bytes: u64,
    /// `true` when the destination already held the full file length and no bytes were transferred.
    pub skipped: bool,
}

#[derive(Default)]
struct PendingState {
    requests: HashMap<u32, oneshot::Sender<Result<RawPacket, SftpError>>>,
    closed_reason: Option<String>,
}

type PendingMap = Arc<Mutex<PendingState>>;

/// RAII handle for an in-flight SFTP request registered in [`PendingState`].
///
/// Guarantees that timed-out, cancelled, or dropped futures immediately remove their
/// `req_id` entry from the pending map so entries can never leak memory.
struct PendingRequest {
    req_id: u32,
    rx: oneshot::Receiver<Result<RawPacket, SftpError>>,
    pending: PendingMap,
    completed: bool,
}

impl PendingRequest {
    async fn recv(mut self, op: &'static str, timeout: Duration) -> Result<RawPacket, SftpError> {
        let timeout = sanitize_timeout(timeout);
        match tokio::time::timeout(timeout, &mut self.rx).await {
            Ok(Ok(result)) => {
                self.completed = true;
                result
            }
            Ok(Err(_)) => {
                self.completed = true;
                Err(SftpError::Closed)
            }
            Err(_) => {
                self.remove_pending();
                Err(timeout_error(op, timeout))
            }
        }
    }

    fn remove_pending(&mut self) {
        if !self.completed {
            self.completed = true;
            self.pending.lock().requests.remove(&self.req_id);
        }
    }
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        self.remove_pending();
    }
}

#[inline]
fn sanitize_timeout(timeout: Duration) -> Duration {
    if timeout.is_zero() {
        Duration::from_millis(1)
    } else {
        timeout
    }
}

#[inline]
fn timeout_ms_u64(timeout: Duration) -> u64 {
    let millis = sanitize_timeout(timeout).as_millis();
    u64::try_from(millis).unwrap_or(u64::MAX).max(1)
}

#[inline]
fn timeout_secs_rounded(timeout: Duration) -> u64 {
    let secs = timeout.as_secs();
    if timeout.subsec_nanos() > 0 {
        secs.saturating_add(1)
    } else {
        secs.max(1)
    }
}

#[inline]
fn timeout_error(op: &'static str, timeout: Duration) -> SftpError {
    SftpError::Timeout {
        op: op.to_string(),
        timeout_secs: timeout_secs_rounded(timeout),
    }
}

pub(crate) struct SftpChannelTransport {
    write_tx: mpsc::Sender<Vec<u8>>,
    pending: PendingMap,
    next_id: AtomicU32,
    pub(crate) server_version: ServerVersion,
    writer_task: JoinHandle<()>,
    reader_task: JoinHandle<()>,
}

impl SftpChannelTransport {
    async fn start_on_stream_with_timeout<S>(
        mut stream: S,
        init_timeout: Duration,
    ) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        // Perform synchronous SFTP v3 INIT/VERSION handshake before spawning pump tasks.
        let init_timeout = sanitize_timeout(init_timeout);
        let resp = tokio::time::timeout(init_timeout, async {
            let init_pkt = encode_init();
            write_packet(&mut stream, &init_pkt).await?;
            let resp = read_packet(&mut stream).await?;
            Ok::<RawPacket, SftpError>(resp)
        })
        .await
        .map_err(|_| timeout_error("init", init_timeout))??;

        if resp.packet_type != SSH_FXP_VERSION {
            return Err(SftpError::Protocol(format!(
                "expected SSH_FXP_VERSION (2), got packet type {}",
                resp.packet_type
            )));
        }
        let server_version = decode_server_version(&resp.payload)?;

        let (read_half, write_half) = tokio::io::split(stream);
        let mut read_half = BufReader::with_capacity(SFTP_IO_BUF_CAPACITY, read_half);
        let mut write_half = BufWriter::with_capacity(SFTP_IO_BUF_CAPACITY, write_half);
        let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(SFTP_PIPELINE_DEPTH * 2 + 8);
        let pending: PendingMap = Arc::new(Mutex::new(PendingState::default()));

        let pending_writer = Arc::clone(&pending);
        let writer_task = tokio::spawn(async move {
            let mut write_err: Option<std::io::Error> = None;
            while let Some(frame) = write_rx.recv().await {
                if let Err(err) = write_half.write_all(&frame).await {
                    write_err = Some(err);
                    break;
                }
                // Drain already-queued pipelined frames before flushing the underlying stream.
                let mut drained = 1usize;
                while drained < SFTP_PIPELINE_DEPTH {
                    match write_rx.try_recv() {
                        Ok(next_frame) => {
                            if let Err(err) = write_half.write_all(&next_frame).await {
                                write_err = Some(err);
                                break;
                            }
                            drained += 1;
                        }
                        Err(_) => break,
                    }
                }
                if write_err.is_some() {
                    break;
                }
                if let Err(err) = write_half.flush().await {
                    write_err = Some(err);
                    break;
                }
            }
            if let Some(err) = write_err {
                fail_all_pending(&pending_writer, &format!("SFTP write failed: {err}"));
            }
            let _ = write_half.shutdown().await;
        });

        let pending_reader = Arc::clone(&pending);
        let reader_task = tokio::spawn(async move {
            loop {
                match read_packet(&mut read_half).await {
                    Ok(pkt) => {
                        if pkt.payload.len() < 4 {
                            fail_all_pending(&pending_reader, "SFTP response missing request_id");
                            break;
                        }
                        let req_id = u32::from_be_bytes([
                            pkt.payload[0],
                            pkt.payload[1],
                            pkt.payload[2],
                            pkt.payload[3],
                        ]);
                        let tx = pending_reader.lock().requests.remove(&req_id);
                        if let Some(tx) = tx {
                            let _ = tx.send(Ok(pkt));
                        }
                    }
                    Err(err) => {
                        fail_all_pending(&pending_reader, &format!("SFTP stream closed: {err}"));
                        break;
                    }
                }
            }
        });

        Ok(Self {
            write_tx,
            pending,
            next_id: AtomicU32::new(1),
            server_version,
            writer_task,
            reader_task,
        })
    }

    fn register_request(&self) -> Result<(u32, PendingRequest), SftpError> {
        let (tx, rx) = oneshot::channel();
        let mut state = self.pending.lock();
        if state.closed_reason.is_some() {
            return Err(SftpError::Closed);
        }
        // Guard against u32 wraparound colliding with an active in-flight request id.
        let id = loop {
            let candidate = self.next_id.fetch_add(1, Ordering::Relaxed);
            if candidate == 0 {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = state.requests.entry(candidate)
            {
                slot.insert(tx);
                break candidate;
            }
        };
        drop(state);
        Ok((
            id,
            PendingRequest {
                req_id: id,
                rx,
                pending: Arc::clone(&self.pending),
                completed: false,
            },
        ))
    }

    async fn send_packet(
        &self,
        op: &'static str,
        timeout: Duration,
        encode: impl FnOnce(u32) -> Vec<u8>,
    ) -> Result<PendingRequest, SftpError> {
        let timeout = sanitize_timeout(timeout);
        let (id, pending_req) = self.register_request()?;
        let framed = encode(id);
        match tokio::time::timeout(timeout, self.write_tx.send(framed)).await {
            Ok(Ok(())) => Ok(pending_req),
            Ok(Err(_)) => {
                drop(pending_req);
                Err(SftpError::Closed)
            }
            Err(_) => {
                drop(pending_req);
                Err(timeout_error(op, timeout))
            }
        }
    }

    pub(crate) async fn request(
        &self,
        op: &'static str,
        timeout: Duration,
        encode: impl FnOnce(u32) -> Vec<u8>,
    ) -> Result<RawPacket, SftpError> {
        let pending_req = self.send_packet(op, timeout, encode).await?;
        pending_req.recv(op, timeout).await
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.pending.lock().closed_reason.is_some() || self.write_tx.is_closed()
    }

    fn pending_count(&self) -> usize {
        self.pending.lock().requests.len()
    }

    fn shutdown(&self) {
        self.writer_task.abort();
        self.reader_task.abort();
        fail_all_pending(&self.pending, "SFTP channel closed");
    }
}

impl Drop for SftpChannelTransport {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn fail_all_pending(pending: &PendingMap, reason: &str) {
    let drained: Vec<_> = {
        let mut state = pending.lock();
        state
            .closed_reason
            .get_or_insert_with(|| reason.to_string());
        state.requests.drain().collect()
    };
    for (_, tx) in drained {
        let _ = tx.send(Err(SftpError::Protocol(reason.to_string())));
    }
}

/// Pure-Rust pipelined SFTP v3 client.
///
/// Safe for concurrent shared access via `Arc<SftpClient>`: all SFTP RPCs and pipelined file
/// transfers take `&self`, multiplex over unique atomic request IDs, and enforce a configurable
/// per-request timeout without holding locks across network I/O.
///
/// Can either share an existing live SSH terminal session's multiplexed `Handle`
/// ([`Self::from_live_session`]) or establish its own standalone connection
/// ([`Self::connect_standalone`]).
pub struct SftpClient {
    session: Option<LiveSshSession>,
    owns_session: bool,
    binding: SftpBinding,
    session_epoch: AtomicU64,
    request_timeout_ms: AtomicU64,
    transport: SyncRwLock<Arc<SftpChannelTransport>>,
    reopen_lock: tokio::sync::Mutex<()>,
}

impl SftpClient {
    /// Opens an `"sftp"` subsystem channel over an already-authenticated [`LiveSshSession`]
    /// using [`DEFAULT_SFTP_REQUEST_TIMEOUT`].
    pub async fn from_live_session(session: LiveSshSession) -> Result<Self, SftpError> {
        Self::from_live_session_with_timeout(session, DEFAULT_SFTP_REQUEST_TIMEOUT).await
    }

    /// Opens an `"sftp"` subsystem channel over an already-authenticated [`LiveSshSession`]
    /// with an explicit per-request `timeout`.
    pub async fn from_live_session_with_timeout(
        session: LiveSshSession,
        timeout: Duration,
    ) -> Result<Self, SftpError> {
        let timeout = sanitize_timeout(timeout);
        let epoch = session.epoch();
        let transport = open_sftp_subsystem(&session, timeout).await?;
        let binding = SftpBinding::BoundToSession(session.session_id());
        Ok(Self {
            session: Some(session),
            owns_session: false,
            binding,
            session_epoch: AtomicU64::new(epoch),
            request_timeout_ms: AtomicU64::new(timeout_ms_u64(timeout)),
            transport: SyncRwLock::new(Arc::new(transport)),
            reopen_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Connects a standalone SSH session (no PTY/shell) and starts the `"sftp"` subsystem
    /// using [`DEFAULT_SFTP_REQUEST_TIMEOUT`].
    pub async fn connect_standalone(
        profile: SshProfile,
        opts: SshConnectOptions,
    ) -> Result<Self, SftpError> {
        Self::connect_standalone_with_timeout(profile, opts, DEFAULT_SFTP_REQUEST_TIMEOUT).await
    }

    /// Connects a standalone SSH session (no PTY/shell) and starts the `"sftp"` subsystem
    /// with an explicit per-request `timeout`.
    pub async fn connect_standalone_with_timeout(
        profile: SshProfile,
        opts: SshConnectOptions,
        timeout: Duration,
    ) -> Result<Self, SftpError> {
        let timeout = sanitize_timeout(timeout);
        let session = SshClient::connect(profile, opts).await?;
        let epoch = session.epoch();
        match open_sftp_subsystem(&session, timeout).await {
            Ok(transport) => Ok(Self {
                session: Some(session),
                owns_session: true,
                binding: SftpBinding::Standalone,
                session_epoch: AtomicU64::new(epoch),
                request_timeout_ms: AtomicU64::new(timeout_ms_u64(timeout)),
                transport: SyncRwLock::new(Arc::new(transport)),
                reopen_lock: tokio::sync::Mutex::new(()),
            }),
            Err(err) => {
                session.disconnect().await;
                Err(err)
            }
        }
    }

    /// Attaches directly to any already-connected SFTP v3 byte stream (primarily for tests)
    /// using [`DEFAULT_SFTP_REQUEST_TIMEOUT`].
    pub async fn from_stream<S>(stream: S) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self::from_stream_with_timeout(stream, DEFAULT_SFTP_REQUEST_TIMEOUT).await
    }

    /// Attaches directly to any already-connected SFTP v3 byte stream with an explicit
    /// per-request `timeout` (applied to both the initial `INIT`/`VERSION` handshake and all
    /// subsequent SFTP RPCs).
    pub async fn from_stream_with_timeout<S>(
        stream: S,
        timeout: Duration,
    ) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let timeout = sanitize_timeout(timeout);
        let transport = SftpChannelTransport::start_on_stream_with_timeout(stream, timeout).await?;
        Ok(Self {
            session: None,
            owns_session: false,
            binding: SftpBinding::Standalone,
            session_epoch: AtomicU64::new(0),
            request_timeout_ms: AtomicU64::new(timeout_ms_u64(timeout)),
            transport: SyncRwLock::new(Arc::new(transport)),
            reopen_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Configures the per-request timeout on this client (builder-style).
    #[must_use]
    pub fn with_request_timeout(self, timeout: Duration) -> Self {
        self.set_request_timeout(timeout);
        self
    }

    /// Updates the per-request timeout live for all subsequent SFTP requests on this client.
    pub fn set_request_timeout(&self, timeout: Duration) {
        self.request_timeout_ms
            .store(timeout_ms_u64(timeout), Ordering::Release);
    }

    /// Returns the currently configured per-request SFTP timeout.
    pub fn request_timeout(&self) -> Duration {
        Duration::from_millis(self.request_timeout_ms.load(Ordering::Acquire).max(1))
    }

    /// Returns the number of currently registered in-flight requests awaiting server replies.
    pub fn pending_request_count(&self) -> usize {
        self.transport().pending_count()
    }

    pub(crate) fn transport(&self) -> Arc<SftpChannelTransport> {
        Arc::clone(&self.transport.read())
    }

    /// Returns the underlying [`LiveSshSession`] when this client is backed by an SSH connection
    /// (live-session shared or standalone), or `None` when constructed from a raw test stream.
    pub fn live_session(&self) -> Option<&LiveSshSession> {
        self.session.as_ref()
    }

    /// Returns `true` if the server advertised the named SFTP extension in `SSH_FXP_VERSION`.
    pub fn supports_extension(&self, name: &str) -> bool {
        self.transport().server_version.has_extension(name)
    }

    /// Returns `true` if the server advertised the `copy-data` server-side copy extension.
    pub fn supports_copy_data(&self) -> bool {
        self.transport().server_version.supports_copy_data()
    }

    /// Returns `true` if the server advertised `check-file-name` for server-side file hashing.
    pub fn supports_check_file_name(&self) -> bool {
        self.transport().server_version.supports_check_file_name()
    }

    /// Returns `true` if the server advertised `check-file-handle` for server-side file hashing.
    pub fn supports_check_file_handle(&self) -> bool {
        self.transport().server_version.supports_check_file_handle()
    }

    /// Returns `true` when the active SFTP transport channel has been closed.
    pub fn is_closed(&self) -> bool {
        self.transport().is_closed()
    }

    /// Re-opens the `"sftp"` subsystem channel after the underlying [`LiveSshSession`]
    /// completes a silent reconnect (incrementing its connection epoch).
    ///
    /// Takes `&self` so callers can share `Arc<SftpClient>` concurrently without an outer mutex.
    pub async fn reopen_channel(&self) -> Result<(), SftpError> {
        let Some(ref session) = self.session else {
            return Err(SftpError::Closed);
        };
        let _reopen_guard = self.reopen_lock.lock().await;
        let new_epoch = session.epoch();
        let timeout = self.request_timeout();
        let new_transport = Arc::new(open_sftp_subsystem(session, timeout).await?);
        let old_transport = {
            let mut guard = self.transport.write();
            std::mem::replace(&mut *guard, new_transport)
        };
        self.session_epoch.store(new_epoch, Ordering::Release);
        old_transport.shutdown();
        Ok(())
    }

    pub fn binding(&self) -> SftpBinding {
        self.binding
    }

    pub fn session_epoch(&self) -> u64 {
        self.session_epoch.load(Ordering::Acquire)
    }

    pub fn is_stale_epoch(&self) -> bool {
        let epoch = self.session_epoch.load(Ordering::Acquire);
        self.session.as_ref().is_some_and(|s| s.epoch() > epoch)
    }

    pub fn server_version(&self) -> u32 {
        self.transport().server_version.version
    }

    pub async fn realpath(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("realpath", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_REALPATH);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let entries = parse_name_response(&resp)?;
        entries
            .into_iter()
            .next()
            .map(|e| e.filename)
            .ok_or_else(|| SftpError::Protocol("SSH_FXP_REALPATH returned empty list".to_string()))
    }

    pub async fn stat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("stat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_STAT);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn lstat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("lstat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_LSTAT);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn readlink(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("readlink", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_READLINK);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let entries = parse_name_response(&resp)?;
        entries
            .into_iter()
            .next()
            .map(|e| e.filename)
            .ok_or_else(|| SftpError::Protocol("SSH_FXP_READLINK returned empty list".to_string()))
    }

    /// Lists entries in remote directory `path`, excluding `.` and `..`, sorted directories-first.
    pub async fn ls(&self, path: &str) -> Result<Vec<SftpDirEntry>, SftpError> {
        let handle = self.opendir(path).await?;
        let mut out = Vec::new();
        let read_result: Result<(), SftpError> = async {
            loop {
                let t = self.transport();
                let timeout = self.request_timeout();
                let resp = t
                    .request("readdir", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READDIR);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.finish()
                    })
                    .await?;

                if resp.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&resp.payload)?;
                    if status.code == SSH_FX_EOF {
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                for entry in parse_name_response(&resp)? {
                    if entry.filename == "." || entry.filename == ".." {
                        continue;
                    }
                    if let Err(err) = validate_sftp_entry_name(&entry.filename) {
                        tracing::warn!(
                            filename = %entry.filename,
                            %err,
                            "skipping unsafe SFTP directory entry name from server"
                        );
                        continue;
                    }
                    let metadata = SftpMetadata::from_attrs(&entry.attrs, Some(&entry.longname));
                    let full_path = join_remote_path(path, &entry.filename);
                    out.push(SftpDirEntry {
                        name: entry.filename,
                        path: full_path,
                        longname: entry.longname,
                        metadata,
                    });
                }
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, read_result.as_ref().err())
            .await;
        read_result?;

        sort_dir_entries(&mut out);

        Ok(out)
    }

    /// Streams directory entries from remote `path` with strict `max_entries` cap, optional hidden
    /// entry filtering, optional prefix filter, and cooperative cancellation.
    ///
    /// Returns `(entries, truncated)` where `truncated` is `true` if more matching entries existed
    /// beyond `max_entries`.
    pub async fn list_dir_bounded(
        &self,
        path: &str,
        max_entries: usize,
        include_hidden: bool,
        prefix_filter: Option<&str>,
        cancel: &TransferCancelToken,
    ) -> Result<(Vec<SftpDirEntry>, bool), SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if max_entries == 0 {
            return Ok((Vec::new(), true));
        }

        let handle = self.opendir(path).await?;
        let mut out = Vec::new();
        let mut truncated = false;

        let read_result: Result<(), SftpError> = async {
            loop {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let t = self.transport();
                let timeout = self.request_timeout();
                let resp = t
                    .request("readdir", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READDIR);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.finish()
                    })
                    .await?;

                if resp.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&resp.payload)?;
                    if status.code == SSH_FX_EOF {
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                for entry in parse_name_response(&resp)? {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }
                    if entry.filename == "." || entry.filename == ".." {
                        continue;
                    }
                    if validate_sftp_entry_name(&entry.filename).is_err() {
                        continue;
                    }
                    if !include_hidden && entry.filename.starts_with('.') {
                        continue;
                    }
                    if let Some(pfx) = prefix_filter
                        && !starts_with_ascii_case_insensitive(&entry.filename, pfx)
                    {
                        continue;
                    }
                    if out.len() >= max_entries {
                        truncated = true;
                        return Ok(());
                    }
                    let metadata = SftpMetadata::from_attrs(&entry.attrs, Some(&entry.longname));
                    let full_path = join_remote_path(path, &entry.filename);
                    out.push(SftpDirEntry {
                        name: entry.filename,
                        path: full_path,
                        longname: entry.longname,
                        metadata,
                    });
                }
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, read_result.as_ref().err())
            .await;
        read_result?;

        sort_dir_entries(&mut out);

        Ok((out, truncated))
    }

    pub async fn mkdir(&self, path: &str, mode: Option<u32>) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let attrs = mode.map_or_default(FileAttributes::with_permissions);
        let resp = t
            .request("mkdir", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_MKDIR);
                w.write_u32(id);
                w.write_str(path);
                w.write_attrs(&attrs);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Atomically renames `old_path` to `new_path` using `posix-rename@openssh.com` when supported
    /// by the server, falling back cleanly to standard `SSH_FXP_RENAME`.
    pub async fn rename(&self, old_path: &str, new_path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let use_posix = t.server_version.supports_posix_rename();
        let timeout = self.request_timeout();
        let resp = t
            .request("rename", timeout, |id| {
                if use_posix {
                    let mut w = PacketWriter::new(SSH_FXP_EXTENDED);
                    w.write_u32(id);
                    w.write_str(EXT_POSIX_RENAME);
                    w.write_str(old_path);
                    w.write_str(new_path);
                    w.finish()
                } else {
                    let mut w = PacketWriter::new(SSH_FXP_RENAME);
                    w.write_u32(id);
                    w.write_str(old_path);
                    w.write_str(new_path);
                    w.finish()
                }
            })
            .await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_file(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("remove", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_REMOVE);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_dir(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("rmdir", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_RMDIR);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Recursively removes a remote directory tree iteratively (safe against deep hierarchies).
    pub async fn remove_dir_all(&self, path: &str) -> Result<(), SftpError> {
        let meta = self.lstat(path).await?;
        if !meta.is_dir() {
            return self.remove_file(path).await;
        }

        // Post-order traversal stack: (dir_path, expanded)
        let mut stack: Vec<(String, bool)> = vec![(path.to_string(), false)];
        while let Some((curr, expanded)) = stack.pop() {
            if expanded {
                self.remove_dir(&curr).await?;
            } else {
                stack.push((curr.clone(), true));
                let entries = self.ls(&curr).await?;
                for entry in entries {
                    if entry.metadata.is_dir() {
                        stack.push((entry.path, false));
                    } else {
                        self.remove_file(&entry.path).await?;
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn set_permissions(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("setstat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_SETSTAT);
                w.write_u32(id);
                w.write_str(path);
                w.write_attrs(&FileAttributes::with_permissions(mode & 0o7777));
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Reads an entire remote file into memory up to `max_bytes` using pipelined SFTP reads.
    pub async fn read_file_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, SftpError> {
        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let res = self
            .read_handle_bytes_pipelined(&handle, 0, max_bytes, None, None)
            .await;
        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Writes `bytes` to `remote_path` (creating or truncating) using pipelined SFTP writes.
    pub async fn write_file_bytes(&self, remote_path: &str, bytes: &[u8]) -> Result<(), SftpError> {
        self.write_file_bytes_with_attrs(remote_path, bytes, FileAttributes::default())
            .await
    }

    /// Writes `bytes` to `remote_path` (creating or truncating) with explicit [`FileAttributes`]
    /// using pipelined SFTP writes up to [`SFTP_PIPELINE_DEPTH`].
    pub async fn write_file_bytes_with_attrs(
        &self,
        remote_path: &str,
        bytes: &[u8],
        attrs: FileAttributes,
    ) -> Result<(), SftpError> {
        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                attrs,
            )
            .await?;

        let mut inflight: VecDeque<PendingRequest> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut offset = 0u64;
        let res: Result<(), SftpError> = async {
            for chunk in bytes.chunks(SFTP_CHUNK_SIZE) {
                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("write", timeout, |id| {
                        let mut w = PacketWriter::with_capacity(
                            SSH_FXP_WRITE,
                            handle.len() + chunk.len() + 24,
                        );
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.write_u64(offset);
                        w.write_bytes(chunk);
                        w.finish()
                    })
                    .await?;
                offset += chunk.len() as u64;
                inflight.push_back(req);

                if inflight.len() >= SFTP_PIPELINE_DEPTH
                    && let Some(req) = inflight.pop_front()
                {
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                }
            }

            while let Some(req) = inflight.pop_front() {
                let pkt = req.recv("write", self.request_timeout()).await?;
                expect_ok_status(&pkt)?;
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Reads up to the last `max_bytes` of `remote_path` (seeking near EOF via `stat`), honoring
    /// cooperative cancellation. Ideal for bounded remote shell history or log tail inspection.
    pub async fn read_file_tail_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
        cancel: &TransferCancelToken,
    ) -> Result<Vec<u8>, SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if max_bytes == 0 {
            return Ok(Vec::new());
        }

        let meta = self.stat(remote_path).await?;
        let start_offset = meta.size.saturating_sub(max_bytes as u64);
        let size_hint = meta.size.saturating_sub(start_offset).min(max_bytes as u64);

        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let res = self
            .read_handle_bytes_pipelined(
                &handle,
                start_offset,
                max_bytes,
                Some(size_hint),
                Some(cancel),
            )
            .await;
        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Pipelined in-memory read over an open SFTP file handle with adaptive short-read recovery.
    async fn read_handle_bytes_pipelined(
        &self,
        handle: &[u8],
        start_offset: u64,
        max_bytes: usize,
        size_hint: Option<u64>,
        cancel: Option<&TransferCancelToken>,
    ) -> Result<Vec<u8>, SftpError> {
        type InflightRead = (u64, usize, PendingRequest);

        if cancel.is_some_and(TransferCancelToken::is_cancelled) {
            return Err(SftpError::Cancelled);
        }
        if max_bytes == 0 {
            return Ok(Vec::new());
        }

        let prealloc = size_hint.map_or(0, |hint| {
            usize::try_from(hint)
                .unwrap_or(usize::MAX)
                .min(max_bytes)
                .min(SFTP_CHUNK_SIZE * SFTP_PIPELINE_DEPTH)
        });
        let mut out = Vec::with_capacity(prealloc);
        let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut next_req_offset = start_offset;
        let mut expected_offset = start_offset;
        let mut chunk_size = SFTP_CHUNK_SIZE;
        let mut pipeline_depth = match size_hint {
            Some(hint) if hint >= (SFTP_CHUNK_SIZE * 4) as u64 => SFTP_PIPELINE_DEPTH,
            _ => SFTP_PIPELINE_DEPTH.min(4),
        };

        while out.len() < max_bytes {
            if cancel.is_some_and(TransferCancelToken::is_cancelled) {
                return Err(SftpError::Cancelled);
            }

            while inflight.len() < pipeline_depth {
                let already_scheduled =
                    usize::try_from(next_req_offset - start_offset).unwrap_or(usize::MAX);
                let remaining_to_schedule = max_bytes.saturating_sub(already_scheduled);
                if remaining_to_schedule == 0 {
                    break;
                }
                let req_len = chunk_size.min(remaining_to_schedule);
                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("read", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READ);
                        w.write_u32(id);
                        w.write_bytes(handle);
                        w.write_u64(next_req_offset);
                        w.write_u32(u32::try_from(req_len).unwrap_or(u32::MAX));
                        w.finish()
                    })
                    .await?;
                inflight.push_back((next_req_offset, req_len, req));
                next_req_offset += req_len as u64;
            }

            let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                break;
            };
            let pkt = req.recv("read", self.request_timeout()).await?;
            if pkt.packet_type == SSH_FXP_STATUS {
                let st = parse_status_payload(&pkt.payload)?;
                if st.code == SSH_FX_EOF {
                    inflight.clear();
                    break;
                }
                return Err(SftpError::Status {
                    code: st.code,
                    message: st.message,
                });
            }

            let data = parse_data_response(&pkt)?;
            if data.is_empty() {
                inflight.clear();
                break;
            }
            if req_offset != expected_offset {
                return Err(SftpError::Protocol(format!(
                    "SFTP read offset mismatch: expected {expected_offset}, got {req_offset}"
                )));
            }

            let max_take = max_bytes.saturating_sub(out.len());
            let usable = &data[..data.len().min(max_take)];
            out.extend_from_slice(usable);
            expected_offset += usable.len() as u64;

            if out.len() >= max_bytes {
                inflight.clear();
                break;
            }

            if usable.len() < req_len {
                // Short read may indicate EOF or a server-imposed read size cap: discard
                // speculative higher-offset reads and probe once sequentially from `expected_offset`.
                inflight.clear();
                next_req_offset = expected_offset;
                if usable.len() >= 4096 {
                    chunk_size = usable.len().min(SFTP_CHUNK_SIZE);
                }
                pipeline_depth = 1;
            } else {
                pipeline_depth = (pipeline_depth * 2).min(SFTP_PIPELINE_DEPTH);
            }
        }

        Ok(out)
    }

    /// Runs a bounded recursive remote filename and/or text content search over SFTP.
    pub async fn search(
        &self,
        options: &crate::sftp::search::RemoteSearchOptions,
        cancel: &TransferCancelToken,
    ) -> Result<crate::sftp::search::RemoteSearchReport, SftpError> {
        crate::sftp::search::search_remote(self, options, cancel).await
    }

    /// Offset-resumable pipelined upload from `local_path` to `remote_path` with partial-size
    /// verification, progress callbacks, and cooperative cancellation.
    ///
    /// - When `resume_offset` is `None`, automatically probes `stat(remote_path)`:
    ///   - If remote length equals local length, returns `skipped: true` immediately.
    ///   - If `0 < remote_len < local_len`, opens without `SSH_FXF_TRUNC` and resumes writing at
    ///     `remote_len` with explicit SFTP write offsets.
    ///   - If remote is missing or larger than local, starts cleanly at offset `0`.
    /// - When `resume_offset` is `Some(offset)`, verifies `offset <= local_len` and
    ///   `offset <= remote_len` before seeking and resuming.
    pub async fn upload_file_resumable<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        resume_offset: Option<u64>,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ResumableTransferResult, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let mut local_file = tokio::fs::File::open(local_path).await?;
        let total_bytes = local_file.metadata().await?.len();
        let item_label = local_path.file_name().map_or_else(
            || remote_path.to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

        let remote_existing_size = match self.stat(remote_path).await {
            Ok(meta) if meta.is_file() => Some(meta.size),
            Ok(_) => {
                return Err(SftpError::Protocol(format!(
                    "remote destination '{remote_path}' exists and is not a regular file"
                )));
            }
            Err(err) if err.is_not_found() => None,
            Err(err) => return Err(err),
        };

        let start_offset = match resume_offset {
            Some(explicit) => {
                if explicit > total_bytes {
                    return Err(SftpError::Protocol(format!(
                        "resume offset {explicit} exceeds local file size {total_bytes}"
                    )));
                }
                if explicit > 0 {
                    let remote_len = remote_existing_size.ok_or_else(|| {
                        SftpError::Protocol(format!(
                            "cannot resume upload from offset {explicit}: remote file '{remote_path}' does not exist"
                        ))
                    })?;
                    if explicit > remote_len {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: requested resume offset {explicit} exceeds remote partial size {remote_len}"
                        )));
                    }
                    if remote_len > total_bytes {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: remote file size {remote_len} exceeds local file size {total_bytes}"
                        )));
                    }
                }
                explicit
            }
            None => match remote_existing_size {
                Some(remote_len) if remote_len == total_bytes && total_bytes > 0 => {
                    on_progress(TransferProgress {
                        bytes_transferred: total_bytes,
                        total_bytes,
                        current_item: item_label,
                        items_completed: 1,
                        items_total: 1,
                    });
                    return Ok(ResumableTransferResult {
                        bytes_transferred: 0,
                        resumed_from_offset: total_bytes,
                        total_bytes,
                        skipped: true,
                    });
                }
                Some(remote_len) if remote_len > 0 && remote_len < total_bytes => remote_len,
                _ => 0,
            },
        };

        if start_offset == total_bytes && total_bytes > 0 {
            on_progress(TransferProgress {
                bytes_transferred: total_bytes,
                total_bytes,
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });
            return Ok(ResumableTransferResult {
                bytes_transferred: 0,
                resumed_from_offset: start_offset,
                total_bytes,
                skipped: true,
            });
        }

        // When auto-probing (`resume_offset.is_none()`) from a verified non-zero partial offset,
        // if the remote server rejects opening without `SSH_FXF_TRUNC` or rejects writing at a
        // non-zero offset (e.g. `SSH_FX_OP_UNSUPPORTED`, `SSH_FX_BAD_MESSAGE`, `SSH_FX_FAILURE`)
        // before any resumed bytes are acknowledged, fall back cleanly to a full transfer from 0
        // rather than failing or corrupting the file.
        let allow_offset_fallback = resume_offset.is_none() && start_offset > 0;
        let mut active_offset = start_offset;
        loop {
            if active_offset > 0 {
                local_file
                    .seek(std::io::SeekFrom::Start(active_offset))
                    .await?;
            } else {
                local_file.seek(std::io::SeekFrom::Start(0)).await?;
            }

            // Resume opens with WRITE | CREAT (NO TRUNCATE!) and writes explicit SFTP offsets.
            let pflags = if active_offset > 0 {
                SSH_FXF_WRITE | SSH_FXF_CREAT
            } else {
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC
            };
            let handle = match self
                .open_file(remote_path, pflags, FileAttributes::default())
                .await
            {
                Ok(h) => h,
                Err(ref err)
                    if allow_offset_fallback
                        && active_offset > 0
                        && is_offset_seek_rejected(err) =>
                {
                    tracing::warn!(
                        remote = %remote_path,
                        offset = active_offset,
                        %err,
                        "remote server rejected non-truncate resume open; falling back to full upload"
                    );
                    active_offset = 0;
                    continue;
                }
                Err(err) => return Err(err),
            };

            on_progress(TransferProgress {
                bytes_transferred: active_offset,
                total_bytes,
                current_item: item_label.clone(),
                items_completed: 0,
                items_total: 1,
            });
            let mut progress_throttle = ProgressThrottle::new(total_bytes, active_offset);

            let mut inflight: VecDeque<(u64, PendingRequest)> =
                VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
            let mut send_offset = active_offset;
            let mut acked_offset = active_offset;
            let mut buf = vec![0u8; SFTP_CHUNK_SIZE];

            let transfer_res: Result<(), SftpError> = async {
                loop {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }

                    let n = local_file.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }

                    let t = self.transport();
                    let timeout = self.request_timeout();
                    let req = t
                        .send_packet("write", timeout, |id| {
                            let mut w =
                                PacketWriter::with_capacity(SSH_FXP_WRITE, handle.len() + n + 24);
                            w.write_u32(id);
                            w.write_bytes(&handle);
                            w.write_u64(send_offset);
                            w.write_bytes(&buf[..n]);
                            w.finish()
                        })
                        .await?;
                    send_offset += n as u64;
                    inflight.push_back((n as u64, req));

                    // When resuming from a non-zero offset, verify the very first chunk write
                    // succeeds before filling the pipeline so an offset-rejection fallback stays clean.
                    let max_depth = if allow_offset_fallback
                        && active_offset > 0
                        && acked_offset == active_offset
                    {
                        1
                    } else {
                        SFTP_PIPELINE_DEPTH
                    };

                    if inflight.len() >= max_depth
                        && let Some((chunk_len, req)) = inflight.pop_front()
                    {
                        let pkt = req.recv("write", self.request_timeout()).await?;
                        expect_ok_status(&pkt)?;
                        acked_offset += chunk_len;
                        if progress_throttle.should_emit(acked_offset) {
                            on_progress(TransferProgress {
                                bytes_transferred: acked_offset,
                                total_bytes,
                                current_item: item_label.clone(),
                                items_completed: 0,
                                items_total: 1,
                            });
                        }
                    }
                }

                while let Some((chunk_len, req)) = inflight.pop_front() {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                    acked_offset += chunk_len;
                    if progress_throttle.should_emit(acked_offset) {
                        on_progress(TransferProgress {
                            bytes_transferred: acked_offset,
                            total_bytes,
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }
                }

                Ok(())
            }
            .await;

            self.close_handle_after(&handle, transfer_res.as_ref().err())
                .await;

            if let Err(ref err) = transfer_res
                && allow_offset_fallback
                && active_offset > 0
                && acked_offset == active_offset
                && is_offset_seek_rejected(err)
            {
                tracing::warn!(
                    remote = %remote_path,
                    offset = active_offset,
                    %err,
                    "remote server rejected offset write during resume; falling back to full upload"
                );
                active_offset = 0;
                continue;
            }
            transfer_res?;

            on_progress(TransferProgress {
                bytes_transferred: acked_offset,
                total_bytes: total_bytes.max(acked_offset),
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });

            return Ok(ResumableTransferResult {
                bytes_transferred: acked_offset.saturating_sub(active_offset),
                resumed_from_offset: active_offset,
                total_bytes: total_bytes.max(acked_offset),
                skipped: false,
            });
        }
    }

    /// Pipelined upload from `local_path` to `remote_path` with progress callbacks & cancellation.
    pub async fn upload_file<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        cancel: &TransferCancelToken,
        on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        self.upload_file_with_attrs(
            local_path,
            remote_path,
            FileAttributes::default(),
            cancel,
            on_progress,
        )
        .await
    }

    async fn upload_file_with_attrs<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        attrs: FileAttributes,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let mut local_file = tokio::fs::File::open(local_path).await?;
        let total_bytes = local_file.metadata().await?.len();
        let item_label = local_path.file_name().map_or_else(
            || remote_path.to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                attrs,
            )
            .await?;

        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes,
            current_item: item_label.clone(),
            items_completed: 0,
            items_total: 1,
        });
        let mut progress_throttle = ProgressThrottle::new(total_bytes, 0);

        let mut inflight: VecDeque<(u64, PendingRequest)> =
            VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut send_offset = 0u64;
        let mut acked_bytes = 0u64;
        let mut buf = vec![0u8; SFTP_CHUNK_SIZE];

        let transfer_res: Result<(), SftpError> = async {
            loop {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }

                let n = local_file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }

                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("write", timeout, |id| {
                        let mut w =
                            PacketWriter::with_capacity(SSH_FXP_WRITE, handle.len() + n + 24);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.write_u64(send_offset);
                        w.write_bytes(&buf[..n]);
                        w.finish()
                    })
                    .await?;
                send_offset += n as u64;
                inflight.push_back((n as u64, req));

                if inflight.len() >= SFTP_PIPELINE_DEPTH
                    && let Some((chunk_len, req)) = inflight.pop_front()
                {
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                    acked_bytes += chunk_len;
                    if progress_throttle.should_emit(acked_bytes) {
                        on_progress(TransferProgress {
                            bytes_transferred: acked_bytes,
                            total_bytes,
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }
                }
            }

            while let Some((chunk_len, req)) = inflight.pop_front() {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let pkt = req.recv("write", self.request_timeout()).await?;
                expect_ok_status(&pkt)?;
                acked_bytes += chunk_len;
                if progress_throttle.should_emit(acked_bytes) {
                    on_progress(TransferProgress {
                        bytes_transferred: acked_bytes,
                        total_bytes,
                        current_item: item_label.clone(),
                        items_completed: 0,
                        items_total: 1,
                    });
                }
            }

            Ok(())
        }
        .await;

        self.close_handle_after(&handle, transfer_res.as_ref().err())
            .await;
        transfer_res?;

        on_progress(TransferProgress {
            bytes_transferred: acked_bytes,
            total_bytes: total_bytes.max(acked_bytes),
            current_item: item_label,
            items_completed: 1,
            items_total: 1,
        });
        Ok(acked_bytes)
    }

    /// Resolves the remote target directory for drag-and-drop SFTP uploads.
    ///
    /// Prefers a trimmed non-empty `osc7_cwd`, otherwise `fallback_dir`, otherwise `"."`.
    /// Canonicalizes `"~"`, `"~/..."`, relative paths, and existing absolute paths via
    /// `SSH_FXP_REALPATH` without invoking a remote shell command.
    pub async fn resolve_target_directory(
        &self,
        osc7_cwd: Option<&str>,
        fallback_dir: &str,
    ) -> String {
        let candidate = osc7_cwd
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let fb = fallback_dir.trim();
                (!fb.is_empty()).then_some(fb)
            })
            .unwrap_or(".");
        self.resolve_remote_dir_path(candidate).await
    }

    async fn resolve_remote_dir_path(&self, raw: &str) -> String {
        let norm = normalize_remote_input(raw);
        if norm.is_empty() || norm == "." || norm == "~" {
            return self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
        }
        if let Some(rest) = norm.strip_prefix("~/") {
            let home = self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
            let rel = rest.trim_matches('/');
            if rel.is_empty() {
                return home;
            }
            let joined = join_remote_path(&home, rel);
            return self.realpath(&joined).await.unwrap_or(joined);
        }
        if !is_remote_absolute(&norm) {
            let home = self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
            let rel = norm
                .strip_prefix("./")
                .unwrap_or(&norm)
                .trim_end_matches('/');
            if rel.is_empty() || rel == "." {
                return home;
            }
            let joined = join_remote_path(&home, rel);
            return self.realpath(&joined).await.unwrap_or(joined);
        }
        let clean = trim_trailing_remote_slashes(&norm);
        self.realpath(&clean).await.unwrap_or(clean)
    }

    async fn ensure_dir_all(
        &self,
        dir: &str,
        cancel: &TransferCancelToken,
    ) -> Result<(), SftpError> {
        let clean = trim_trailing_remote_slashes(&normalize_remote_input(dir));
        if clean.is_empty() || clean == "." || is_remote_root(&clean) {
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        match self.stat(&clean).await {
            Ok(meta) if meta.is_dir() => return Ok(()),
            Ok(_) => {
                return Err(SftpError::Protocol(format!(
                    "remote destination '{clean}' exists and is not a directory"
                )));
            }
            Err(err) if err.is_not_found() => {}
            Err(err) => return Err(err),
        }

        let mut missing = vec![clean.clone()];
        let mut cursor = clean;
        while let Some(parent) = remote_parent_dir(&cursor) {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            if is_remote_root(&parent) {
                break;
            }
            match self.stat(&parent).await {
                Ok(meta) if meta.is_dir() => break,
                Ok(_) => {
                    return Err(SftpError::Protocol(format!(
                        "remote destination ancestor '{parent}' exists and is not a directory"
                    )));
                }
                Err(err) if err.is_not_found() => {
                    missing.push(parent.clone());
                    cursor = parent;
                }
                Err(err) => return Err(err),
            }
        }

        for path in missing.into_iter().rev() {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            match self.mkdir(&path, Some(0o755)).await {
                Ok(()) => {}
                Err(SftpError::Cancelled) => return Err(SftpError::Cancelled),
                Err(err) => {
                    if !self.stat(&path).await.is_ok_and(|m| m.is_dir()) {
                        return Err(err);
                    }
                }
            }
        }
        Ok(())
    }

    /// Recursively uploads one or more local files and/or directories into `remote_target_dir`
    /// over pipelined SFTP v3 with progress callbacks and cooperative cancellation.
    pub async fn upload_paths<F>(
        &self,
        local_paths: &[PathBuf],
        remote_target_dir: &str,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<SftpTransferSummary, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if local_paths.is_empty() {
            return Ok(SftpTransferSummary {
                bytes_transferred: 0,
                files_transferred: 0,
                directories_created: 0,
            });
        }

        let paths_owned = local_paths.to_vec();
        let cancel_scan = cancel.clone();
        let plan =
            tokio::task::spawn_blocking(move || build_sftp_upload_plan(&paths_owned, &cancel_scan))
                .await
                .map_err(|err| SftpError::Protocol(format!("upload scan task failed: {err}")))??;

        let target_dir = self.resolve_remote_dir_path(remote_target_dir).await;
        self.ensure_dir_all(&target_dir, cancel).await?;

        let progress_items_total = if plan.total_files > 0 {
            plan.total_files
        } else {
            plan.total_dirs.max(1)
        };
        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes: plan.total_bytes,
            current_item: plan.first_item_name.clone(),
            items_completed: 0,
            items_total: progress_items_total,
        });

        let mut total_sent = 0u64;
        let mut files_done = 0usize;
        let mut directories_created = 0usize;
        let mut remote_stack = vec![target_dir];

        for op in &plan.ops {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            match op {
                SftpUploadOp::EnterDir { name, mode } => {
                    let parent = remote_stack
                        .last()
                        .expect("remote_stack always retains target root");
                    let next = join_remote_path(parent, name);
                    match self.mkdir(&next, Some(*mode)).await {
                        Ok(()) => {}
                        Err(SftpError::Cancelled) => return Err(SftpError::Cancelled),
                        Err(err) => {
                            if !self.stat(&next).await.is_ok_and(|m| m.is_dir()) {
                                return Err(err);
                            }
                        }
                    }
                    directories_created += 1;
                    remote_stack.push(next);
                    if plan.total_files == 0 {
                        on_progress(TransferProgress {
                            bytes_transferred: 0,
                            total_bytes: 0,
                            current_item: name.clone(),
                            items_completed: directories_created,
                            items_total: progress_items_total,
                        });
                    }
                }
                SftpUploadOp::LeaveDir => {
                    if remote_stack.len() > 1 {
                        remote_stack.pop();
                    }
                }
                SftpUploadOp::File {
                    local_path,
                    name,
                    mode,
                    ..
                } => {
                    let parent = remote_stack
                        .last()
                        .expect("remote_stack always retains target root");
                    let remote_file = join_remote_path(parent, name);
                    let base_sent = total_sent;
                    let total_bytes = plan.total_bytes;
                    let item_name = name.clone();
                    #[cfg(unix)]
                    let attrs = FileAttributes::with_permissions(*mode);
                    #[cfg(not(unix))]
                    let attrs = {
                        let _ = mode;
                        FileAttributes::default()
                    };

                    let written = self
                        .upload_file_with_attrs(local_path, &remote_file, attrs, cancel, |p| {
                            on_progress(TransferProgress {
                                bytes_transferred: base_sent + p.bytes_transferred,
                                total_bytes: total_bytes.max(base_sent + p.bytes_transferred),
                                current_item: item_name.clone(),
                                items_completed: files_done,
                                items_total: progress_items_total,
                            });
                        })
                        .await?;
                    total_sent += written;
                    files_done += 1;
                    on_progress(TransferProgress {
                        bytes_transferred: total_sent,
                        total_bytes: total_bytes.max(total_sent),
                        current_item: name.clone(),
                        items_completed: files_done,
                        items_total: progress_items_total,
                    });
                }
            }
        }

        Ok(SftpTransferSummary {
            bytes_transferred: total_sent,
            files_transferred: files_done,
            directories_created,
        })
    }

    /// Pipelined download from `remote_path` to `local_path` with progress callbacks & cancellation.
    pub async fn download_file<F>(
        &self,
        remote_path: &str,
        local_path: &Path,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        type InflightRead = (u64, usize, PendingRequest);
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let total_bytes = match self.stat(remote_path).await {
            Ok(meta) => meta.size,
            Err(err @ (SftpError::Timeout { .. } | SftpError::Closed | SftpError::Cancelled)) => {
                return Err(err);
            }
            Err(_) => 0,
        };
        let item_label = remote_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(remote_path)
            .to_string();

        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;

        let mut local_file = tokio::fs::File::create(local_path).await?;
        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes,
            current_item: item_label.clone(),
            items_completed: 0,
            items_total: 1,
        });
        let mut progress_throttle = ProgressThrottle::new(total_bytes, 0);

        let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut next_req_offset = 0u64;
        let mut written_bytes = 0u64;
        let mut reached_eof = false;

        let transfer_res: Result<(), SftpError> = async {
            while !reached_eof || !inflight.is_empty() {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }

                // Fill pipeline up to SFTP_PIPELINE_DEPTH.
                while !reached_eof && inflight.len() < SFTP_PIPELINE_DEPTH {
                    // If total_bytes is known and non-zero, avoid spamming past EOF by more than 1 probe.
                    if total_bytes > 0 && next_req_offset > total_bytes && !inflight.is_empty() {
                        break;
                    }
                    let t = self.transport();
                    let timeout = self.request_timeout();
                    let req = t
                        .send_packet("read", timeout, |id| {
                            let mut w = PacketWriter::new(SSH_FXP_READ);
                            w.write_u32(id);
                            w.write_bytes(&handle);
                            w.write_u64(next_req_offset);
                            w.write_u32(u32::try_from(SFTP_CHUNK_SIZE).unwrap_or(u32::MAX));
                            w.finish()
                        })
                        .await?;
                    inflight.push_back((next_req_offset, SFTP_CHUNK_SIZE, req));
                    next_req_offset += SFTP_CHUNK_SIZE as u64;
                }

                let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                    break;
                };
                let pkt = req.recv("read", self.request_timeout()).await?;
                if pkt.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&pkt.payload)?;
                    if status.code == SSH_FX_EOF {
                        reached_eof = true;
                        inflight.clear();
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                let data = parse_data_response(&pkt)?;
                if data.is_empty() {
                    reached_eof = true;
                    inflight.clear();
                    break;
                }

                // Sanity check sequentiality (protects against short reads mid-stream).
                if req_offset != written_bytes {
                    return Err(SftpError::Protocol(format!(
                        "SFTP read offset mismatch: expected {written_bytes}, got {req_offset}"
                    )));
                }

                local_file.write_all(data).await?;
                written_bytes += data.len() as u64;
                if progress_throttle.should_emit(written_bytes) {
                    on_progress(TransferProgress {
                        bytes_transferred: written_bytes,
                        total_bytes: total_bytes.max(written_bytes),
                        current_item: item_label.clone(),
                        items_completed: 0,
                        items_total: 1,
                    });
                }

                // If server returned a short chunk before EOF, discard speculative higher-offset
                // reads and resume sequentially from `written_bytes` to avoid leaving a gap.
                if data.len() < req_len {
                    inflight.clear();
                    next_req_offset = written_bytes;
                    if total_bytes > 0 && written_bytes >= total_bytes {
                        reached_eof = true;
                    }
                }
            }
            local_file.flush().await?;
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, transfer_res.as_ref().err())
            .await;
        if let Err(err) = transfer_res {
            drop(local_file);
            if matches!(err, SftpError::Cancelled) {
                let _ = tokio::fs::remove_file(local_path).await;
            }
            return Err(err);
        }

        on_progress(TransferProgress {
            bytes_transferred: written_bytes,
            total_bytes: total_bytes.max(written_bytes),
            current_item: item_label,
            items_completed: 1,
            items_total: 1,
        });
        Ok(written_bytes)
    }

    /// Offset-resumable pipelined download from `remote_path` to `local_path` with partial-size
    /// verification, progress callbacks, and cooperative cancellation.
    ///
    /// Unlike [`Self::download_file`], cancelling a resumable download flushes and retains the
    /// partially downloaded local file so a subsequent call can resume cleanly from the verified offset.
    pub async fn download_file_resumable<F>(
        &self,
        remote_path: &str,
        local_path: &Path,
        resume_offset: Option<u64>,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ResumableTransferResult, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        type InflightRead = (u64, usize, PendingRequest);
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let remote_meta = self.stat(remote_path).await?;
        let total_bytes = remote_meta.size;
        let item_label = remote_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(remote_path)
            .to_string();

        let local_existing_size = match tokio::fs::metadata(local_path).await {
            Ok(meta) => Some(meta.len()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(SftpError::Io(err)),
        };

        let start_offset = match resume_offset {
            Some(explicit) => {
                if explicit > total_bytes {
                    return Err(SftpError::Protocol(format!(
                        "resume offset {explicit} exceeds remote file size {total_bytes}"
                    )));
                }
                if explicit > 0 {
                    let local_len = local_existing_size.ok_or_else(|| {
                        SftpError::Protocol(format!(
                            "cannot resume download from offset {explicit}: local file '{}' does not exist",
                            local_path.display()
                        ))
                    })?;
                    if explicit > local_len {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: requested resume offset {explicit} exceeds local partial size {local_len}"
                        )));
                    }
                    if local_len > total_bytes {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: local file size {local_len} exceeds remote file size {total_bytes}"
                        )));
                    }
                }
                explicit
            }
            None => match local_existing_size {
                Some(local_len) if local_len == total_bytes && total_bytes > 0 => {
                    on_progress(TransferProgress {
                        bytes_transferred: total_bytes,
                        total_bytes,
                        current_item: item_label,
                        items_completed: 1,
                        items_total: 1,
                    });
                    return Ok(ResumableTransferResult {
                        bytes_transferred: 0,
                        resumed_from_offset: total_bytes,
                        total_bytes,
                        skipped: true,
                    });
                }
                Some(local_len) if local_len > 0 && local_len < total_bytes => local_len,
                _ => 0,
            },
        };

        if start_offset == total_bytes && total_bytes > 0 {
            on_progress(TransferProgress {
                bytes_transferred: total_bytes,
                total_bytes,
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });
            return Ok(ResumableTransferResult {
                bytes_transferred: 0,
                resumed_from_offset: start_offset,
                total_bytes,
                skipped: true,
            });
        }

        let allow_offset_fallback = resume_offset.is_none() && start_offset > 0;
        let mut active_offset = start_offset;
        loop {
            let handle = self
                .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
                .await?;

            let mut local_file = if active_offset > 0 {
                let mut f = tokio::fs::OpenOptions::new()
                    .write(true)
                    .open(local_path)
                    .await?;
                f.set_len(active_offset).await?;
                f.seek(std::io::SeekFrom::Start(active_offset)).await?;
                f
            } else {
                tokio::fs::File::create(local_path).await?
            };

            on_progress(TransferProgress {
                bytes_transferred: active_offset,
                total_bytes,
                current_item: item_label.clone(),
                items_completed: 0,
                items_total: 1,
            });
            let mut progress_throttle = ProgressThrottle::new(total_bytes, active_offset);

            let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
            let mut next_req_offset = active_offset;
            let mut written_offset = active_offset;
            let mut reached_eof = false;

            let transfer_res: Result<(), SftpError> = async {
                while !reached_eof || !inflight.is_empty() {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }

                    let max_depth = if allow_offset_fallback
                        && active_offset > 0
                        && written_offset == active_offset
                    {
                        1
                    } else {
                        SFTP_PIPELINE_DEPTH
                    };

                    while !reached_eof && inflight.len() < max_depth {
                        if total_bytes > 0 && next_req_offset > total_bytes && !inflight.is_empty()
                        {
                            break;
                        }
                        let t = self.transport();
                        let timeout = self.request_timeout();
                        let req = t
                            .send_packet("read", timeout, |id| {
                                let mut w = PacketWriter::new(SSH_FXP_READ);
                                w.write_u32(id);
                                w.write_bytes(&handle);
                                w.write_u64(next_req_offset);
                                w.write_u32(u32::try_from(SFTP_CHUNK_SIZE).unwrap_or(u32::MAX));
                                w.finish()
                            })
                            .await?;
                        inflight.push_back((next_req_offset, SFTP_CHUNK_SIZE, req));
                        next_req_offset += SFTP_CHUNK_SIZE as u64;
                    }

                    let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                        break;
                    };
                    let pkt = req.recv("read", self.request_timeout()).await?;
                    if pkt.packet_type == SSH_FXP_STATUS {
                        let status = parse_status_payload(&pkt.payload)?;
                        if status.code == SSH_FX_EOF {
                            reached_eof = true;
                            inflight.clear();
                            break;
                        }
                        return Err(SftpError::Status {
                            code: status.code,
                            message: status.message,
                        });
                    }

                    let data = parse_data_response(&pkt)?;
                    if data.is_empty() {
                        reached_eof = true;
                        inflight.clear();
                        break;
                    }

                    if req_offset != written_offset {
                        return Err(SftpError::Protocol(format!(
                            "SFTP resumable read offset mismatch: expected {written_offset}, got {req_offset}"
                        )));
                    }

                    local_file.write_all(data).await?;
                    written_offset += data.len() as u64;
                    if progress_throttle.should_emit(written_offset) {
                        on_progress(TransferProgress {
                            bytes_transferred: written_offset,
                            total_bytes: total_bytes.max(written_offset),
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }

                    if data.len() < req_len {
                        inflight.clear();
                        next_req_offset = written_offset;
                        if total_bytes > 0 && written_offset >= total_bytes {
                            reached_eof = true;
                        }
                    }
                }
                local_file.flush().await?;
                Ok(())
            }
            .await;

            if let Err(err) = local_file.flush().await {
                tracing::debug!(%err, "failed to flush partial local download file on cleanup");
            }
            drop(local_file);
            self.close_handle_after(&handle, transfer_res.as_ref().err())
                .await;

            if let Err(ref err) = transfer_res
                && allow_offset_fallback
                && active_offset > 0
                && written_offset == active_offset
                && is_offset_seek_rejected(err)
            {
                tracing::warn!(
                    remote = %remote_path,
                    offset = active_offset,
                    %err,
                    "remote server rejected offset read during resume; falling back to full download"
                );
                active_offset = 0;
                continue;
            }
            transfer_res?;

            on_progress(TransferProgress {
                bytes_transferred: written_offset,
                total_bytes: total_bytes.max(written_offset),
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });

            return Ok(ResumableTransferResult {
                bytes_transferred: written_offset.saturating_sub(active_offset),
                resumed_from_offset: active_offset,
                total_bytes: total_bytes.max(written_offset),
                skipped: false,
            });
        }
    }

    /// Gracefully closes the SFTP channel (and disconnects the underlying SSH session if standalone).
    pub async fn close(&self) -> Result<(), SftpError> {
        self.transport().shutdown();
        if self.owns_session
            && let Some(ref session) = self.session
        {
            session.disconnect().await;
        }
        Ok(())
    }

    async fn opendir(&self, path: &str) -> Result<Vec<u8>, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("opendir", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_OPENDIR);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        parse_handle_response(&resp)
    }

    pub(crate) async fn open_file(
        &self,
        path: &str,
        pflags: u32,
        attrs: FileAttributes,
    ) -> Result<Vec<u8>, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("open", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_OPEN);
                w.write_u32(id);
                w.write_str(path);
                w.write_u32(pflags);
                w.write_attrs(&attrs);
                w.finish()
            })
            .await?;
        parse_handle_response(&resp)
    }

    async fn close_handle_with_timeout(
        &self,
        handle: &[u8],
        timeout: Duration,
    ) -> Result<(), SftpError> {
        let t = self.transport();
        let resp = t
            .request("close", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_CLOSE);
                w.write_u32(id);
                w.write_bytes(handle);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    pub(crate) async fn close_handle_after(&self, handle: &[u8], err: Option<&SftpError>) {
        let timeout = match err {
            Some(SftpError::Timeout { .. } | SftpError::Closed) => return,
            Some(SftpError::Cancelled) => self.request_timeout().min(SFTP_CANCEL_CLOSE_TIMEOUT),
            _ => self.request_timeout(),
        };
        if let Err(close_err) = self.close_handle_with_timeout(handle, timeout).await {
            tracing::debug!(err = %close_err, "best-effort SFTP handle close failed");
        }
    }
}

async fn open_sftp_subsystem(
    session: &LiveSshSession,
    timeout: Duration,
) -> Result<SftpChannelTransport, SftpError> {
    let timeout = sanitize_timeout(timeout);
    let channel = tokio::time::timeout(timeout, session.open_session_channel())
        .await
        .map_err(|_| timeout_error("open_channel", timeout))??;
    tokio::time::timeout(timeout, channel.request_subsystem(true, "sftp"))
        .await
        .map_err(|_| timeout_error("request_subsystem", timeout))?
        .map_err(|err| {
            SftpError::Transport(TransportError::ConnectionFailed(format!(
                "failed to request 'sftp' subsystem: {err}"
            )))
        })?;
    SftpChannelTransport::start_on_stream_with_timeout(channel.into_stream(), timeout).await
}

fn is_offset_seek_rejected(err: &SftpError) -> bool {
    matches!(
        err,
        SftpError::Status { code, .. }
            if *code == crate::sftp::protocol::SSH_FX_OP_UNSUPPORTED
                || *code == crate::sftp::protocol::SSH_FX_BAD_MESSAGE
                || *code == crate::sftp::protocol::SSH_FX_FAILURE
    )
}

pub(crate) fn parse_status_payload(
    payload: &[u8],
) -> Result<crate::sftp::protocol::StatusPayload, SftpError> {
    let mut r = PacketReader::new(payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_status()?)
}

pub(crate) fn expect_ok_status(resp: &RawPacket) -> Result<(), SftpError> {
    if resp.packet_type != SSH_FXP_STATUS {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_STATUS (101), got {}",
            resp.packet_type
        )));
    }
    let st = parse_status_payload(&resp.payload)?;
    if st.code == SSH_FX_OK {
        Ok(())
    } else {
        Err(SftpError::Status {
            code: st.code,
            message: st.message,
        })
    }
}

fn parse_handle_response(resp: &RawPacket) -> Result<Vec<u8>, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_HANDLE {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_HANDLE (102), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_bytes()?)
}

fn parse_attrs_response(resp: &RawPacket) -> Result<FileAttributes, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_ATTRS {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_ATTRS (105), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_attrs()?)
}

fn parse_name_response(
    resp: &RawPacket,
) -> Result<Vec<crate::sftp::protocol::NameEntry>, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_NAME {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_NAME (104), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_name_list()?)
}

/// Allocation-free ASCII case-insensitive comparison matching `str::to_ascii_lowercase().cmp`.
#[inline]
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// Allocation-free ASCII case-insensitive prefix check.
#[inline]
fn starts_with_ascii_case_insensitive(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Sorts directory entries directories-first, then ASCII case-insensitively with a case-sensitive
/// tie-breaker, without allocating per-comparison lowercase `String`s.
fn sort_dir_entries(entries: &mut [SftpDirEntry]) {
    entries.sort_by(|a, b| {
        let a_dir = a.metadata.kind == SftpFileKind::Directory;
        let b_dir = b.metadata.kind == SftpFileKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| cmp_ascii_case_insensitive(&a.name, &b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Throttles intermediate [`TransferProgress`] callbacks by time and byte cadence while callers
/// emit initial and completion progress updates unconditionally.
struct ProgressThrottle {
    min_interval: Duration,
    byte_cadence: u64,
    last_emitted_at: Instant,
    last_emitted_bytes: u64,
}

impl ProgressThrottle {
    fn new(total_bytes: u64, start_bytes: u64) -> Self {
        let byte_cadence = (total_bytes / 64).max(SFTP_PROGRESS_MIN_BYTES);
        Self::with_cadence(
            SFTP_PROGRESS_MIN_INTERVAL,
            byte_cadence,
            start_bytes,
            Instant::now(),
        )
    }

    fn with_cadence(
        min_interval: Duration,
        byte_cadence: u64,
        start_bytes: u64,
        now: Instant,
    ) -> Self {
        Self {
            min_interval,
            byte_cadence: byte_cadence.max(1),
            last_emitted_at: now,
            last_emitted_bytes: start_bytes,
        }
    }

    fn should_emit(&mut self, current_bytes: u64) -> bool {
        self.should_emit_at(Instant::now(), current_bytes)
    }

    fn should_emit_at(&mut self, now: Instant, current_bytes: u64) -> bool {
        let delta = current_bytes.saturating_sub(self.last_emitted_bytes);
        if delta == 0 {
            return false;
        }
        if delta >= self.byte_cadence
            || now.saturating_duration_since(self.last_emitted_at) >= self.min_interval
        {
            self.last_emitted_at = now;
            self.last_emitted_bytes = current_bytes;
            true
        } else {
            false
        }
    }
}

fn parse_data_response(resp: &RawPacket) -> Result<&[u8], SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_DATA {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_DATA (103), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_bytes_slice()?)
}

#[derive(Debug)]
enum SftpUploadOp {
    EnterDir {
        name: String,
        mode: u32,
    },
    LeaveDir,
    File {
        local_path: PathBuf,
        name: String,
        #[allow(
            dead_code,
            reason = "file size is retained in the upload plan for diagnostics and progress accounting"
        )]
        size: u64,
        mode: u32,
    },
}

#[derive(Debug)]
struct SftpUploadPlan {
    ops: Vec<SftpUploadOp>,
    total_bytes: u64,
    total_files: usize,
    total_dirs: usize,
    first_item_name: String,
}

fn build_sftp_upload_plan(
    paths: &[PathBuf],
    cancel: &TransferCancelToken,
) -> Result<SftpUploadPlan, SftpError> {
    let mut ops = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;
    let mut first_item_name = String::new();
    let mut visited_dirs = HashSet::new();

    for root in paths {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        collect_sftp_path_ops(
            root,
            0,
            cancel,
            &mut visited_dirs,
            &mut ops,
            &mut total_bytes,
            &mut total_files,
            &mut total_dirs,
            &mut first_item_name,
        )?;
    }

    Ok(SftpUploadPlan {
        ops,
        total_bytes,
        total_files,
        total_dirs,
        first_item_name,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive upload-plan traversal threads mutable accumulators without extra allocations"
)]
fn collect_sftp_path_ops(
    path: &Path,
    depth: usize,
    cancel: &TransferCancelToken,
    visited_dirs: &mut HashSet<PathBuf>,
    ops: &mut Vec<SftpUploadOp>,
    total_bytes: &mut u64,
    total_files: &mut usize,
    total_dirs: &mut usize,
    first_item_name: &mut String,
) -> Result<(), SftpError> {
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    if depth > MAX_SFTP_UPLOAD_DEPTH {
        tracing::warn!(
            path = %path.display(),
            depth,
            "skipping deeply nested directory during SFTP upload plan"
        );
        return Ok(());
    }

    let sym_meta = std::fs::symlink_metadata(path)?;
    // Never follow nested symlinks (prevents symlink-loop stack overflow and unintended exfil).
    // If the user explicitly dropped a top-level symlink (depth == 0), resolve it once.
    let meta = if sym_meta.file_type().is_symlink() {
        if depth > 0 {
            return Ok(());
        }
        std::fs::metadata(path)?
    } else {
        sym_meta
    };

    let name = path
        .file_name()
        .ok_or_else(|| SftpError::Protocol(format!("path has no filename: {}", path.display())))?
        .to_string_lossy()
        .into_owned();
    validate_sftp_entry_name(&name)?;

    if meta.is_dir() {
        if let Ok(canon) = std::fs::canonicalize(path)
            && !visited_dirs.insert(canon)
        {
            return Ok(());
        }
        if first_item_name.is_empty() {
            first_item_name.clone_from(&name);
        }
        *total_dirs += 1;
        let mode = local_file_mode(&meta, 0o755);
        ops.push(SftpUploadOp::EnterDir { name, mode });

        let mut children: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .collect();
        children.sort();
        for child in children {
            collect_sftp_path_ops(
                &child,
                depth + 1,
                cancel,
                visited_dirs,
                ops,
                total_bytes,
                total_files,
                total_dirs,
                first_item_name,
            )?;
        }
        ops.push(SftpUploadOp::LeaveDir);
    } else if meta.is_file() {
        if first_item_name.is_empty() {
            first_item_name.clone_from(&name);
        }
        let size = meta.len();
        let mode = local_file_mode(&meta, 0o644);
        *total_bytes = total_bytes.saturating_add(size);
        *total_files += 1;
        ops.push(SftpUploadOp::File {
            local_path: path.to_path_buf(),
            name,
            size,
            mode,
        });
    }
    Ok(())
}

#[cfg(unix)]
fn local_file_mode(meta: &std::fs::Metadata, _fallback: u32) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn local_file_mode(_meta: &std::fs::Metadata, fallback: u32) -> u32 {
    fallback
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn normalize_remote_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if has_windows_drive_prefix(trimmed)
        || (trimmed.starts_with('/') && has_windows_drive_prefix(&trimmed[1..]))
    {
        trimmed.replace('\\', "/")
    } else {
        trimmed.to_string()
    }
}

fn is_remote_absolute(path: &str) -> bool {
    path.starts_with('/') || has_windows_drive_prefix(path)
}

fn is_remote_root(path: &str) -> bool {
    if path.is_empty() || path == "/" {
        return true;
    }
    let bytes = path.as_bytes();
    // Match `C:`, `C:/`, `/C:`, `/C:/`
    if has_windows_drive_prefix(path) {
        return bytes.len() == 2 || (bytes.len() == 3 && bytes[2] == b'/');
    }
    if bytes.first() == Some(&b'/') && has_windows_drive_prefix(&path[1..]) {
        return bytes.len() == 3 || (bytes.len() == 4 && bytes[3] == b'/');
    }
    false
}

fn trim_trailing_remote_slashes(path: &str) -> String {
    if is_remote_root(path) {
        if has_windows_drive_prefix(path) && path.len() == 2 {
            return format!("{path}/");
        }
        if path.starts_with('/') && has_windows_drive_prefix(&path[1..]) && path.len() == 3 {
            return format!("{path}/");
        }
        if path.is_empty() {
            return "/".to_string();
        }
        return path.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn remote_parent_dir(path: &str) -> Option<String> {
    let clean = trim_trailing_remote_slashes(path);
    if is_remote_root(&clean) {
        return None;
    }
    let idx = clean.rfind('/')?;
    if idx == 0 {
        return Some("/".to_string());
    }
    let prefix = &clean[..idx];
    if is_remote_root(prefix) {
        return Some(trim_trailing_remote_slashes(prefix));
    }
    Some(prefix.to_string())
}

/// Validates a single remote directory entry filename returned by SFTP `READDIR` before joining
/// it onto a local destination directory.
///
/// Rejects empty names, `.`, `..`, path separators (`/` or `\`), NUL bytes, and any platform
/// non-normal path component (e.g. Windows drive prefixes such as `C:evil`) to prevent path
/// traversal writes outside the user's chosen download directory.
pub fn validate_sftp_entry_name(name: &str) -> Result<(), SftpError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(SftpError::Protocol(format!(
            "unsafe SFTP entry name rejected: {name:?}"
        )));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(()),
        _ => Err(SftpError::Protocol(format!(
            "unsafe SFTP entry path component rejected: {name:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_sftp_entry_name_rejects_traversal_and_separators() {
        validate_sftp_entry_name("report.txt").unwrap();
        validate_sftp_entry_name(".bashrc").unwrap();
        validate_sftp_entry_name("my file (1).tar.gz").unwrap();

        for bad in [
            "",
            ".",
            "..",
            "../escape",
            "sub/file",
            "sub\\file",
            "..\\escape",
            "bad\0name",
            "/etc/passwd",
            "\\Windows\\System32",
        ] {
            assert!(
                validate_sftp_entry_name(bad).is_err(),
                "expected unsafe name {bad:?} to be rejected"
            );
        }
        #[cfg(windows)]
        {
            assert!(validate_sftp_entry_name("C:evil.txt").is_err());
        }
    }

    #[test]
    fn remote_path_helpers_handle_posix_and_windows_drive_paths() {
        assert_eq!(normalize_remote_input("  /var/www/  "), "/var/www/");
        assert_eq!(
            normalize_remote_input(r"C:\Users\alice\"),
            "C:/Users/alice/"
        );
        assert_eq!(normalize_remote_input(r"/C:\temp\a"), "/C:/temp/a");

        assert!(is_remote_absolute("/srv/app"));
        assert!(is_remote_absolute("C:/Users"));
        assert!(is_remote_absolute("/C:/Users"));
        assert!(!is_remote_absolute("relative/dir"));
        assert!(!is_remote_absolute("~/drops"));

        assert!(is_remote_root("/"));
        assert!(is_remote_root("C:"));
        assert!(is_remote_root("C:/"));
        assert!(is_remote_root("/C:"));
        assert!(is_remote_root("/C:/"));
        assert!(!is_remote_root("/srv"));
        assert!(!is_remote_root("C:/Users"));
        assert!(!is_remote_root("/C:/Users"));

        assert_eq!(trim_trailing_remote_slashes("/"), "/");
        assert_eq!(trim_trailing_remote_slashes("/a/b///"), "/a/b");
        assert_eq!(trim_trailing_remote_slashes("C:"), "C:/");
        assert_eq!(trim_trailing_remote_slashes("C:/"), "C:/");
        assert_eq!(trim_trailing_remote_slashes("C:/foo/bar/"), "C:/foo/bar");
        assert_eq!(trim_trailing_remote_slashes("/C:"), "/C:/");
        assert_eq!(trim_trailing_remote_slashes("/C:/"), "/C:/");
        assert_eq!(trim_trailing_remote_slashes("/C:/foo/"), "/C:/foo");

        assert_eq!(remote_parent_dir("/"), None);
        assert_eq!(remote_parent_dir("/srv"), Some("/".to_string()));
        assert_eq!(
            remote_parent_dir("/srv/app/sub"),
            Some("/srv/app".to_string())
        );
        assert_eq!(remote_parent_dir("C:/"), None);
        assert_eq!(remote_parent_dir("C:/Users"), Some("C:/".to_string()));
        assert_eq!(
            remote_parent_dir("C:/Users/alice"),
            Some("C:/Users".to_string())
        );
        assert_eq!(remote_parent_dir("/C:/"), None);
        assert_eq!(remote_parent_dir("/C:/Users"), Some("/C:/".to_string()));
        assert_eq!(
            remote_parent_dir("/C:/Users/alice"),
            Some("/C:/Users".to_string())
        );
    }

    #[test]
    fn upload_plan_handles_dirs_depth_dedup_symlinks_and_cancel() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pawsh-sftp-plan-{}-{nanos}", std::process::id()));
        let nested = dir.join("nested");
        let empty = dir.join("empty_sub");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(dir.join("a.txt"), b"hello").unwrap();
        std::fs::write(nested.join("b.bin"), vec![1u8; 1024]).unwrap();

        let cancel = TransferCancelToken::new();
        let plan = build_sftp_upload_plan(std::slice::from_ref(&dir), &cancel).unwrap();
        assert_eq!(plan.total_files, 2);
        assert_eq!(plan.total_dirs, 3);
        assert_eq!(plan.total_bytes, 5 + 1024);
        assert_eq!(
            plan.first_item_name,
            dir.file_name().unwrap().to_string_lossy()
        );

        // Passing the same directory twice deduplicates via canonical path tracking.
        let dup_plan = build_sftp_upload_plan(&[dir.clone(), dir.clone()], &cancel).unwrap();
        assert_eq!(dup_plan.total_files, 2);
        assert_eq!(dup_plan.total_dirs, 3);

        // Depth limit skips overly nested directories without failing.
        let mut ops = Vec::new();
        let mut bytes = 0u64;
        let mut files = 0usize;
        let mut dirs_count = 0usize;
        let mut first = String::new();
        let mut visited = HashSet::new();
        collect_sftp_path_ops(
            &dir,
            MAX_SFTP_UPLOAD_DEPTH + 1,
            &cancel,
            &mut visited,
            &mut ops,
            &mut bytes,
            &mut files,
            &mut dirs_count,
            &mut first,
        )
        .unwrap();
        assert!(ops.is_empty());

        // Pre-cancelled token aborts immediately.
        let cancelled = TransferCancelToken::new();
        cancelled.cancel();
        assert!(matches!(
            build_sftp_upload_plan(std::slice::from_ref(&dir), &cancelled),
            Err(SftpError::Cancelled)
        ));

        // On Unix, verify top-level symlink resolves once while nested symlinks are skipped.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = std::env::temp_dir()
                .join(format!("pawsh-sftp-sym-{}-{nanos}.txt", std::process::id()));
            std::fs::write(&outside, b"symlinked").unwrap();
            let top_link = dir.join("top_link.txt");
            let nested_link = nested.join("skip_me.txt");
            symlink(&outside, &top_link).unwrap();
            symlink(&outside, &nested_link).unwrap();

            let sym_plan = build_sftp_upload_plan(&[top_link, nested], &cancel).unwrap();
            assert_eq!(sym_plan.total_files, 2); // top_link.txt + b.bin; nested skip_me.txt skipped
            let _ = std::fs::remove_file(&outside);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn strict_mock_sftp_resolves_target_ensures_parents_uploads_batch_and_cancels() {
        use crate::sftp::protocol::{EXT_POSIX_RENAME, SSH_FX_NO_SUCH_FILE, SSH_FXP_INIT};

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("pawsh-sftp-strict-{}-{nanos}", std::process::id()));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        let sub_dir = local_root.join("pkg").join("nested");
        let empty_dir = local_root.join("pkg").join("empty");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::create_dir_all(&empty_dir).unwrap();
        std::fs::write(local_root.join("single.txt"), b"root-file").unwrap();
        std::fs::write(local_root.join("zero.txt"), b"").unwrap();
        std::fs::write(sub_dir.join("big.bin"), vec![0x5Au8; 80_000]).unwrap();
        std::fs::write(remote_root.join("existing_file"), b"not-a-dir").unwrap();

        let (client_stream, mut server_stream) = tokio::io::duplex(128 * 1024);
        let srv_root = remote_root.clone();
        let srv_task = tokio::spawn(async move {
            let status_pkt = |req_id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(req_id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("");
                w.finish()
            };
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            ver.write_str(EXT_POSIX_RENAME);
            ver.write_str("1");
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let resolve = |p: &str| -> PathBuf {
                let trimmed = p.trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." {
                    srv_root.clone()
                } else {
                    srv_root.join(trimmed)
                }
            };

            let mut handles: HashMap<Vec<u8>, PathBuf> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_REALPATH => {
                        let p = r.read_str().unwrap_or_default();
                        if p == "." || p.is_empty() {
                            let home = "/home/tester";
                            let mut w = PacketWriter::new(SSH_FXP_NAME);
                            w.write_u32(req_id);
                            w.write_u32(1);
                            w.write_str(home);
                            w.write_str(home);
                            w.write_attrs(&FileAttributes::default());
                            w.finish()
                        } else {
                            let real = resolve(&p);
                            if real.exists() {
                                let norm = if p.starts_with('/') {
                                    p
                                } else {
                                    format!("/{p}")
                                };
                                let mut w = PacketWriter::new(SSH_FXP_NAME);
                                w.write_u32(req_id);
                                w.write_u32(1);
                                w.write_str(&norm);
                                w.write_str(&norm);
                                w.write_attrs(&FileAttributes::default());
                                w.finish()
                            } else {
                                status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such file")
                            }
                        }
                    }
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(req_id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(mode),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_MKDIR => {
                        let p = r.read_str().unwrap_or_default();
                        let _ = r.read_attrs();
                        // Strict non-recursive mkdir: fails if parent directory does not exist.
                        match std::fs::create_dir(resolve(&p)) {
                            Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                            Err(e) => status_pkt(req_id, 4, &e.to_string()),
                        }
                    }
                    SSH_FXP_OPEN => {
                        let p = r.read_str().unwrap_or_default();
                        let pflags = r.read_u32().unwrap_or(0);
                        let _ = r.read_attrs();
                        let path = resolve(&p);
                        // Strict open: never auto-creates parent directories.
                        let res = std::fs::OpenOptions::new()
                            .create((pflags & SSH_FXF_CREAT) != 0)
                            .write((pflags & SSH_FXF_WRITE) != 0)
                            .truncate((pflags & SSH_FXF_TRUNC) != 0)
                            .open(&path);
                        match res {
                            Ok(_) => {
                                let h = next_h.to_be_bytes().to_vec();
                                next_h += 1;
                                handles.insert(h.clone(), path);
                                let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                                w.write_u32(req_id);
                                w.write_bytes(&h);
                                w.finish()
                            }
                            Err(e) => status_pkt(req_id, 4, &e.to_string()),
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes().unwrap_or_default();
                        if let Some(path) = handles.get(&h) {
                            use std::io::{Seek, SeekFrom, Write};
                            match std::fs::OpenOptions::new().write(true).open(path).and_then(
                                |mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    f.write_all(&data)
                                },
                            ) {
                                Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                                Err(e) => status_pkt(req_id, 4, &e.to_string()),
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        handles.remove(&h);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    _ => status_pkt(req_id, 8, "unsupported"),
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = SftpClient::from_stream(client_stream).await.unwrap();

        // Target directory resolution
        assert_eq!(
            client
                .resolve_target_directory(Some("~"), "/fallback")
                .await,
            "/home/tester"
        );
        assert_eq!(
            client
                .resolve_target_directory(Some("~/drops/new"), "/fallback")
                .await,
            "/home/tester/drops/new"
        );
        assert_eq!(
            client.resolve_target_directory(None, "~").await,
            "/home/tester"
        );
        assert_eq!(
            client.resolve_target_directory(None, "rel/uploads/").await,
            "/home/tester/rel/uploads"
        );
        assert_eq!(
            client
                .resolve_target_directory(Some("   "), "/deep/missing/target/")
                .await,
            "/deep/missing/target"
        );

        // Upload into non-existent nested remote target with strict non-recursive mkdir.
        let cancel = TransferCancelToken::new();
        let mut updates = Vec::new();
        let summary = client
            .upload_paths(
                &[
                    local_root.join("single.txt"),
                    local_root.join("zero.txt"),
                    local_root.join("pkg"),
                ],
                "/deep/missing/target",
                &cancel,
                |p| updates.push(p),
            )
            .await
            .unwrap();
        assert_eq!(summary.files_transferred, 3);
        assert_eq!(summary.directories_created, 3);
        assert_eq!(summary.bytes_transferred, 9 + 80_000);
        assert!(updates.len() >= 4);
        assert!(
            updates
                .windows(2)
                .all(|w| w[0].bytes_transferred <= w[1].bytes_transferred)
        );

        let dest = remote_root.join("deep").join("missing").join("target");
        assert_eq!(
            std::fs::read(dest.join("single.txt")).unwrap(),
            b"root-file"
        );
        assert_eq!(std::fs::read(dest.join("zero.txt")).unwrap(), b"");
        assert_eq!(
            std::fs::read(dest.join("pkg").join("nested").join("big.bin")).unwrap(),
            vec![0x5Au8; 80_000]
        );
        assert!(dest.join("pkg").join("empty").is_dir());

        // Uploading to an existing non-directory file returns a clear error.
        let err = client
            .upload_paths(
                &[local_root.join("single.txt")],
                "/existing_file",
                &cancel,
                |_| {},
            )
            .await
            .unwrap_err();
        assert!(matches!(err, SftpError::Protocol(_)));

        // Uploading empty directory only succeeds and reports directories_created.
        let empty_only_summary = client
            .upload_paths(
                &[local_root.join("pkg").join("empty")],
                "/empty_dest",
                &cancel,
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(empty_only_summary.files_transferred, 0);
        assert_eq!(empty_only_summary.directories_created, 1);
        assert!(remote_root.join("empty_dest").join("empty").is_dir());

        // Cancellation returns SftpError::Cancelled immediately.
        let cancelled = TransferCancelToken::new();
        cancelled.cancel();
        let cancel_err = client
            .upload_paths(
                &[local_root.join("single.txt")],
                "/cancelled_dest",
                &cancelled,
                |_| {},
            )
            .await
            .unwrap_err();
        assert!(matches!(cancel_err, SftpError::Cancelled));

        client.close().await.unwrap();
        drop(client);
        let _ = srv_task.await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sort_dir_entries_matches_ascii_lowercase_ordering_and_prefix_filter() {
        let make_entry = |name: &str, kind: SftpFileKind| SftpDirEntry {
            name: name.to_string(),
            path: format!("/{name}"),
            longname: String::new(),
            metadata: SftpMetadata {
                kind,
                size: 0,
                permissions: 0o644,
                uid: None,
                gid: None,
                mtime: None,
                atime: None,
            },
        };

        let mut fast = vec![
            make_entry("zebra.txt", SftpFileKind::File),
            make_entry("Alpha", SftpFileKind::File),
            make_entry("alpha", SftpFileKind::File),
            make_entry("beta_dir", SftpFileKind::Directory),
            make_entry("Alpha_dir", SftpFileKind::Directory),
            make_entry("alpha_dir", SftpFileKind::Directory),
            make_entry("über.txt", SftpFileKind::File),
            make_entry("Über.txt", SftpFileKind::File),
            make_entry("README.md", SftpFileKind::File),
        ];
        let mut reference = fast.clone();

        sort_dir_entries(&mut fast);
        reference.sort_by(|a, b| {
            let a_dir = a.metadata.kind == SftpFileKind::Directory;
            let b_dir = b.metadata.kind == SftpFileKind::Directory;
            b_dir
                .cmp(&a_dir)
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
                .then_with(|| a.name.cmp(&b.name))
        });

        assert_eq!(fast, reference);
        assert_eq!(fast[0].name, "Alpha_dir");
        assert_eq!(fast[1].name, "alpha_dir");
        assert_eq!(fast[2].name, "beta_dir");
        assert_eq!(fast[3].name, "Alpha");
        assert_eq!(fast[4].name, "alpha");

        assert!(starts_with_ascii_case_insensitive("Cargo.toml", "cargo"));
        assert!(starts_with_ascii_case_insensitive("README.md", "read"));
        assert!(!starts_with_ascii_case_insensitive("abc", "abcd"));
        assert!(!starts_with_ascii_case_insensitive("beta", "alpha"));
    }

    #[test]
    fn progress_throttle_enforces_byte_and_time_cadence() {
        let t0 = Instant::now();
        let mut throttle =
            ProgressThrottle::with_cadence(Duration::from_millis(50), 128 * 1024, 0, t0);

        // Same byte count does not emit even after interval.
        assert!(!throttle.should_emit_at(t0 + Duration::from_millis(100), 0));

        // Sub-cadence bytes within interval are throttled.
        assert!(!throttle.should_emit_at(t0 + Duration::from_millis(10), 32 * 1024));
        assert!(!throttle.should_emit_at(t0 + Duration::from_millis(20), 64 * 1024));
        assert!(!throttle.should_emit_at(t0 + Duration::from_millis(30), 96 * 1024));

        // Reaching byte cadence emits immediately even before 50ms.
        assert!(throttle.should_emit_at(t0 + Duration::from_millis(35), 128 * 1024));
        assert!(!throttle.should_emit_at(t0 + Duration::from_millis(45), 160 * 1024));

        // Crossing 50ms time cadence emits even below byte cadence.
        assert!(throttle.should_emit_at(t0 + Duration::from_millis(86), 192 * 1024));
    }

    #[tokio::test]
    async fn pipelined_bytes_io_short_reads_and_throttled_progress_work_end_to_end() {
        use crate::sftp::protocol::{SSH_FX_NO_SUCH_FILE, SSH_FXP_INIT};
        use std::sync::atomic::AtomicUsize;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-pipeline-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();

        let (client_stream, mut server_stream) = tokio::io::duplex(512 * 1024);
        let max_read_chunk = Arc::new(AtomicUsize::new(SFTP_CHUNK_SIZE));
        let max_read_chunk_srv = Arc::clone(&max_read_chunk);
        let srv_root = remote_root.clone();

        let srv_task = tokio::spawn(async move {
            let status_pkt = |req_id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(req_id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("");
                w.finish()
            };
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let resolve = |p: &str| srv_root.join(p.trim_start_matches('/'));
            let mut handles: HashMap<Vec<u8>, PathBuf> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(req_id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(0o100644),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_OPEN => {
                        let p = r.read_str().unwrap_or_default();
                        let pflags = r.read_u32().unwrap_or(0);
                        let _ = r.read_attrs();
                        let path = resolve(&p);
                        let ok = if (pflags & SSH_FXF_WRITE) != 0 {
                            std::fs::OpenOptions::new()
                                .create((pflags & SSH_FXF_CREAT) != 0)
                                .write(true)
                                .truncate((pflags & SSH_FXF_TRUNC) != 0)
                                .open(&path)
                                .is_ok()
                        } else {
                            path.exists()
                        };
                        if ok {
                            let h = next_h.to_be_bytes().to_vec();
                            next_h += 1;
                            handles.insert(h.clone(), path);
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such file")
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes_slice().unwrap_or_default();
                        if let Some(path) = handles.get(&h) {
                            use std::io::{Seek, SeekFrom, Write};
                            match std::fs::OpenOptions::new().write(true).open(path).and_then(
                                |mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    f.write_all(data)
                                },
                            ) {
                                Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                                Err(e) => status_pkt(req_id, 4, &e.to_string()),
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_READ => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let req_len = r.read_u32().unwrap_or(0) as usize;
                        let capped = req_len.min(max_read_chunk_srv.load(Ordering::Relaxed));
                        if let Some(path) = handles.get(&h) {
                            use std::io::{Read, Seek, SeekFrom};
                            match std::fs::File::open(path).and_then(|mut f| {
                                f.seek(SeekFrom::Start(offset))?;
                                let mut buf = vec![0u8; capped];
                                let n = f.read(&mut buf)?;
                                buf.truncate(n);
                                Ok(buf)
                            }) {
                                Ok(buf) if buf.is_empty() => status_pkt(req_id, SSH_FX_EOF, "eof"),
                                Ok(buf) => {
                                    let mut w =
                                        PacketWriter::with_capacity(SSH_FXP_DATA, buf.len() + 8);
                                    w.write_u32(req_id);
                                    w.write_bytes(&buf);
                                    w.finish()
                                }
                                Err(e) => status_pkt(req_id, 4, &e.to_string()),
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        handles.remove(&h);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    _ => status_pkt(req_id, 8, "unsupported"),
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = SftpClient::from_stream(client_stream).await.unwrap();

        // 1. Pipelined write_file_bytes + read_file_bytes roundtrip over 512 KiB (16 chunks).
        let payload: Vec<u8> = (0usize..(512 * 1024))
            .map(|i| u8::try_from((i * 17 + 3) % 251).unwrap())
            .collect();
        client.write_file_bytes("/big.bin", &payload).await.unwrap();
        let read_back = client
            .read_file_bytes("/big.bin", 1024 * 1024)
            .await
            .unwrap();
        assert_eq!(read_back, payload);

        // 2. Bounded max_bytes truncation and tail reads.
        let prefix = client.read_file_bytes("/big.bin", 70_000).await.unwrap();
        assert_eq!(prefix, &payload[..70_000]);
        let cancel = TransferCancelToken::new();
        let tail = client
            .read_file_tail_bytes("/big.bin", 100_000, &cancel)
            .await
            .unwrap();
        assert_eq!(tail, &payload[payload.len() - 100_000..]);

        // 3. Server capping SSH_FXP_READ responses to 10 KiB (short-read recovery).
        max_read_chunk.store(10 * 1024, Ordering::Relaxed);
        let short_read_back = client
            .read_file_bytes("/big.bin", 120 * 1024)
            .await
            .unwrap();
        assert_eq!(short_read_back, &payload[..120 * 1024]);
        max_read_chunk.store(SFTP_CHUNK_SIZE, Ordering::Relaxed);

        // 4. Throttled on_progress on 512 KiB upload & download: start + completion always emitted,
        //    strictly fewer callbacks than 16 chunks + 2.
        let local_src = local_root.join("up.bin");
        let local_dst = local_root.join("down.bin");
        std::fs::write(&local_src, &payload).unwrap();

        let mut up_events = Vec::new();
        let uploaded = client
            .upload_file(&local_src, "/throttled.bin", &cancel, |p| up_events.push(p))
            .await
            .unwrap();
        assert_eq!(uploaded, payload.len() as u64);
        assert_eq!(up_events.first().unwrap().bytes_transferred, 0);
        assert_eq!(
            up_events.last().unwrap().bytes_transferred,
            payload.len() as u64
        );
        assert_eq!(up_events.last().unwrap().items_completed, 1);
        assert!(
            up_events.len() < 16,
            "expected throttled upload progress (<16), got {}",
            up_events.len()
        );
        assert!(
            up_events
                .windows(2)
                .all(|w| w[0].bytes_transferred <= w[1].bytes_transferred)
        );

        let mut dl_events = Vec::new();
        let downloaded = client
            .download_file("/throttled.bin", &local_dst, &cancel, |p| {
                dl_events.push(p);
            })
            .await
            .unwrap();
        assert_eq!(downloaded, payload.len() as u64);
        assert_eq!(std::fs::read(&local_dst).unwrap(), payload);
        assert_eq!(dl_events.first().unwrap().bytes_transferred, 0);
        assert_eq!(
            dl_events.last().unwrap().bytes_transferred,
            payload.len() as u64
        );
        assert_eq!(dl_events.last().unwrap().items_completed, 1);
        assert!(
            dl_events.len() < 16,
            "expected throttled download progress (<16), got {}",
            dl_events.len()
        );

        client.close().await.unwrap();
        drop(client);
        let _ = srv_task.await;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn writer_task_drains_queued_frames_before_flush() {
        use crate::sftp::protocol::SSH_FXP_INIT;
        use std::pin::Pin;
        use std::sync::atomic::AtomicUsize;
        use std::task::{Context, Poll};

        struct FlushCountingStream<S> {
            inner: S,
            flushes: Arc<AtomicUsize>,
        }

        impl<S: AsyncRead + Unpin> AsyncRead for FlushCountingStream<S> {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut tokio::io::ReadBuf<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.inner).poll_read(cx, buf)
            }
        }

        impl<S: AsyncWrite + Unpin> AsyncWrite for FlushCountingStream<S> {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<std::io::Result<usize>> {
                Pin::new(&mut self.inner).poll_write(cx, buf)
            }

            fn poll_flush(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                let res = Pin::new(&mut self.inner).poll_flush(cx);
                if matches!(res, Poll::Ready(Ok(()))) {
                    self.flushes.fetch_add(1, Ordering::Relaxed);
                }
                res
            }

            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.inner).poll_shutdown(cx)
            }
        }

        let (raw_client, mut server_stream) = tokio::io::duplex(1024 * 1024);
        let flushes = Arc::new(AtomicUsize::new(0));
        let counted_client = FlushCountingStream {
            inner: raw_client,
            flushes: Arc::clone(&flushes),
        };

        let srv_task = tokio::spawn(async move {
            let status_pkt = |req_id: u32, code: u32| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(req_id);
                w.write_u32(code);
                w.write_str("");
                w.write_str("");
                w.finish()
            };
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let mut received_writes = 0usize;
            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_OPEN => {
                        let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                        w.write_u32(req_id);
                        w.write_bytes(b"h1");
                        w.finish()
                    }
                    SSH_FXP_WRITE => {
                        received_writes += 1;
                        status_pkt(req_id, SSH_FX_OK)
                    }
                    SSH_FXP_CLOSE => status_pkt(req_id, SSH_FX_OK),
                    _ => status_pkt(req_id, 8),
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
            received_writes
        });

        let client = SftpClient::from_stream(counted_client).await.unwrap();
        // Reset flush counter after INIT handshake.
        flushes.store(0, Ordering::Relaxed);

        // 16 pipelined 32 KiB chunks + OPEN + CLOSE = 18 frames; draining queued frames before
        // flush should coalesce the 16 writes into far fewer than 16 flushes.
        let payload = vec![0xABu8; SFTP_CHUNK_SIZE * SFTP_PIPELINE_DEPTH];
        client
            .write_file_bytes("/batched.bin", &payload)
            .await
            .unwrap();

        let total_flushes = flushes.load(Ordering::Relaxed);
        assert!(
            total_flushes < SFTP_PIPELINE_DEPTH,
            "expected writer_task to drain queued frames before flush (<{SFTP_PIPELINE_DEPTH}), got {total_flushes}"
        );

        client.close().await.unwrap();
        drop(client);
        assert_eq!(srv_task.await.unwrap(), SFTP_PIPELINE_DEPTH);
    }

    #[tokio::test]
    async fn hanging_server_times_out_promptly_cleans_up_pending_and_recovers() {
        use crate::sftp::protocol::SSH_FXP_INIT;
        use std::sync::atomic::AtomicBool;

        // 1. Handshake timeout: server accepts bytes but never sends SSH_FXP_VERSION.
        let (handshake_client_io, _hanging_server_io) = tokio::io::duplex(4096);
        let t0 = Instant::now();
        let handshake_err =
            SftpClient::from_stream_with_timeout(handshake_client_io, Duration::from_millis(80))
                .await
                .err()
                .expect("hanging handshake must time out");
        assert!(handshake_err.is_timeout());
        assert!(
            matches!(handshake_err, SftpError::Timeout { ref op, timeout_secs } if op == "init" && timeout_secs == 1),
            "unexpected handshake timeout error: {handshake_err:?}"
        );
        assert!(
            t0.elapsed() < Duration::from_millis(600),
            "handshake timeout took too long: {:?}",
            t0.elapsed()
        );

        // 2. Request timeouts across stat, ls (readdir), read, and write + stale reply recovery.
        let (client_stream, mut server_stream) = tokio::io::duplex(256 * 1024);
        let hang_mode = Arc::new(AtomicBool::new(true));
        let hang_srv = Arc::clone(&hang_mode);
        let release_stale = Arc::new(tokio::sync::Notify::new());
        let release_stale_srv = Arc::clone(&release_stale);

        let srv_task = tokio::spawn(async move {
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let mut deferred_reply: Option<Vec<u8>> = None;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                match pkt.packet_type {
                    SSH_FXP_OPENDIR => {
                        // Return a handle so `ls()` hangs specifically inside `readdir`.
                        let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                        w.write_u32(req_id);
                        w.write_bytes(b"dir-h");
                        if write_packet(&mut server_stream, &w.finish()).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_OPEN => {
                        let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                        w.write_u32(req_id);
                        w.write_bytes(b"file-h");
                        if write_packet(&mut server_stream, &w.finish()).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_STAT if hang_srv.load(Ordering::Acquire) => {
                        // Capture the reply but do not send it until the client already timed out.
                        let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                        w.write_u32(req_id);
                        w.write_attrs(&FileAttributes {
                            size: Some(42),
                            permissions: Some(0o100644),
                            ..Default::default()
                        });
                        deferred_reply = Some(w.finish());
                    }
                    SSH_FXP_READDIR | SSH_FXP_READ | SSH_FXP_WRITE
                        if hang_srv.load(Ordering::Acquire) =>
                    {
                        // Intentionally swallow response to simulate a stalled SFTP server.
                    }
                    SSH_FXP_STAT => {
                        // Flush any earlier stale reply first to prove late replies for timed-out
                        // requests are cleanly ignored and do not corrupt active responses.
                        if let Some(stale) = deferred_reply.take() {
                            release_stale_srv.notify_one();
                            if write_packet(&mut server_stream, &stale).await.is_err() {
                                break;
                            }
                        }
                        let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                        w.write_u32(req_id);
                        w.write_attrs(&FileAttributes {
                            size: Some(1337),
                            permissions: Some(0o100644),
                            ..Default::default()
                        });
                        if write_packet(&mut server_stream, &w.finish()).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let mut w = PacketWriter::new(SSH_FXP_STATUS);
                        w.write_u32(req_id);
                        w.write_u32(SSH_FX_OK);
                        w.write_str("ok");
                        w.write_str("");
                        if write_packet(&mut server_stream, &w.finish()).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        });

        let client = Arc::new(
            SftpClient::from_stream_with_timeout(client_stream, Duration::from_millis(80))
                .await
                .unwrap(),
        );
        assert_eq!(client.request_timeout(), Duration::from_millis(80));

        // Hanging `stat` fires promptly and removes its pending-map entry.
        let t_stat = Instant::now();
        let stat_err = client.stat("/hang.txt").await.unwrap_err();
        assert!(
            matches!(stat_err, SftpError::Timeout { ref op, .. } if op == "stat"),
            "expected stat timeout, got {stat_err:?}"
        );
        assert!(t_stat.elapsed() < Duration::from_millis(500));
        assert_eq!(client.pending_request_count(), 0);

        // Hanging `ls` (inside `readdir`) fires promptly without double-waiting on `close_handle`.
        let t_ls = Instant::now();
        let ls_err = client.ls("/hang_dir").await.unwrap_err();
        assert!(
            matches!(ls_err, SftpError::Timeout { ref op, .. } if op == "readdir"),
            "expected readdir timeout, got {ls_err:?}"
        );
        assert!(t_ls.elapsed() < Duration::from_millis(500));
        assert_eq!(client.pending_request_count(), 0);

        // Hanging pipelined `read_file_bytes` cleans up ALL speculative in-flight pending entries.
        let t_read = Instant::now();
        let read_err = client
            .read_file_bytes("/hang.bin", 256 * 1024)
            .await
            .unwrap_err();
        assert!(
            matches!(read_err, SftpError::Timeout { ref op, .. } if op == "read"),
            "expected read timeout, got {read_err:?}"
        );
        assert!(t_read.elapsed() < Duration::from_millis(500));
        assert_eq!(client.pending_request_count(), 0);

        // Hanging pipelined `write_file_bytes` cleans up ALL in-flight pending entries.
        let t_write = Instant::now();
        let write_payload = vec![0xCCu8; SFTP_CHUNK_SIZE * 4];
        let write_err = client
            .write_file_bytes("/hang_out.bin", &write_payload)
            .await
            .unwrap_err();
        assert!(
            matches!(write_err, SftpError::Timeout { ref op, .. } if op == "write"),
            "expected write timeout, got {write_err:?}"
        );
        assert!(t_write.elapsed() < Duration::from_millis(500));
        assert_eq!(client.pending_request_count(), 0);

        // Live timeout update + recovery: once server stops hanging (even after sending a stale
        // reply for the timed-out stat), a fresh request succeeds cleanly with zero leaked entries.
        client.set_request_timeout(Duration::from_secs(2));
        assert_eq!(client.request_timeout(), Duration::from_secs(2));
        hang_mode.store(false, Ordering::Release);
        let recovered = client.stat("/recovered.txt").await.unwrap();
        assert_eq!(recovered.size, 1337);
        assert_eq!(client.pending_request_count(), 0);

        client.close().await.unwrap();
        srv_task.abort();
    }

    #[tokio::test]
    async fn concurrent_browsing_succeeds_promptly_while_large_transfers_are_in_flight() {
        use crate::sftp::protocol::SSH_FXP_INIT;
        use std::sync::atomic::AtomicBool;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-concurrent-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();
        std::fs::write(remote_root.join("readme.md"), b"hello concurrent sftp").unwrap();

        let big_payload: Vec<u8> = (0usize..(1024 * 1024))
            .map(|i| u8::try_from((i * 31 + 7) % 251).unwrap())
            .collect();
        let local_upload_src = local_root.join("large_up.bin");
        let local_download_dst = local_root.join("large_down.bin");
        std::fs::write(&local_upload_src, &big_payload).unwrap();

        let (client_stream, server_stream) = tokio::io::duplex(512 * 1024);
        let first_write_seen = Arc::new(tokio::sync::Notify::new());
        let first_write_seen_srv = Arc::clone(&first_write_seen);
        let first_read_seen = Arc::new(tokio::sync::Notify::new());
        let first_read_seen_srv = Arc::clone(&first_read_seen);
        let upload_done = Arc::new(AtomicBool::new(false));
        let download_done = Arc::new(AtomicBool::new(false));
        let srv_root = remote_root.clone();

        // Concurrent mock SFTP server: processes each request asynchronously so delayed file
        // chunks (`SSH_FXP_WRITE` / `SSH_FXP_READ`) never block instant metadata/listing RPCs.
        let srv_task = tokio::spawn(async move {
            let (mut srv_read, mut srv_write) = tokio::io::split(server_stream);
            let init = read_packet(&mut srv_read).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut srv_write, &ver.finish()).await.unwrap();

            let (reply_tx, mut reply_rx) = mpsc::channel::<Vec<u8>>(128);
            let reply_writer = tokio::spawn(async move {
                while let Some(frame) = reply_rx.recv().await {
                    if write_packet(&mut srv_write, &frame).await.is_err() {
                        break;
                    }
                }
            });

            let status_pkt = |req_id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(req_id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("");
                w.finish()
            };

            let handles: Arc<Mutex<HashMap<Vec<u8>, PathBuf>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let dir_handles: Arc<Mutex<HashMap<Vec<u8>, bool>>> =
                Arc::new(Mutex::new(HashMap::new()));
            let mut next_h = 1u32;
            let mut notified_write = false;
            let mut notified_read = false;

            while let Ok(pkt) = read_packet(&mut srv_read).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        let local = srv_root.join(p.trim_start_matches('/'));
                        let reply = match std::fs::metadata(&local) {
                            Ok(meta) => {
                                let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(req_id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(mode),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(
                                req_id,
                                crate::sftp::protocol::SSH_FX_NO_SUCH_FILE,
                                &e.to_string(),
                            ),
                        };
                        if reply_tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_OPENDIR => {
                        let _p = r.read_str().unwrap_or_default();
                        let h = format!("d{next_h}").into_bytes();
                        next_h += 1;
                        dir_handles.lock().insert(h.clone(), false);
                        let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                        w.write_u32(req_id);
                        w.write_bytes(&h);
                        if reply_tx.send(w.finish()).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_READDIR => {
                        let h = r.read_bytes().unwrap_or_default();
                        let already_sent = dir_handles.lock().get_mut(&h).map(|sent| {
                            let prev = *sent;
                            *sent = true;
                            prev
                        });
                        let reply = match already_sent {
                            Some(false) => {
                                let mut w = PacketWriter::new(SSH_FXP_NAME);
                                w.write_u32(req_id);
                                w.write_u32(1);
                                w.write_str("readme.md");
                                w.write_str("-rw-r--r-- 1 ops ops 21 Jan 1 00:00 readme.md");
                                w.write_attrs(&FileAttributes {
                                    size: Some(21),
                                    permissions: Some(0o100644),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            _ => status_pkt(req_id, SSH_FX_EOF, "eof"),
                        };
                        if reply_tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_OPEN => {
                        let p = r.read_str().unwrap_or_default();
                        let pflags = r.read_u32().unwrap_or(0);
                        let _ = r.read_attrs();
                        let path = srv_root.join(p.trim_start_matches('/'));
                        let ok = if (pflags & SSH_FXF_WRITE) != 0 {
                            std::fs::OpenOptions::new()
                                .create((pflags & SSH_FXF_CREAT) != 0)
                                .write(true)
                                .truncate((pflags & SSH_FXF_TRUNC) != 0)
                                .open(&path)
                                .is_ok()
                        } else {
                            path.exists()
                        };
                        let reply = if ok {
                            let h = format!("f{next_h}").into_bytes();
                            next_h += 1;
                            handles.lock().insert(h.clone(), path);
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(
                                req_id,
                                crate::sftp::protocol::SSH_FX_NO_SUCH_FILE,
                                "no such file",
                            )
                        };
                        if reply_tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes().unwrap_or_default();
                        if !notified_write {
                            notified_write = true;
                            first_write_seen_srv.notify_one();
                        }
                        let path_opt = handles.lock().get(&h).cloned();
                        let tx = reply_tx.clone();
                        tokio::spawn(async move {
                            // Throttle chunk ACKs so the large upload stays visibly in flight while
                            // concurrent `stat`/`ls` requests execute.
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            let reply = if let Some(path) = path_opt {
                                use std::io::{Seek, SeekFrom, Write};
                                match std::fs::OpenOptions::new().write(true).open(path).and_then(
                                    |mut f| {
                                        f.seek(SeekFrom::Start(offset))?;
                                        f.write_all(&data)
                                    },
                                ) {
                                    Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                                }
                            } else {
                                status_pkt(req_id, 4, "bad handle")
                            };
                            let _ = tx.send(reply).await;
                        });
                    }
                    SSH_FXP_READ => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let req_len = r.read_u32().unwrap_or(0) as usize;
                        if !notified_read {
                            notified_read = true;
                            first_read_seen_srv.notify_one();
                        }
                        let path_opt = handles.lock().get(&h).cloned();
                        let tx = reply_tx.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            let reply = if let Some(path) = path_opt {
                                use std::io::{Read, Seek, SeekFrom};
                                match std::fs::File::open(path).and_then(|mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    let mut buf = vec![0u8; req_len];
                                    let n = f.read(&mut buf)?;
                                    buf.truncate(n);
                                    Ok(buf)
                                }) {
                                    Ok(buf) if buf.is_empty() => {
                                        status_pkt(req_id, SSH_FX_EOF, "eof")
                                    }
                                    Ok(buf) => {
                                        let mut w = PacketWriter::with_capacity(
                                            SSH_FXP_DATA,
                                            buf.len() + 8,
                                        );
                                        w.write_u32(req_id);
                                        w.write_bytes(&buf);
                                        w.finish()
                                    }
                                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                                }
                            } else {
                                status_pkt(req_id, 4, "bad handle")
                            };
                            let _ = tx.send(reply).await;
                        });
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        handles.lock().remove(&h);
                        dir_handles.lock().remove(&h);
                        if reply_tx
                            .send(status_pkt(req_id, SSH_FX_OK, "ok"))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ => {
                        if reply_tx
                            .send(status_pkt(req_id, 8, "unsupported"))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            drop(reply_tx);
            let _ = reply_writer.await;
        });

        let client = Arc::new(SftpClient::from_stream(client_stream).await.unwrap());
        let cancel = TransferCancelToken::new();

        // Phase A: Concurrent `ls` and `stat` complete WHILE a large upload is actively in flight.
        let up_client = Arc::clone(&client);
        let up_src = local_upload_src.clone();
        let up_cancel = cancel.clone();
        let up_done_flag = Arc::clone(&upload_done);
        let upload_task = tokio::spawn(async move {
            let res = up_client
                .upload_file_resumable(&up_src, "/large_up.bin", Some(0), &up_cancel, |_| {})
                .await
                .unwrap();
            up_done_flag.store(true, Ordering::Release);
            res
        });

        // Wait until the first upload write chunk is actively in flight on the server.
        first_write_seen.notified().await;
        assert!(
            !upload_done.load(Ordering::Acquire),
            "upload should still be actively in flight"
        );

        let (ls_res, stat_res) = tokio::join!(client.ls("/"), client.stat("/readme.md"));
        assert!(
            !upload_done.load(Ordering::Acquire),
            "concurrent ls/stat must complete BEFORE the in-flight upload finishes"
        );
        let entries = ls_res.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "readme.md");
        assert_eq!(stat_res.unwrap().size, 21);

        let upload_res = upload_task.await.unwrap();
        assert_eq!(upload_res.bytes_transferred, big_payload.len() as u64);
        assert_eq!(
            std::fs::read(remote_root.join("large_up.bin")).unwrap(),
            big_payload
        );

        // Phase B: Concurrent `ls` and `stat` complete WHILE a large download is actively in flight.
        let dl_client = Arc::clone(&client);
        let dl_dst = local_download_dst.clone();
        let dl_cancel = cancel.clone();
        let dl_done_flag = Arc::clone(&download_done);
        let download_task = tokio::spawn(async move {
            let res = dl_client
                .download_file_resumable("/large_up.bin", &dl_dst, Some(0), &dl_cancel, |_| {})
                .await
                .unwrap();
            dl_done_flag.store(true, Ordering::Release);
            res
        });

        first_read_seen.notified().await;
        assert!(
            !download_done.load(Ordering::Acquire),
            "download should still be actively in flight"
        );

        let (ls2, stat2) = tokio::join!(client.ls("/"), client.stat("/readme.md"));
        assert!(
            !download_done.load(Ordering::Acquire),
            "concurrent ls/stat must complete BEFORE the in-flight download finishes"
        );
        assert_eq!(ls2.unwrap().len(), 1);
        assert_eq!(stat2.unwrap().size, 21);

        let dl_res = download_task.await.unwrap();
        assert_eq!(dl_res.bytes_transferred, big_payload.len() as u64);
        assert_eq!(std::fs::read(&local_download_dst).unwrap(), big_payload);
        assert_eq!(client.pending_request_count(), 0);

        client.close().await.unwrap();
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&base);
    }
}
