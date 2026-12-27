//! Criterion microbenchmarks for `pawsh-core` hot paths:
//! - Non-blocking rotating file logging (`logging/*`)
//! - Lock-free `ArcSwap` i18n lookup & interpolation (`i18n/*`)

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use pawsh_core::{
    I18nRegistry, Locale, LogRotationConfig, NonBlockingLogSink, PluginId, TranslationBundle,
};
use std::hint::black_box;
use tempfile::TempDir;

pawsh_core::define_catalog! {
    catalog BenchKey (
        namespace = "bench_typed",
        en_ftl = "bench_typed-status-ok = Connected\nbench_typed-greeting = Hello, { $user }! You have { $count ->\n    [one] { $count } active session\n   *[other] { $count } active sessions\n}.\n",
        zh_cn_ftl = "bench_typed-status-ok = 已连接\nbench_typed-greeting = 你好，{ $user }！当前有 { $count } 个活动会话。\n",
    ) {
        StatusOk => "status.ok",
        Greeting => "greeting" (fn greeting(user, count)),
    }
}

const BENCH_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "bench",
    Locale::En,
    &[
        (
            "greeting",
            "Hello, {user}! You have {count} active sessions.",
        ),
        ("only_en", "Fallback English label"),
        ("status.ok", "Connected"),
    ],
);

const BENCH_BUNDLE_ZH: TranslationBundle = TranslationBundle::new(
    "bench",
    Locale::ZhCn,
    &[
        ("greeting", "你好，{user}！当前有 {count} 个活动会话。"),
        ("status.ok", "已连接"),
    ],
);

fn bench_logging(c: &mut Criterion) {
    let mut group = c.benchmark_group("logging");

    // 1. Disabled-level hot-path check (tracing fast path when no subscriber or filtered out)
    group.bench_function("disabled_level_check", |b| {
        b.iter(|| {
            tracing::trace!(target: "pawsh_bench_disabled", value = black_box(42u64), "noop");
        });
    });

    // 2. Non-blocking producer burst enqueue latency (1,000 log lines)
    let dir = TempDir::new().expect("tempdir");
    let cfg = LogRotationConfig {
        dir: dir.path().to_path_buf(),
        file_prefix: "bench-burst".to_string(),
        max_file_bytes: 64 * 1024 * 1024,
        max_files: 4,
        channel_capacity: 4096,
    };
    let (sink, guard) = NonBlockingLogSink::new(cfg).expect("log sink");
    let sample = b"2026-12-20T04:00:00Z INFO pawsh_app::workbench: session connected session_id=550e8400-e29b-41d4-a716-446655440000\n";

    group.throughput(Throughput::Elements(1000));
    group.bench_function("nonblocking_write_burst_1000", |b| {
        b.iter(|| {
            let mut accepted = 0usize;
            for _ in 0..1000 {
                if sink.try_enqueue_bytes(black_box(sample)) {
                    accepted += 1;
                }
            }
            black_box(accepted)
        });
    });
    guard.flush();
    drop(guard);

    // 3. Full rotation cycle (small max_file_bytes forcing rotate + prune + flush)
    let rot_dir = TempDir::new().expect("rot tempdir");
    let rot_cfg = LogRotationConfig {
        dir: rot_dir.path().to_path_buf(),
        file_prefix: "bench-rot".to_string(),
        max_file_bytes: 2048,
        max_files: 4,
        channel_capacity: 1024,
    };
    let (rot_sink, rot_guard) = NonBlockingLogSink::new(rot_cfg).expect("rot sink");
    group.throughput(Throughput::Elements(40));
    group.bench_function("file_rotation_cycle", |b| {
        b.iter(|| {
            for _ in 0..40 {
                let _ = rot_sink.try_enqueue_bytes(black_box(sample));
            }
            rot_guard.flush();
        });
    });
    drop(rot_guard);

    group.finish();
}

fn bench_i18n(c: &mut Criterion) {
    let mut group = c.benchmark_group("i18n");
    let owner = PluginId::new("pawsh.bench");

    let reg_en = I18nRegistry::with_core_bundles(Locale::En);
    reg_en.register_bundles(&owner, &[BENCH_BUNDLE_EN, BENCH_BUNDLE_ZH]);

    let reg_zh = I18nRegistry::with_core_bundles(Locale::ZhCn);
    reg_zh.register_bundles(&owner, &[BENCH_BUNDLE_EN, BENCH_BUNDLE_ZH]);

    group.bench_function("lookup_hit_en", |b| {
        b.iter(|| black_box(reg_en.t_static(black_box("bench.status.ok"))));
    });

    group.bench_function("lookup_hit_zh_cn", |b| {
        b.iter(|| black_box(reg_zh.t_static(black_box("bench.status.ok"))));
    });

    group.bench_function("lookup_fallback_en", |b| {
        b.iter(|| black_box(reg_zh.t_static(black_box("bench.only_en"))));
    });

    group.bench_function("format_args", |b| {
        let args = [("user", "alice"), ("count", "4")];
        b.iter(|| black_box(reg_zh.t_args(black_box("bench.greeting"), black_box(&args))));
    });

    // New architecture fast-path benchmarks
    let snap_en = reg_en.snapshot();
    let snap_zh = reg_zh.snapshot();

    group.bench_function("msg_static", |b| {
        b.iter(|| black_box(snap_zh.msg(black_box(BenchKey::StatusOk))));
    });

    group.bench_function("fmt_plural", |b| {
        b.iter(|| {
            black_box(snap_en.fmt(BenchKey::greeting(black_box("alice"), black_box(4usize))))
        });
    });

    group.bench_function("get_parts", |b| {
        b.iter(|| black_box(snap_zh.get_parts(black_box(&["bench", ".", "status.ok"]))));
    });

    let switch_reg = I18nRegistry::with_core_bundles(Locale::En);
    switch_reg.register_bundles(&owner, &[BENCH_BUNDLE_EN, BENCH_BUNDLE_ZH]);
    let mut toggle = false;
    group.bench_function("set_locale", |b| {
        b.iter(|| {
            toggle = !toggle;
            let next = if toggle { Locale::ZhCn } else { Locale::En };
            black_box(switch_reg.set_locale(black_box(next)))
        });
    });

    let batch_owners: Vec<PluginId> = (0..32)
        .map(|i| PluginId::new(format!("pawsh.bench.p{i}")))
        .collect();
    group.bench_function("batch_register", |b| {
        b.iter(|| {
            let reg = I18nRegistry::with_core_bundles(Locale::En);
            reg.batch(|tx| {
                for id in &batch_owners {
                    tx.register_bundles(id, BenchKey::BUNDLES);
                }
            });
            black_box(reg.revision())
        });
    });

    group.finish();
}

criterion_group!(core_benches, bench_logging, bench_i18n);
criterion_main!(core_benches);
