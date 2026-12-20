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
use parking_lot::Mutex;
use pawsh_core::TransportError;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// Default SFTP read/write chunk size (32 KiB, universally supported by OpenSSH and dropbear).
pub const SFTP_CHUNK_SIZE: usize = 32 * 1024;

/// Maximum concurrent in-flight SFTP read/write requests during pipelined file transfers.
pub const SFTP_PIPELINE_DEPTH: usize = 16;

type PendingMap = Arc<Mutex<HashMap<u32, oneshot::Sender<Result<RawPacket, SftpError>>>>>;

struct SftpChannelTransport {
    write_tx: mpsc::Sender<Vec<u8>>,
    pending: PendingMap,
    next_id: AtomicU32,
    server_version: ServerVersion,
    writer_task: JoinHandle<()>,
    reader_task: JoinHandle<()>,
}

impl SftpChannelTransport {
    async fn start_on_stream<S>(mut stream: S) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        // Perform synchronous SFTP v3 INIT/VERSION handshake before spawning pump tasks.
        let init_pkt = encode_init();
        write_packet(&mut stream, &init_pkt).await?;
        let resp = read_packet(&mut stream).await?;
        if resp.packet_type != SSH_FXP_VERSION {
            return Err(SftpError::Protocol(format!(
                "expected SSH_FXP_VERSION (2), got packet type {}",
                resp.packet_type
            )));
        }
        let server_version = decode_server_version(&resp.payload)?;

