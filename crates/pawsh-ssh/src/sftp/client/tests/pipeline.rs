use super::super::*;
use crate::sftp::protocol::{
    FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_OK, SSH_FXF_CREAT,
    SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_ATTRS, SSH_FXP_CLOSE, SSH_FXP_DATA, SSH_FXP_HANDLE,
    SSH_FXP_LSTAT, SSH_FXP_NAME, SSH_FXP_OPEN, SSH_FXP_OPENDIR, SSH_FXP_READ, SSH_FXP_READDIR,
    SSH_FXP_STAT, SSH_FXP_STATUS, SSH_FXP_VERSION, SSH_FXP_WRITE, read_packet, write_packet,
};
use crate::sftp::{SftpError, TransferCancelToken};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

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

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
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

        let handles: Arc<Mutex<HashMap<Vec<u8>, PathBuf>>> = Arc::new(Mutex::new(HashMap::new()));
        let dir_handles: Arc<Mutex<HashMap<Vec<u8>, bool>>> = Arc::new(Mutex::new(HashMap::new()));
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
