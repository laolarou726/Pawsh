//! Pipelined asynchronous SFTP v3 client with multiplexed request/response dispatch.

mod dir_ops;
mod download;
mod file_ops;
mod helpers;
mod transport;
mod upload;

#[cfg(test)]
mod tests;

use crate::session::{LiveSshSession, SshClient, SshConnectOptions};
use crate::sftp::protocol::{
    FileAttributes, PacketWriter, SSH_FXP_CLOSE, SSH_FXP_OPEN, SSH_FXP_OPENDIR,
};
use crate::sftp::{SftpBinding, SftpError};
use crate::types::SshProfile;
use parking_lot::RwLock as SyncRwLock;
use pawsh_core::TransportError;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

pub use helpers::validate_sftp_entry_name;
pub(crate) use helpers::{expect_ok_status, parse_status_payload};
pub(crate) use transport::SftpChannelTransport;

use helpers::parse_handle_response;
use transport::{sanitize_timeout, timeout_error, timeout_ms_u64};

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
pub(super) const SFTP_CANCEL_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Buffer capacity for the SFTP transport's `BufReader` and `BufWriter`.
pub(super) const SFTP_IO_BUF_CAPACITY: usize = 64 * 1024;

/// Minimum wall-clock interval between intermediate `on_progress` updates on slower links.
pub(super) const SFTP_PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(50);

/// Minimum byte delta floor between intermediate `on_progress` updates on fast links.
pub(super) const SFTP_PROGRESS_MIN_BYTES: u64 = 128 * 1024;

/// Maximum nested directory depth walked when building a recursive SFTP upload plan.
pub(super) const MAX_SFTP_UPLOAD_DEPTH: usize = 64;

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

    pub(super) async fn opendir(&self, path: &str) -> Result<Vec<u8>, SftpError> {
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
