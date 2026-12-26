#![allow(
    clippy::print_stderr,
    reason = "benchmark harness prints idle telemetry wakeup diagnostic summary to stderr"
)]

use criterion::{Criterion, criterion_group, criterion_main};
use pawsh_plugin_telemetry::{
    CpuJiffies, DeltaBaseline, NetTotals, TelemetryConfig, TelemetrySharedState, TelemetrySnapshot,
    TelemetrySource, TelemetryStatus, compact_cpu_model, compute_rate_delta, format_mem_pair,
    format_rate_compact, format_uptime, parse_linux_proc_snapshot,
};
use std::hint::black_box;

const REALISTIC_LINUX_PROBE: &str = "\
===LINUX===
cpu  24819201 382914 9128412 184920192 84123 0 182914 12941 0 0
===MEM===
MemTotal:       65792412 kB
MemFree:        12849120 kB
MemAvailable:   41829412 kB
Buffers:         1928412 kB
Cached:         25819204 kB
SwapCached:            0 kB
Active:         19284120 kB
Inactive:       18491204 kB
SReclaimable:    2849120 kB
SUnreclaim:       928412 kB
Shmem:            412840 kB
===NET===
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 4829104821 9284102    0    0    0     0          0         0 4829104821 9284102    0    0    0     0       0          0
  eth0: 184920194812 128491024    0    0    0     0          0     18291 91284910284 89201841    0    0    0     0       0          0
docker0: 912841024 841029    0    0    0     0          0         0 412849102 412849    0    0    0     0       0          0
  wg0:  19284102412 18291042    0    0    0     0          0         0 14829102481 15829104    0    0    0     0       0          0
===LOAD===
1.84 1.62 1.49 3/942 48291
===UP===
1482914.52 21849201.18
===CPU===
AMD EPYC 9654 96-Core Processor
===CORES===
64
";

fn bench_telemetry(c: &mut Criterion) {
    let mut group = c.benchmark_group("telemetry");

    group.bench_function("parse_linux_proc_snapshot", |b| {
        b.iter(|| {
            let parsed = parse_linux_proc_snapshot(black_box(REALISTIC_LINUX_PROBE));
            black_box(parsed)
        });
    });

    let baseline = DeltaBaseline {
        cpu: Some(CpuJiffies {
            total: 219_519_000,
            idle: 185_004_315,
        }),
        net: Some(NetTotals {
            rx_bytes: 205_117_138_248,
            tx_bytes: 106_526_861_867,
        }),
        timestamp_ms: 1_700_000_000_000,
    };
    let next_cpu = Some(CpuJiffies {
        total: 219_525_400,
        idle: 185_008_795,
    });
    let next_net = Some(NetTotals {
        rx_bytes: 205_120_138_248,
        tx_bytes: 106_527_861_867,
    });

    group.bench_function("rate_delta_compute", |b| {
        b.iter(|| {
            let delta = compute_rate_delta(
                black_box(Some(&baseline)),
                black_box(next_cpu),
                black_box(next_net),
                black_box(1_700_000_002_000),
                black_box(None),
            );
            black_box(delta)
        });
    });

    let sample_snap = TelemetrySnapshot {
        source: TelemetrySource::Local,
        cpu_usage_pct: 14.3,
        cpu_model: "Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz".to_string(),
        cpu_cores: 8,
        mem_used_bytes: 7_412_000_000,
        mem_total_bytes: 16_000_000_000,
        net_rx_bytes_per_sec: 128_400,
        net_tx_bytes_per_sec: 24_100,
        load_avg: Some((1.12, 0.94, 0.88)),
        uptime_secs: Some(184_320),
        status: TelemetryStatus::Ready,
    };

    group.bench_function("snapshot_format_all_metrics", |b| {
        b.iter(|| {
            let s = black_box(&sample_snap);
            let mem = format_mem_pair(s.mem_used_bytes, s.mem_total_bytes);
            let rx = format_rate_compact(s.net_rx_bytes_per_sec);
            let tx = format_rate_compact(s.net_tx_bytes_per_sec);
            let up = format_uptime(s.uptime_secs.unwrap_or(0));
            let cpu = compact_cpu_model(&s.cpu_model);
            let pct = s.mem_usage_pct();
            black_box((mem, rx, tx, up, cpu, pct))
        });
    });

    let shared = TelemetrySharedState::new();
    group.bench_function("shared_state_current_snapshot", |b| {
        b.iter(|| black_box(shared.current_snapshot()));
    });

    // Simulate 30 consecutive 2-second idle ticks (60 s wall time) with ±0.3% idle CPU jitter
    // and minor RAM/network fluctuations. Exercises production quantized display-bucket +
    // sub-KiB/s hysteresis gating (`TelemetrySnapshot::display_changed` / `publish_local_for_bench`).
    let cfg = TelemetryConfig::default();
    let idle_ticks: Vec<TelemetrySnapshot> = (0..30usize)
        .map(|i| TelemetrySnapshot {
            cpu_usage_pct: 4.1 + ((i % 4) as f32) * 0.1,
            mem_used_bytes: 7_412_000_000 + ((i % 3) as u64) * 2_000_000,
            net_rx_bytes_per_sec: 12_500 + ((i % 5) as u64) * 15,
            net_tx_bytes_per_sec: 4_120 + ((i % 3) as u64) * 10,
            uptime_secs: Some(184_320 + (i as u64) * 2),
            ..sample_snap.clone()
        })
        .collect();

    if !std::env::args().any(|a| a == "--list") {
        let mut raw_changes = 0usize;
        let bench_state = TelemetrySharedState::new();
        let _ = bench_state.publish_local_for_bench(idle_ticks[0].clone());
        let baseline_rev = bench_state.sample_revision();
        for pair in idle_ticks.windows(2) {
            if pair[0] != pair[1] {
                raw_changes += 1;
            }
            let _ = bench_state.publish_local_for_bench(pair[1].clone());
        }
        let quantized_changes = bench_state.sample_revision().saturating_sub(baseline_rev);
        eprintln!(
            "\n=== Telemetry Idle 60s Jitter Wakeup Report (29 transitions) ===\nraw_snapshot_diff_wakeups={raw_changes}/29  quantized_display_diff_wakeups={quantized_changes}/29\n"
        );
    }

    group.bench_function("idle_jitter_60s_quantized_diff", |b| {
        b.iter(|| {
            let ticks = black_box(&idle_ticks);
            let mut published = &ticks[0];
            let mut wakeups = 0usize;
            for snap in &ticks[1..] {
                if published.display_changed(snap, black_box(&cfg)) {
                    wakeups += 1;
                    published = snap;
                }
            }
            black_box(wakeups)
        });
    });

    group.finish();
}

criterion_group!(benches, bench_telemetry);
criterion_main!(benches);
