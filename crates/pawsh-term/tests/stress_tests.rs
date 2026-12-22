//! Suite D — Concurrency Contention & End-to-End PTY Stress Tests (`pawsh-term`).
//!
//! Wave 2B Post-Optimization Suite:
//! Exercises the real off-thread `SessionWorkerHandle`, `ArcSwap`, `AtomicU32` mode mirror,
//! and bounded `LocalPtyTransport` with strict post-optimization latency, memory, and pacing
//! assertions enabled.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use pawsh_core::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionControlEvent, SessionId,
    SessionTarget, SessionTransport, TerminalInputEvent, TerminalSize, TransportError,
    TransportStreams,
};
use pawsh_term::{SessionWorkerHandle, WorkerConfig};
use tokio::sync::mpsc;

#[cfg(not(target_os = "windows"))]
use pawsh_core::LocalShellConfig;
#[cfg(not(target_os = "windows"))]
use pawsh_term::LocalPtyTransport;
#[cfg(not(target_os = "windows"))]
use std::sync::atomic::AtomicUsize;
#[cfg(not(target_os = "windows"))]
use tokio::sync::Notify;

fn make_64k_vte_chunk() -> Bytes {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(65 * 1024);
    let mut i = 0usize;
    while s.len() < 64 * 1024 {
        let _ = write!(
            s,
            "\x1b[32m[{i:05}]\x1b[0m \x1b[38;2;120;190;255mINFO\x1b[0m pawsh::stress: flooding VTE parser with realistic ANSI log output seq={i:06x}\r\n"
        );
        i += 1;
    }
    let mut bytes = s.into_bytes();
    bytes.truncate(64 * 1024);
    Bytes::from(bytes)
}

/// Synthetic high-bandwidth bounded transport feeding continuous 64 KiB VTE chunks
/// into `SessionWorkerHandle` until stopped.
struct SyntheticFloodTransport {
    session_id: SessionId,
    target: SessionTarget,
    chunk: Bytes,
    stop: Arc<AtomicBool>,
}

