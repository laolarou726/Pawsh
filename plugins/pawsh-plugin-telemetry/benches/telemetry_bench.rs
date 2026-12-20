use criterion::{Criterion, criterion_group, criterion_main};
use pawsh_plugin_telemetry::{
    CpuJiffies, DeltaBaseline, NetTotals, compute_rate_delta, parse_linux_proc_snapshot,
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

    group.finish();
}

criterion_group!(benches, bench_telemetry);
criterion_main!(benches);
