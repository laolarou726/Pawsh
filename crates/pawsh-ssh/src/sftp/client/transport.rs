use crate::sftp::SftpError;
use crate::sftp::protocol::{
    RawPacket, SSH_FXP_VERSION, ServerVersion, decode_server_version, encode_init, read_packet,
    write_packet,
};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, BufWriter};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::{SFTP_IO_BUF_CAPACITY, SFTP_PIPELINE_DEPTH};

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
pub(super) struct PendingRequest {
    req_id: u32,
    rx: oneshot::Receiver<Result<RawPacket, SftpError>>,
    pending: PendingMap,
    completed: bool,
}

impl PendingRequest {
    pub(super) async fn recv(
        mut self,
        op: &'static str,
        timeout: Duration,
    ) -> Result<RawPacket, SftpError> {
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
pub(super) fn sanitize_timeout(timeout: Duration) -> Duration {
    if timeout.is_zero() {
        Duration::from_millis(1)
    } else {
        timeout
    }
}

#[inline]
pub(super) fn timeout_ms_u64(timeout: Duration) -> u64 {
    let millis = sanitize_timeout(timeout).as_millis();
    u64::try_from(millis).unwrap_or(u64::MAX).max(1)
}

#[inline]
pub(super) fn timeout_secs_rounded(timeout: Duration) -> u64 {
    let secs = timeout.as_secs();
    if timeout.subsec_nanos() > 0 {
        secs.saturating_add(1)
    } else {
        secs.max(1)
    }
}

#[inline]
pub(super) fn timeout_error(op: &'static str, timeout: Duration) -> SftpError {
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
    pub(super) async fn start_on_stream_with_timeout<S>(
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

    pub(super) fn register_request(&self) -> Result<(u32, PendingRequest), SftpError> {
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

    pub(super) async fn send_packet(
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

    pub(super) fn pending_count(&self) -> usize {
        self.pending.lock().requests.len()
    }

    pub(super) fn shutdown(&self) {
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