#[async_trait]
impl SessionTransport for SyntheticFloodTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        _initial_size: TerminalSize,
    ) -> Result<TransportStreams, TransportError> {
        let (out_tx, out_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let _ = ctrl_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));

        let chunk = self.chunk.clone();
        let stop = Arc::clone(&self.stop);
        tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                if out_tx.send(chunk.clone()).await.is_err() {
                    break;
                }
            }
            drop(out_tx);
            let _ = ctrl_tx.send(SessionControlEvent::Exited { code: Some(0) });
        });

        Ok(TransportStreams {
            output_rx: out_rx,
            control_rx: ctrl_rx,
        })
    }

    async fn write(&self, _data: &[u8]) -> Result<(), TransportError> {
        Ok(())
    }

    async fn resize(&self, _size: TerminalSize) -> Result<(), TransportError> {
        Ok(())
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.stop.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn percentile(sorted: &[Duration], p: f64) -> Duration {
        if sorted.is_empty() {
            return Duration::ZERO;
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "percentile index is rounded from non-negative bounded product of slice length and quantile p in 0.0..=1.0"
        )]
        let idx = ((sorted.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
        sorted[idx.min(sorted.len() - 1)]
    }

    fn summarize_us(label: &str, samples: &mut [Duration]) -> (f64, f64, f64, f64) {
        samples.sort_unstable();
        let p50 = percentile(samples, 0.50).as_secs_f64() * 1e6;
        let p95 = percentile(samples, 0.95).as_secs_f64() * 1e6;
        let p99 = percentile(samples, 0.99).as_secs_f64() * 1e6;
        let max = samples.last().copied().unwrap_or_default().as_secs_f64() * 1e6;
        println!(
            "  {label:<32} n={:<4} p50={p50:8.2}us  p95={p95:8.2}us  p99={p99:8.2}us  max={max:8.2}us",
            samples.len()
        );
        (p50, p95, p99, max)
    }

    /// Suite D-1: Continuous 3-second 64 KiB VTE flood driven by real `SessionWorkerHandle`
    /// against a 120Hz lock-free UI snapshot reader, a 60Hz interactive input encoder, AND
    /// cooperative `with_engine` UI queries.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn contention_writer_vs_120hz_reader_and_input() {
        let sid = SessionId::new();
        let stop = Arc::new(AtomicBool::new(false));
        let transport = Box::new(SyntheticFloodTransport {
            session_id: sid,
            target: SessionTarget::local_default(),
            chunk: make_64k_vte_chunk(),
            stop: Arc::clone(&stop),
        });

        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel();
        let cfg = WorkerConfig {
            initial_size: TerminalSize::new(200, 60),
            ..WorkerConfig::default()
        };
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            cfg,
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx,
        );

        // Wait briefly for flood to ramp up.
        tokio::time::sleep(Duration::from_millis(50)).await;

        let reader_worker = worker.clone();
        let reader_stop = Arc::clone(&stop);
        let reader_handle = std::thread::spawn(move || {
            let mut latencies = Vec::with_capacity(400);
            let period = Duration::from_micros(8_333);
            let mut next_tick = Instant::now() + period;
            while !reader_stop.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now < next_tick {
                    std::thread::sleep(next_tick - now);
                }
                next_tick = Instant::now() + period;

                let t0 = Instant::now();
                let _ = reader_worker.take_dirty();
                let snap = reader_worker.latest_snapshot();
                let elapsed = t0.elapsed();
                std::hint::black_box(snap.generation);
                latencies.push(elapsed);
            }
            latencies
        });

        let input_worker = worker.clone();
        let input_stop = Arc::clone(&stop);
        let input_handle = std::thread::spawn(move || {
            let mut lockfree_latencies = Vec::with_capacity(200);
            let mut coop_engine_latencies = Vec::with_capacity(60);
            let period = Duration::from_micros(16_667);
            let event = TerminalInputEvent::Text("a".to_string());
            let mut tick_idx = 0usize;
            let mut next_tick = Instant::now() + period;
            while !input_stop.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now < next_tick {
                    std::thread::sleep(next_tick - now);
                }
                next_tick = Instant::now() + period;

                let t0 = Instant::now();
                let _mode = input_worker.mode_flags();
                let encoded = input_worker.encode_input(&event);
                let elapsed = t0.elapsed();
                std::hint::black_box(encoded);
                lockfree_latencies.push(elapsed);

                // Also sample cooperative `with_engine` yield latency every 4th tick (15Hz)
                // to validate <=32 KiB cooperative slicing under flood.
                if tick_idx.is_multiple_of(4) {
                    let c0 = Instant::now();
                    let generation = input_worker.with_engine(|e| e.generation());
                    let c_elapsed = c0.elapsed();
                    std::hint::black_box(generation);
                    coop_engine_latencies.push(c_elapsed);
                }
                tick_idx += 1;
            }
            (lockfree_latencies, coop_engine_latencies)
        });

        let start = Instant::now();
        let bytes_start = worker.total_bytes_parsed();
        tokio::time::sleep(Duration::from_secs(3)).await;
        let bytes_end = worker.total_bytes_parsed();
        let elapsed_secs = start.elapsed().as_secs_f64();

        stop.store(true, Ordering::Release);
        worker.close();

        let mut reader_latencies = reader_handle.join().expect("reader thread panicked");
        let (mut input_latencies, mut coop_latencies) =
            input_handle.join().expect("input thread panicked");

        let bytes_delta = bytes_end.saturating_sub(bytes_start);
        let throughput_mib_s = (bytes_delta as f64 / (1024.0 * 1024.0)) / elapsed_secs;

        println!("\n=== Suite D-1: contention_writer_vs_120hz_reader_and_input (AFTER) ===");
        println!(
            "  duration={elapsed_secs:.2}s  parsed={:.2} MiB  throughput={throughput_mib_s:.2} MiB/s",
            bytes_delta as f64 / (1024.0 * 1024.0)
        );
        let (snap_p50_us, _, snap_p99_us, _) =
            summarize_us("120Hz UI snapshot (ArcSwap)", &mut reader_latencies);
        let (input_p50_us, _, input_p99_us, _) =
            summarize_us("60Hz input encode (lock-free)", &mut input_latencies);
        let (_, _, coop_p99_us, _) =
            summarize_us("15Hz with_engine (32KiB yield)", &mut coop_latencies);

        assert!(bytes_delta > 0, "worker must parse non-zero VTE bytes");

        #[cfg(not(debug_assertions))]
        {
            assert!(
                snap_p99_us < 200.0,
                "120Hz UI snapshot p99 must be < 200us, got {snap_p99_us:.2}us"
            );
            assert!(
                input_p99_us < 1_000.0,
                "60Hz input encode p99 must be < 1000us, got {input_p99_us:.2}us"
            );
            assert!(
                throughput_mib_s > 80.0,
                "release VTE flood throughput must exceed 80 MiB/s, got {throughput_mib_s:.2} MiB/s"
            );
            assert!(
                coop_p99_us < 1_500.0,
                "release cooperative with_engine p99 must be < 1500us, got {coop_p99_us:.2}us"
            );
        }
        #[cfg(debug_assertions)]
        {
            // Under unoptimized debug builds on shared CI VMs, a single OS scheduler preemption
            // can spike p99 (especially when n is small) past 1ms even for lock-free reads.
            // Assert generous median bounds in debug mode while enforcing strict p99 in release.
            assert!(
                snap_p50_us < 2_000.0,
                "debug 120Hz UI snapshot p50 must be < 2000us, got {snap_p50_us:.2}us"
            );
            assert!(
                input_p50_us < 2_000.0,
                "debug 60Hz input encode p50 must be < 2000us, got {input_p50_us:.2}us"
            );
            let _ = (snap_p99_us, input_p99_us, throughput_mib_s, coop_p99_us);
        }
        let _ = (snap_p50_us, input_p50_us);
    }

    /// Suite D-2: Real PTY flood (~31 MiB via `yes | head -n 400000`) through bounded
    /// `LocalPtyTransport` -> `SessionWorkerHandle` -> simulated 120Hz frame-paced UI consumer.
    /// Strictly asserts bounded memory (`<= 5 MiB`), 120Hz paced wakeups, and zero lost marker.
    #[cfg(not(target_os = "windows"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn e2e_pty_flood_bounded_memory_and_pacing() {
        let payload_line =
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let cmd = format!(
            "yes '{payload_line}' | head -n 400000; printf '\\nPAWSH_FLOOD_DONE_MARKER\\n'"
        );
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec!["-c".to_string(), cmd],
            ..Default::default()
        };

        let sid = SessionId::new();
        let transport = Box::new(LocalPtyTransport::new(sid, cfg));
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        let frame_notify = Arc::new(Notify::new());
        let ui_wakeups = Arc::new(AtomicUsize::new(0));

        let on_dirty = {
            let notify = Arc::clone(&frame_notify);
            let count = Arc::clone(&ui_wakeups);
            Arc::new(move || {
                count.fetch_add(1, Ordering::AcqRel);
                notify.notify_one();
            })
        };

        let start = Instant::now();
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(200, 60),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            on_dirty,
            ctrl_tx,
        );

        // Simulated 120Hz (8.33ms) frame-paced UI consumer: sleeps to next vsync cadence before
        // clearing `dirty_gate` and reading `latest_snapshot()`, mirroring `request_animation_frame`.
        let ui_done = Arc::new(AtomicBool::new(false));
        let ui_worker = worker.clone();
        let ui_notify = Arc::clone(&frame_notify);
        let ui_done_flag = Arc::clone(&ui_done);
        let ui_task = tokio::spawn(async move {
            let mut frames_painted = 0usize;
            while !ui_done_flag.load(Ordering::Acquire) {
                tokio::select! {
                    () = ui_notify.notified() => {
                        // Simulate 120Hz vsync frame boundary (8.33ms) before clearing dirty_gate.
                        tokio::time::sleep(Duration::from_micros(8_333)).await;
                        if ui_worker.take_dirty() {
                            let snap = ui_worker.latest_snapshot();
                            std::hint::black_box(snap.generation);
                            frames_painted += 1;
                        }
                    }
                    () = tokio::time::sleep(Duration::from_millis(20)) => {}
                }
            }
            frames_painted
        });

        let mut exit_code: Option<i32> = None;
        let deadline = tokio::time::sleep(Duration::from_secs(45));
        tokio::pin!(deadline);

        loop {
            tokio::select! {
                () = &mut deadline => panic!(
                    "timed out waiting for PTY flood to finish; parsed={} bytes",
                    worker.total_bytes_parsed()
                ),
                ev = ctrl_rx.recv() => match ev {
                    Some((_, SessionControlEvent::Exited { code })) => {
                        exit_code = code;
                    }
                    Some((_, SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. }))) => {
                        break;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        }

        let elapsed = start.elapsed();
        ui_done.store(true, Ordering::Release);
        frame_notify.notify_waiters();
        let frames_painted = ui_task.await.expect("UI consumer task panicked");

        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        let total_bytes = worker.total_bytes_parsed();
        let peak_queued_bytes = worker.peak_queued_bytes();
        let peak_channel_len = worker.peak_channel_len();
        let wakeups = ui_wakeups.load(Ordering::Acquire);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "elapsed_ms >= 0.0 so frame-paced 120Hz wakeup budget is a non-negative integer count"
        )]
        let wakeup_budget = (elapsed_ms.max(0.0) / 8.0 + 15.0) as usize;
        let throughput_mib_s = (total_bytes as f64 / (1024.0 * 1024.0)) / elapsed.as_secs_f64();

        let marker_hits = worker.with_engine(|e| e.search_text("PAWSH_FLOOD_DONE_MARKER"));
        worker.close();

        println!("\n=== Suite D-2: e2e_pty_flood_bounded_memory_and_pacing (AFTER) ===");
        println!(
            "  elapsed={elapsed_ms:.1}ms  total={:.2} MiB  throughput={throughput_mib_s:.2} MiB/s",
            total_bytes as f64 / (1024.0 * 1024.0)
        );
        println!(
            "  peak_channel_len={peak_channel_len} chunks  peak_queued_bytes={:.2} MiB ({peak_queued_bytes} B)",
            peak_queued_bytes as f64 / (1024.0 * 1024.0)
        );
        println!(
            "  ui_wakeups={wakeups}  frames_painted={frames_painted}  (120Hz budget <= {wakeup_budget})  exit_code={exit_code:?}  marker_hits={}",
            marker_hits.len()
        );

        assert!(
            total_bytes > 20 * 1024 * 1024,
            "expected >20 MiB PTY flood payload, got {total_bytes}"
        );
        assert!(
            peak_queued_bytes <= 5 * 1024 * 1024,
            "peak queued bytes must be <= 5 MiB (bounded backpressure), got {peak_queued_bytes} B"
        );
        assert!(
            wakeups <= wakeup_budget,
            "UI wakeups must be 120Hz frame-paced ({wakeups} > {wakeup_budget})"
        );
        assert!(
            !marker_hits.is_empty(),
            "final marker PAWSH_FLOOD_DONE_MARKER must not be lost"
        );
        assert_eq!(exit_code, Some(0), "flood command should exit cleanly");
    }

    /// Suite D-3: 3 concurrently flooding PTYs + 1 interactive `/bin/sh` PTY each running on
    /// its own off-thread `SessionWorkerHandle`, strictly asserting `p95 < 50 ms` interactive RTT.
    #[cfg(not(target_os = "windows"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn e2e_4pane_concurrent_pty_flood_responsiveness() {
        const PINGS: usize = 15;

        let flood_cmd = "yes '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef' | head -n 400000";

        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel();
        let hooks = Arc::new(AtomicU64::new(0));
        let mut flood_workers = Vec::with_capacity(3);

        for _ in 0..3 {
            let cfg = LocalShellConfig {
                program: Some("/bin/sh".to_string()),
                args: vec!["-c".to_string(), flood_cmd.to_string()],
                ..Default::default()
            };
            let sid = SessionId::new();
            let worker = SessionWorkerHandle::spawn(
                &tokio::runtime::Handle::current(),
                sid,
                Box::new(LocalPtyTransport::new(sid, cfg)),
                WorkerConfig {
                    initial_size: TerminalSize::new(100, 30),
                    scrollback_lines: 2_000,
                    ..WorkerConfig::default()
                },
                Arc::clone(&hooks),
                Arc::new(|| {}),
                ctrl_tx.clone(),
            );
            flood_workers.push(worker);
        }

        let interactive_notify = Arc::new(Notify::new());
        let interactive_sid = SessionId::new();
        let interactive_worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            interactive_sid,
            Box::new(LocalPtyTransport::new(
                interactive_sid,
                LocalShellConfig {
                    program: Some("/bin/sh".to_string()),
                    args: Vec::new(),
                    ..Default::default()
                },
            )),
            WorkerConfig {
                initial_size: TerminalSize::new(100, 30),
                scrollback_lines: 2_000,
                ..WorkerConfig::default()
            },
            Arc::clone(&hooks),
            {
                let n = Arc::clone(&interactive_notify);
                Arc::new(move || n.notify_one())
            },
            ctrl_tx,
        );

        // Wait for `/bin/sh` to initialize prompt (format-split so PTY echo doesn't false-match).
        interactive_worker.write_bytes(b"printf 'PAWSH_%s\\n' 'READY'\n".to_vec());
        let ready_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                Instant::now() < ready_deadline,
                "interactive shell failed to print PAWSH_READY"
            );
            let _ = interactive_worker.take_dirty();
            if interactive_worker.with_engine(|e| !e.search_text("PAWSH_READY").is_empty()) {
                break;
            }
            let _ = tokio::time::timeout(Duration::from_millis(50), interactive_notify.notified())
                .await;
        }

        let mut rtt_samples = Vec::with_capacity(PINGS);

        for ping_idx in 0..PINGS {
            let marker = format!("PAWSH_PING_{ping_idx:02}_OK");
            let cmd = format!("printf 'PAWSH_PING_%s_OK\\n' '{ping_idx:02}'\n");
            let _ = interactive_worker.take_dirty();
            let sent_at = Instant::now();
            interactive_worker.write_bytes(cmd.into_bytes());

            let ping_deadline = Instant::now() + Duration::from_secs(15);
            loop {
                assert!(
                    Instant::now() < ping_deadline,
                    "timed out waiting for interactive echo {marker}"
                );
                let _ =
                    tokio::time::timeout(Duration::from_millis(20), interactive_notify.notified())
                        .await;
                let _ = interactive_worker.take_dirty();
                let snap = interactive_worker.latest_snapshot();
                std::hint::black_box(snap.generation);
                if interactive_worker.with_engine(|e| !e.search_text(&marker).is_empty()) {
                    rtt_samples.push(sent_at.elapsed());
                    break;
                }
            }
        }

        let flood_bytes_total: u64 = flood_workers
            .iter()
            .map(SessionWorkerHandle::total_bytes_parsed)
            .sum();
        interactive_worker.close();
        for w in &flood_workers {
            w.close();
        }

        rtt_samples.sort_unstable();
        let p50_ms = percentile(&rtt_samples, 0.50).as_secs_f64() * 1000.0;
        let p95_ms = percentile(&rtt_samples, 0.95).as_secs_f64() * 1000.0;
        let p99_ms = percentile(&rtt_samples, 0.99).as_secs_f64() * 1000.0;
        let max_ms = rtt_samples
            .last()
            .copied()
            .unwrap_or_default()
            .as_secs_f64()
            * 1000.0;

        println!("\n=== Suite D-3: e2e_4pane_concurrent_pty_flood_responsiveness (AFTER) ===");
        println!(
            "  flood_parsed={:.2} MiB across 3 concurrent workers  pings={}",
            flood_bytes_total as f64 / (1024.0 * 1024.0),
            rtt_samples.len()
        );
        println!(
            "  interactive RTT: p50={p50_ms:6.2}ms  p95={p95_ms:6.2}ms  p99={p99_ms:6.2}ms  max={max_ms:6.2}ms"
        );

        assert_eq!(rtt_samples.len(), PINGS, "all interactive pings must reply");
        #[cfg(not(debug_assertions))]
        assert!(
            p95_ms < 50.0,
            "interactive pane round-trip p95 must be < 50ms under 3-pane flood, got {p95_ms:.2}ms"
        );
        let _ = p95_ms;
    }

    /// Suite D-4: Rapidly resizes an active flooding PTY 100 times through `SessionWorkerHandle`,
    /// strictly asserting zero panics, zero deadlocks, grid invariants, and clean close.
    #[cfg(not(target_os = "windows"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn e2e_resize_storm_under_active_pty_output() {
        let cmd = "yes 'abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789' | head -n 250000";
        let cfg = LocalShellConfig {
            program: Some("/bin/sh".to_string()),
            args: vec!["-c".to_string(), cmd.to_string()],
            ..Default::default()
        };

        let sid = SessionId::new();
        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel();
        let worker = SessionWorkerHandle::spawn(
            &tokio::runtime::Handle::current(),
            sid,
            Box::new(LocalPtyTransport::new(sid, cfg)),
            WorkerConfig {
                initial_size: TerminalSize::new(80, 24),
                scrollback_lines: 5_000,
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(|| {}),
            ctrl_tx,
        );

        let sizes = [
            TerminalSize::new(80, 24),
            TerminalSize::new(132, 43),
            TerminalSize::new(200, 60),
            TerminalSize::new(40, 12),
            TerminalSize::new(160, 48),
            TerminalSize::new(60, 20),
        ];

        let start = Instant::now();
        let mut resize_latencies = Vec::with_capacity(100);

        for step in 0..100usize {
            let target_size = sizes[step % sizes.len()];
            let t0 = Instant::now();
            worker.resize(target_size);
            resize_latencies.push(t0.elapsed());

            if step.is_multiple_of(10) {
                let snap = worker.latest_snapshot();
                assert_eq!(
                    snap.rows.len(),
                    usize::from(snap.size.rows),
                    "snapshot row count invariant violated after resize #{step}"
                );
                assert_eq!(
                    snap.row_cells(0).len(),
                    usize::from(snap.size.cols),
                    "snapshot column count invariant violated after resize #{step}"
                );
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }

        let storm_elapsed = start.elapsed();
        let bytes_parsed = worker.total_bytes_parsed();

        worker.close();
        assert!(worker.is_closed(), "worker must report closed");

        println!("\n=== Suite D-4: e2e_resize_storm_under_active_pty_output (AFTER) ===");
        println!(
            "  100 resizes in {:.1}ms  parsed={:.2} MiB",
            storm_elapsed.as_secs_f64() * 1000.0,
            bytes_parsed as f64 / (1024.0 * 1024.0)
        );
        summarize_us("per-resize latency", &mut resize_latencies);
    }
}