        let (mut read_half, mut write_half) = tokio::io::split(stream);
        let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(SFTP_PIPELINE_DEPTH * 2 + 8);
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));

        let pending_writer = Arc::clone(&pending);
        let writer_task = tokio::spawn(async move {
            while let Some(frame) = write_rx.recv().await {
                if let Err(err) = write_packet(&mut write_half, &frame).await {
                    fail_all_pending(&pending_writer, &format!("SFTP write failed: {err}"));
                    break;
                }
            }
            let _ = write_half.shutdown().await;
        });

        let pending_reader = Arc::clone(&pending);
        let reader_task = tokio::spawn(async move {
            loop {
                match read_packet(&mut read_half).await {
                    Ok(pkt) => {
                        if pkt.payload.len() < 4 {
                            fail_all_pending(
                                &pending_reader,
                                "SFTP response missing request_id",
                            );
                            break;
                        }
                        let req_id = u32::from_be_bytes([
                            pkt.payload[0],
                            pkt.payload[1],
                            pkt.payload[2],
                            pkt.payload[3],
                        ]);
                        let tx = pending_reader.lock().remove(&req_id);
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

    fn alloc_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    async fn send_request(
        &self,
        req_id: u32,
        framed: Vec<u8>,
    ) -> Result<oneshot::Receiver<Result<RawPacket, SftpError>>, SftpError> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(req_id, tx);
        if self.write_tx.send(framed).await.is_err() {
            self.pending.lock().remove(&req_id);
            return Err(SftpError::Closed);
        }
        Ok(rx)
    }

    async fn request(&self, req_id: u32, framed: Vec<u8>) -> Result<RawPacket, SftpError> {
        let rx = self.send_request(req_id, framed).await?;
        rx.await.map_err(|_| SftpError::Closed)?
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
    let drained: Vec<_> = pending.lock().drain().collect();
    for (_, tx) in drained {
        let _ = tx.send(Err(SftpError::Protocol(reason.to_string())));
    }
}

/// Pure-Rust pipelined SFTP v3 client.
///
/// Can either share an existing live SSH terminal session's multiplexed `Handle`
/// ([`Self::from_live_session`]) or establish its own standalone connection
/// ([`Self::connect_standalone`]).
pub struct SftpClient {
    session: Option<LiveSshSession>,
    owns_session: bool,
    binding: SftpBinding,
    session_epoch: u64,
    transport: Arc<tokio::sync::RwLock<SftpChannelTransport>>,
}

impl SftpClient {
    /// Opens an `"sftp"` subsystem channel over an already-authenticated [`LiveSshSession`].
    pub async fn from_live_session(session: LiveSshSession) -> Result<Self, SftpError> {
        let epoch = session.epoch();
        let transport = open_sftp_subsystem(&session).await?;
        let binding = SftpBinding::BoundToSession(session.session_id());
        Ok(Self {
            session: Some(session),
            owns_session: false,
            binding,
            session_epoch: epoch,
            transport: Arc::new(tokio::sync::RwLock::new(transport)),
        })
    }

    /// Connects a standalone SSH session (no PTY/shell) and starts the `"sftp"` subsystem.
    pub async fn connect_standalone(
        profile: SshProfile,
        opts: SshConnectOptions,
    ) -> Result<Self, SftpError> {
        let session = SshClient::connect(profile, opts).await?;
        let epoch = session.epoch();
        match open_sftp_subsystem(&session).await {
            Ok(transport) => Ok(Self {
                session: Some(session),
                owns_session: true,
                binding: SftpBinding::Standalone,
                session_epoch: epoch,
                transport: Arc::new(tokio::sync::RwLock::new(transport)),
            }),
            Err(err) => {
                session.disconnect().await;
                Err(err)
            }
        }
    }

    /// Attaches directly to any already-connected SFTP v3 byte stream (primarily for tests).
    pub async fn from_stream<S>(stream: S) -> Result<Self, SftpError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let transport = SftpChannelTransport::start_on_stream(stream).await?;
        Ok(Self {
            session: None,
            owns_session: false,
            binding: SftpBinding::Standalone,
            session_epoch: 0,
            transport: Arc::new(tokio::sync::RwLock::new(transport)),
        })
    }

    /// Re-opens the `"sftp"` subsystem channel after the underlying [`LiveSshSession`]
    /// completes a silent reconnect (incrementing its connection epoch).
    pub async fn reopen_channel(&mut self) -> Result<(), SftpError> {
        let Some(ref session) = self.session else {
            return Err(SftpError::Closed);
        };
        let new_epoch = session.epoch();
        let new_transport = open_sftp_subsystem(session).await?;
        let mut guard = self.transport.write().await;
        guard.shutdown();
        *guard = new_transport;
        self.session_epoch = new_epoch;
        Ok(())
    }

    pub fn binding(&self) -> SftpBinding {
        self.binding
    }

    pub fn session_epoch(&self) -> u64 {
        self.session_epoch
    }

    pub fn is_stale_epoch(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.epoch() > self.session_epoch)
    }

    pub async fn server_version(&self) -> u32 {
        self.transport.read().await.server_version.version
    }

    pub async fn realpath(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_REALPATH);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
        let entries = parse_name_response(&resp)?;
        entries
            .into_iter()
            .next()
            .map(|e| e.filename)
            .ok_or_else(|| SftpError::Protocol("SSH_FXP_REALPATH returned empty list".to_string()))
    }

    pub async fn stat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_STAT);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn lstat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_LSTAT);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn readlink(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_READLINK);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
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
                let t = self.transport.read().await;
                let id = t.alloc_id();
                let mut w = PacketWriter::new(SSH_FXP_READDIR);
                w.write_u32(id);
                w.write_bytes(&handle);
                let resp = t.request(id, w.finish()).await?;
                drop(t);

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

        let _ = self.close_handle(&handle).await;
        read_result?;

        out.sort_by(|a, b| {
            let a_dir = a.metadata.kind == SftpFileKind::Directory;
            let b_dir = b.metadata.kind == SftpFileKind::Directory;
            b_dir
                .cmp(&a_dir)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(out)
    }

    pub async fn mkdir(&self, path: &str, mode: Option<u32>) -> Result<(), SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_MKDIR);
        w.write_u32(id);
        w.write_str(path);
        let attrs = mode
            .map_or_default(FileAttributes::with_permissions);
        w.write_attrs(&attrs);
        let resp = t.request(id, w.finish()).await?;
        expect_ok_status(&resp)
    }

    /// Atomically renames `old_path` to `new_path` using `posix-rename@openssh.com` when supported
    /// by the server, falling back cleanly to standard `SSH_FXP_RENAME`.
    pub async fn rename(&self, old_path: &str, new_path: &str) -> Result<(), SftpError> {
        let t = self.transport.read().await;
        let use_posix = t.server_version.supports_posix_rename();
        let id = t.alloc_id();
        let framed = if use_posix {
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
        };
        let resp = t.request(id, framed).await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_file(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_REMOVE);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_dir(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_RMDIR);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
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
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_SETSTAT);
        w.write_u32(id);
        w.write_str(path);
        w.write_attrs(&FileAttributes::with_permissions(mode & 0o7777));
        let resp = t.request(id, w.finish()).await?;
        expect_ok_status(&resp)
    }

    /// Reads an entire remote file into memory up to `max_bytes`.
    pub async fn read_file_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, SftpError> {
        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let mut out = Vec::new();
        let mut offset = 0u64;

        let res: Result<(), SftpError> = async {
            while out.len() < max_bytes {
                let want = SFTP_CHUNK_SIZE.min(max_bytes - out.len()) as u32;
                let t = self.transport.read().await;
                let id = t.alloc_id();
                let mut w = PacketWriter::new(SSH_FXP_READ);
                w.write_u32(id);
                w.write_bytes(&handle);
                w.write_u64(offset);
                w.write_u32(want);
                let resp = t.request(id, w.finish()).await?;
                drop(t);

                if resp.packet_type == SSH_FXP_STATUS {
                    let st = parse_status_payload(&resp.payload)?;
                    if st.code == SSH_FX_EOF {
                        break;
                    }
                    return Err(SftpError::Status {
                        code: st.code,
                        message: st.message,
                    });
                }
                let data = parse_data_response(&resp)?;
                if data.is_empty() {
                    break;
                }
                offset += data.len() as u64;
                out.extend_from_slice(&data);
            }
            Ok(())
        }
        .await;

        let _ = self.close_handle(&handle).await;
        res?;
        Ok(out)
    }

    /// Writes `bytes` to `remote_path` (creating or truncating).
    pub async fn write_file_bytes(
        &self,
        remote_path: &str,
        bytes: &[u8],
    ) -> Result<(), SftpError> {
        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                FileAttributes::default(),
            )
            .await?;

        let mut offset = 0u64;
        let res: Result<(), SftpError> = async {
            for chunk in bytes.chunks(SFTP_CHUNK_SIZE) {
                let t = self.transport.read().await;
                let id = t.alloc_id();
                let mut w = PacketWriter::with_capacity(SSH_FXP_WRITE, handle.len() + chunk.len() + 24);
                w.write_u32(id);
                w.write_bytes(&handle);
                w.write_u64(offset);
                w.write_bytes(chunk);
                let resp = t.request(id, w.finish()).await?;
                drop(t);
                expect_ok_status(&resp)?;
                offset += chunk.len() as u64;
            }
            Ok(())
        }
        .await;

        let _ = self.close_handle(&handle).await;
        res
    }

    /// Pipelined upload from `local_path` to `remote_path` with progress callbacks & cancellation.
    pub async fn upload_file<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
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
        let item_label = local_path
            .file_name().map_or_else(|| remote_path.to_string(), |n| n.to_string_lossy().into_owned());

        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                FileAttributes::default(),
            )
            .await?;

        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes,
            current_item: item_label.clone(),
            items_completed: 0,
            items_total: 1,
        });

        let mut inflight: VecDeque<(u64, oneshot::Receiver<Result<RawPacket, SftpError>>)> =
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

                let rx = {
                    let t = self.transport.read().await;
                    let id = t.alloc_id();
                    let mut w = PacketWriter::with_capacity(
                        SSH_FXP_WRITE,
                        handle.len() + n + 24,
                    );
                    w.write_u32(id);
                    w.write_bytes(&handle);
                    w.write_u64(send_offset);
                    w.write_bytes(&buf[..n]);
                    t.send_request(id, w.finish()).await?
                };
                send_offset += n as u64;
                inflight.push_back((n as u64, rx));

                if inflight.len() >= SFTP_PIPELINE_DEPTH
                    && let Some((chunk_len, rx)) = inflight.pop_front()
                {
                    let pkt = rx.await.map_err(|_| SftpError::Closed)??;
                    expect_ok_status(&pkt)?;
                    acked_bytes += chunk_len;
                    on_progress(TransferProgress {
                        bytes_transferred: acked_bytes,
                        total_bytes,
                        current_item: item_label.clone(),
                        items_completed: 0,
                        items_total: 1,
                    });
                }
            }

            while let Some((chunk_len, rx)) = inflight.pop_front() {
        if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let pkt = rx.await.map_err(|_| SftpError::Closed)??;
                expect_ok_status(&pkt)?;
                acked_bytes += chunk_len;
                on_progress(TransferProgress {
                    bytes_transferred: acked_bytes,
                    total_bytes,
                    current_item: item_label.clone(),
                    items_completed: 0,
                    items_total: 1,
                });
            }

            Ok(())
        }
        .await;

        let _ = self.close_handle(&handle).await;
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
        type InflightRead = (u64, usize, oneshot::Receiver<Result<RawPacket, SftpError>>);
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let total_bytes = self.stat(remote_path).await.map_or(0, |m| m.size);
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
                    let rx = {
                        let t = self.transport.read().await;
                        let id = t.alloc_id();
                        let mut w = PacketWriter::new(SSH_FXP_READ);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.write_u64(next_req_offset);
                        w.write_u32(SFTP_CHUNK_SIZE as u32);
                        t.send_request(id, w.finish()).await?
                    };
                    inflight.push_back((next_req_offset, SFTP_CHUNK_SIZE, rx));
                    next_req_offset += SFTP_CHUNK_SIZE as u64;
                }

                let Some((req_offset, req_len, rx)) = inflight.pop_front() else {
                    break;
                };
                let pkt = rx.await.map_err(|_| SftpError::Closed)??;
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

                local_file.write_all(&data).await?;
                written_bytes += data.len() as u64;
                on_progress(TransferProgress {
                    bytes_transferred: written_bytes,
                    total_bytes: total_bytes.max(written_bytes),
                    current_item: item_label.clone(),
                    items_completed: 0,
                    items_total: 1,
                });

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

        let _ = self.close_handle(&handle).await;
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

    /// Gracefully closes the SFTP channel (and disconnects the underlying SSH session if standalone).
    pub async fn close(&self) -> Result<(), SftpError> {
        self.transport.read().await.shutdown();
        if self.owns_session
            && let Some(ref session) = self.session
        {
            session.disconnect().await;
        }
        Ok(())
    }

    async fn opendir(&self, path: &str) -> Result<Vec<u8>, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_OPENDIR);
        w.write_u32(id);
        w.write_str(path);
        let resp = t.request(id, w.finish()).await?;
        parse_handle_response(&resp)
    }

    async fn open_file(
        &self,
        path: &str,
        pflags: u32,
        attrs: FileAttributes,
    ) -> Result<Vec<u8>, SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_OPEN);
        w.write_u32(id);
        w.write_str(path);
        w.write_u32(pflags);
        w.write_attrs(&attrs);
        let resp = t.request(id, w.finish()).await?;
        parse_handle_response(&resp)
    }

    async fn close_handle(&self, handle: &[u8]) -> Result<(), SftpError> {
        let t = self.transport.read().await;
        let id = t.alloc_id();
        let mut w = PacketWriter::new(SSH_FXP_CLOSE);
        w.write_u32(id);
        w.write_bytes(handle);
        let resp = t.request(id, w.finish()).await?;
        expect_ok_status(&resp)
    }
}

async fn open_sftp_subsystem(session: &LiveSshSession) -> Result<SftpChannelTransport, SftpError> {
    let channel = session.open_session_channel().await?;
    channel.request_subsystem(true, "sftp").await.map_err(|err| {
        SftpError::Transport(TransportError::ConnectionFailed(format!(
            "failed to request 'sftp' subsystem: {err}"
        )))
    })?;
    SftpChannelTransport::start_on_stream(channel.into_stream()).await
}

fn parse_status_payload(payload: &[u8]) -> Result<crate::sftp::protocol::StatusPayload, SftpError> {
    let mut r = PacketReader::new(payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_status()?)
}

fn expect_ok_status(resp: &RawPacket) -> Result<(), SftpError> {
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

fn parse_name_response(resp: &RawPacket) -> Result<Vec<crate::sftp::protocol::NameEntry>, SftpError> {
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

fn parse_data_response(resp: &RawPacket) -> Result<Vec<u8>, SftpError> {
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
    Ok(r.read_bytes()?)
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
        assert!(validate_sftp_entry_name("report.txt").is_ok());
        assert!(validate_sftp_entry_name(".bashrc").is_ok());
        assert!(validate_sftp_entry_name("my file (1).tar.gz").is_ok());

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
}
