//! Suite A (VTE/Engine Throughput) and Suite B (Snapshot, Scrollback & Resize)
//! Criterion benchmarks for `pawsh-term`.
//!
//! Benchmark IDs are kept byte-for-byte identical to Wave 2.0 (`before`) so
//! `cargo bench -p pawsh-term --bench engine_bench -- --baseline before` compares directly.

#![allow(
    clippy::print_stdout,
    reason = "benchmark harness prints allocation report metrics to stdout"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use criterion::{BenchmarkId, Criterion, Throughput};
use parking_lot::Mutex;
use pawsh_core::{SearchMatch, SearchMatchSnapshot, SearchQuery, TerminalSize};
use pawsh_term::{SearchIndex, TerminalEngine};
use std::hint::black_box;

// ---------------------------------------------------------------------------
// Gated Counting Global Allocator (zero-noise during Criterion timing)
// ---------------------------------------------------------------------------

struct TrackingAlloc;

static TRACKING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL_ALLOC: TrackingAlloc = TrackingAlloc;

// SAFETY: `TrackingAlloc` delegates all allocation, deallocation, and reallocation calls directly
// to `std::alloc::System` while only updating relaxed atomic counters, preserving all
// `GlobalAlloc` alignment, lifetime, and memory-safety invariants.
unsafe impl GlobalAlloc for TrackingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: Caller upholds `GlobalAlloc::alloc` preconditions; delegating to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller upholds `GlobalAlloc::dealloc` preconditions; `ptr` came from `System`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        // SAFETY: Caller upholds `GlobalAlloc::realloc` preconditions; `ptr` came from `System`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    ALLOC_CALLS.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    TRACKING_ENABLED.store(true, Ordering::SeqCst);
    let out = f();
    TRACKING_ENABLED.store(false, Ordering::SeqCst);
    let calls = ALLOC_CALLS.load(Ordering::SeqCst);
    let bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    (out, calls, bytes)
}

// ---------------------------------------------------------------------------
// Deterministic Workload Generators (byte-for-byte identical to Wave 2.0)
// ---------------------------------------------------------------------------

fn gen_plain_ascii_flood(target_bytes: usize) -> Vec<u8> {
    let mut out = String::with_capacity(target_bytes + 256);
    let mut i: u64 = 0;
    while out.len() < target_bytes {
        let _ = writeln!(
            out,
            "[{:06}] INFO  pawsh_build::compile: compiled crate module_{:03} (lines={}, elapsed={}us) src/engine/pipeline/stage_{:02}.rs\r",
            i,
            i % 128,
            120 + (i * 17) % 900,
            40 + (i * 31) % 450,
            i % 32
        );
        i += 1;
    }
    let mut bytes = out.into_bytes();
    bytes.truncate(target_bytes);
    bytes
}

fn gen_heavy_sgr_truecolor(target_bytes: usize) -> Vec<u8> {
    let mut out = String::with_capacity(target_bytes + 512);
    let mut i: u32 = 0;
    while out.len() < target_bytes {
        let r1 = i.wrapping_mul(37) % 220 + 30;
        let g1 = i.wrapping_mul(73) % 220 + 30;
        let b1 = i.wrapping_mul(113) % 220 + 30;
        let r2 = i.wrapping_mul(19) % 60 + 12;
        let g2 = i.wrapping_mul(29) % 60 + 12;
        let b2 = i.wrapping_mul(43) % 60 + 12;
        let _ = write!(
            out,
            "\x1b[1;38;2;{r1};{g1};{b1};48;2;{r2};{g2};{b2}mfn\x1b[0m \
             \x1b[3;38;2;{g1};{b1};{r1}mrender_row_{i:05}\x1b[0m\
             (\x1b[4:3;38;5;{}mctx\x1b[0m: &mut \x1b[38;2;{b1};{r1};{g1}mCanvas\x1b[0m) -> \
             \x1b[38;5;{}mResult\x1b[0m<usize> {{ /* diff +{r1} -{g1} */ }}\r\n",
            16 + (i % 216),
            200 + (i % 55),
        );
        i += 1;
    }
    let mut bytes = out.into_bytes();
    bytes.truncate(target_bytes);
    bytes
}

fn gen_tui_redraw_storm(size: TerminalSize, frames: usize) -> Vec<Vec<u8>> {
    let cols = size.cols as usize;
    let rows = size.rows as usize;
    let mut result = Vec::with_capacity(frames);

    for frame in 0..frames {
        let mut buf = String::with_capacity(cols * 8);
        if frame % 10 == 0 {
            buf.push_str("\x1b[H");
            let _ = write!(
                buf,
                "\x1b[7;1m PAWSH-TOP  frame={frame:04}  CPU {:02}.{}%  MEM 4.12G/32.0G  TASKS 412 \x1b[0m\x1b[K",
                (frame * 7) % 99,
                frame % 10
            );
            for r in 2..=rows {
                let cpu = (frame + r * 13) % 100;
                let bar_fill = (cpu * 20) / 100;
                let _ = write!(
                    buf,
                    "\x1b[{r};1H\x1b[38;5;{}m{:5}\x1b[0m worker-{:02} [\x1b[32m{}\x1b[90m{}\x1b[0m] {:3}% rss={:4}M\x1b[K",
                    32 + (r % 180),
                    1000 + r,
                    r,
                    &"####################"[..bar_fill],
                    &"...................."[..20 - bar_fill],
                    cpu,
                    128 + ((frame + r * 19) % 1024),
                );
            }
        } else {
            let _ = write!(
                buf,
                "\x1b[1;1H\x1b[7;1m PAWSH-TOP  frame={frame:04}  CPU {:02}.{}% \x1b[0m\x1b[K",
                (frame * 11) % 99,
                frame % 10
            );
            for k in 0..4 {
                let r = 2 + ((frame + k * 5) % (rows.saturating_sub(2).max(1)));
                let _ = write!(
                    buf,
                    "\x1b[{r};1H\x1b[36m{:5}\x1b[0m active-{:02} cpu={:2}.{}% io={}K/s\x1b[K",
                    2000 + r,
                    k,
                    (frame * 3 + k * 17) % 99,
                    (frame + k) % 10,
                    (frame * 13 + k * 7) % 4096
                );
            }
            let _ = write!(
                buf,
                "\x1b[{rows};1H\x1b[7m F1Help F2Setup F3Search F5Tree F9Kill F10Quit (tick {frame}) \x1b[0m\x1b[K"
            );
        }
        result.push(buf.into_bytes());
    }
    result
}

fn gen_wide_cjk_emoji_combining(target_bytes: usize) -> Vec<u8> {
    let mut out = String::with_capacity(target_bytes + 512);
    let mut i: usize = 0;
    while out.len() < target_bytes {
        let _ = write!(
            out,
            "\x1b[38;5;39m\u{f07b}\x1b[0m \x1b[1m~/项目/终端渲染\x1b[0m \x1b[38;5;114m\u{e725} main\x1b[0m \u{e0b0} \
             日志#{i:05}: 高性能终端模拟器测试 — 日本語テキスト・한국어・re\u{0301}sume\u{0301} naive\u{0308} \
             🚀🔥👨‍👩‍👧‍👦✅\r\n"
        );
        i += 1;
    }
    let mut end = target_bytes.min(out.len());
    while end > 0 && !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out.into_bytes()
}

fn populate_engine_grid(size: TerminalSize, scrollback: usize, lines: usize) -> TerminalEngine {
    let mut engine = TerminalEngine::new(size, scrollback);
    let mut chunk = String::with_capacity(64 * 1024);
    for i in 0..lines {
        let marker = if i % 250 == 42 {
            " ERROR_MARKER_42_TIMEOUT"
        } else {
            ""
        };
        let _ = write!(
            chunk,
            "[{i:06}] \x1b[32mINFO\x1b[0m session::stream: processed frame={i} cols={} rows={} checksum={:08x}{marker}\r\n",
            size.cols,
            size.rows,
            (i as u64).wrapping_mul(2_654_435_761) & u64::from(u32::MAX)
        );
        if chunk.len() >= 60 * 1024 {
            engine.process_bytes(chunk.as_bytes());
            chunk.clear();
        }
    }
    if !chunk.is_empty() {
        engine.process_bytes(chunk.as_bytes());
    }
    engine
}

fn make_full_screen_payload(size: TerminalSize, tick: usize) -> Vec<u8> {
    let mut buf = String::with_capacity(size.cols as usize * size.rows as usize * 2);
    buf.push_str("\x1b[H");
    for r in 0..size.rows {
        let color = 31 + ((r as usize + tick) % 7);
        let _ = write!(
            buf,
            "\x1b[{};1H\x1b[{color}mRow {:03} tick {:06} | pawsh full-screen churn workload payload 0123456789abcdef\x1b[0m\x1b[K",
            r + 1,
            r,
            tick
        );
    }
    buf.into_bytes()
}

// ---------------------------------------------------------------------------
// Pre-Criterion Allocation Report for Suite B Snapshots
// ---------------------------------------------------------------------------

fn print_snapshot_alloc_report() {
    println!("\n=== Suite B Allocation Report (TrackingAlloc, AFTER Optimization) ===");
    println!(
        "{:<34} | {:>12} | {:>14}",
        "Benchmark ID", "allocs/op", "bytes/op"
    );
    println!("{:-<34}-+-{:-<12}-+-{:-<14}", "", "", "");

    for (label, size) in [
        ("snapshot/1_row_dirty_80x24", TerminalSize::new(80, 24)),
        ("snapshot/1_row_dirty_200x60", TerminalSize::new(200, 60)),
    ] {
        let mut engine = populate_engine_grid(size, 10_000, size.rows as usize + 100);
        // Prime initial snapshot so damage tracking starts from clean baseline.
        black_box(engine.sync_snapshot());
        let update = format!(
            "\x1b[{};1H\x1b[2Kuser@pawsh ~/src $ tick 00000001",
            size.rows
        );
        engine.process_bytes(update.as_bytes());
        let (snap, allocs, bytes) = measure_allocs(|| engine.sync_snapshot());
        black_box(snap);
        println!("{label:<34} | {allocs:>12} | {bytes:>14}");
    }

    for (label, size) in [
        ("snapshot/full_churn_80x24", TerminalSize::new(80, 24)),
        ("snapshot/full_churn_200x60", TerminalSize::new(200, 60)),
    ] {
        let mut engine = populate_engine_grid(size, 10_000, size.rows as usize + 100);
        black_box(engine.sync_snapshot());
        let full = make_full_screen_payload(size, 1);
        engine.process_bytes(&full);
        let (snap, allocs, bytes) = measure_allocs(|| engine.sync_snapshot());
        black_box(snap);
        println!("{label:<34} | {allocs:>12} | {bytes:>14}");
    }

    {
        let size = TerminalSize::new(200, 60);
        let mut engine = populate_engine_grid(size, 10_000, 200);
        let snap = engine.sync_snapshot();
        let (clones, allocs, bytes) = measure_allocs(|| {
            let c1 = Arc::clone(&snap);
            let c2 = Arc::clone(&snap);
            let c3 = Arc::clone(&snap);
            let c4 = Arc::clone(&snap);
            (c1, c2, c3, c4)
        });
        black_box(clones);
        println!(
            "{:<34} | {:>12} | {:>14}",
            "snapshot/clone_for_render_200x60", allocs, bytes
        );
    }
    println!();
}

// ---------------------------------------------------------------------------
// Suite A — VTE / Engine Throughput
// ---------------------------------------------------------------------------

fn bench_suite_a_vte(c: &mut Criterion) {
    let mut group = c.benchmark_group("vte");
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_millis(1600));
    group.sample_size(15);

    let ascii_4m = gen_plain_ascii_flood(4 * 1024 * 1024);
    for (label, size, chunk_size) in [
        ("80x24_64k", TerminalSize::new(80, 24), 64 * 1024),
        ("200x60_64k", TerminalSize::new(200, 60), 64 * 1024),
        ("200x60_4k", TerminalSize::new(200, 60), 4 * 1024),
    ] {
        group.throughput(Throughput::Bytes(ascii_4m.len() as u64));
        let mut engine = TerminalEngine::new(size, 10_000);
        engine.process_bytes(&ascii_4m[..256 * 1024]);
        group.bench_with_input(
            BenchmarkId::new("plain_ascii_flood", label),
            &ascii_4m,
            |b, payload| {
                b.iter(|| {
                    for chunk in payload.chunks(chunk_size) {
                        engine.process_bytes(black_box(chunk));
                    }
                    black_box(engine.generation())
                });
            },
        );
    }

    let sgr_2m = gen_heavy_sgr_truecolor(2 * 1024 * 1024);
    for (label, size) in [
        ("80x24", TerminalSize::new(80, 24)),
        ("200x60", TerminalSize::new(200, 60)),
    ] {
        group.throughput(Throughput::Bytes(sgr_2m.len() as u64));
        let mut engine = TerminalEngine::new(size, 10_000);
        group.bench_with_input(
            BenchmarkId::new("heavy_sgr_truecolor", label),
            &sgr_2m,
            |b, payload| {
                b.iter(|| {
                    for chunk in payload.chunks(64 * 1024) {
                        engine.process_bytes(black_box(chunk));
                    }
                    black_box(engine.generation())
                });
            },
        );
    }

    for (label, size) in [
        ("80x24", TerminalSize::new(80, 24)),
        ("200x60", TerminalSize::new(200, 60)),
    ] {
        let frames = gen_tui_redraw_storm(size, 1_000);
        let total_bytes: u64 = frames.iter().map(|f| f.len() as u64).sum();
        group.throughput(Throughput::Bytes(total_bytes));
        let mut engine = TerminalEngine::new(size, 10_000);
        engine.process_bytes(b"\x1b[?1049h\x1b[?25l");
        group.bench_with_input(
            BenchmarkId::new("tui_redraw_storm", label),
            &frames,
            |b, all_frames| {
                b.iter(|| {
                    for frame in all_frames {
                        engine.process_bytes(black_box(frame));
                    }
                    black_box(engine.generation())
                });
            },
        );
    }

    let cjk_1m = gen_wide_cjk_emoji_combining(1024 * 1024);
    for (label, size) in [
        ("80x24", TerminalSize::new(80, 24)),
        ("200x60", TerminalSize::new(200, 60)),
    ] {
        group.throughput(Throughput::Bytes(cjk_1m.len() as u64));
        let mut engine = TerminalEngine::new(size, 10_000);
        group.bench_with_input(
            BenchmarkId::new("wide_cjk_emoji_combining", label),
            &cjk_1m,
            |b, payload| {
                b.iter(|| {
                    for chunk in payload.chunks(64 * 1024) {
                        engine.process_bytes(black_box(chunk));
                    }
                    black_box(engine.generation())
                });
            },
        );
    }

    group.finish();
}

// ---------------------------------------------------------------------------
// Suite B — Snapshot, Scrollback & Resize
// ---------------------------------------------------------------------------

fn bench_suite_b_snapshots(c: &mut Criterion) {
    let mut group = c.benchmark_group("snapshot");
    group.warm_up_time(Duration::from_millis(400));
    group.measurement_time(Duration::from_millis(1200));
    group.sample_size(25);

    for (name, size) in [
        ("1_row_dirty_80x24", TerminalSize::new(80, 24)),
        ("1_row_dirty_200x60", TerminalSize::new(200, 60)),
    ] {
        let mut engine = populate_engine_grid(size, 10_000, size.rows as usize + 120);
        black_box(engine.sync_snapshot());
        let row_updates: [Vec<u8>; 2] = [
            format!(
                "\x1b[{};1H\x1b[2Kuser@pawsh ~/repo $ cargo bench --tick A",
                size.rows
            )
            .into_bytes(),
            format!(
                "\x1b[{};1H\x1b[2Kuser@pawsh ~/repo $ cargo bench --tick B",
                size.rows
            )
            .into_bytes(),
        ];

        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for i in 0..iters {
                    engine.process_bytes(if (i & 1) == 0 {
                        &row_updates[0]
                    } else {
                        &row_updates[1]
                    });
                    let start = Instant::now();
                    let snap = black_box(engine.sync_snapshot());
                    total += start.elapsed();
                    drop(snap);
                }
                total
            });
        });
    }

    for (name, size) in [
        ("full_churn_80x24", TerminalSize::new(80, 24)),
        ("full_churn_200x60", TerminalSize::new(200, 60)),
    ] {
        let mut engine = populate_engine_grid(size, 10_000, size.rows as usize + 120);
        black_box(engine.sync_snapshot());
        let full_a = make_full_screen_payload(size, 1);
        let full_b = make_full_screen_payload(size, 2);

        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for i in 0..iters {
                    engine.process_bytes(if (i & 1) == 0 { &full_a } else { &full_b });
                    let start = Instant::now();
                    let snap = black_box(engine.sync_snapshot());
                    total += start.elapsed();
                    drop(snap);
                }
                total
            });
        });
    }

    {
        let size = TerminalSize::new(200, 60);
        let mut engine = populate_engine_grid(size, 10_000, 200);
        let snap = engine.sync_snapshot();
        group.bench_function("clone_for_render_200x60", |b| {
            b.iter(|| {
                let c1 = Arc::clone(black_box(&snap));
                let c2 = Arc::clone(black_box(&snap));
                let c3 = Arc::clone(black_box(&snap));
                let c4 = Arc::clone(black_box(&snap));
                black_box((c1, c2, c3, c4))
            });
        });
    }

    // Neovim-style alt-screen DECSTBM 1-line `j`/`k` scroll + statusline update snapshot cost.
    {
        let size = TerminalSize::new(160, 50);
        let mut engine = TerminalEngine::new(size, 1_000);
        let mut init = String::from("\x1b[?1049h\x1b[1;1HTABLINE: main.rs | canvas.rs | prep.rs");
        for r in 2..=48 {
            let _ = write!(
                init,
                "\x1b[{r};1H\x1b[38;2;140;180;240m{r:4}\x1b[0m │ fn process_row_{r:03}(ctx: &mut RenderCtx) -> usize {{ ctx.rows[{r}].len() }}"
            );
        }
        init.push_str("\x1b[49;1H\x1b[7m NORMAL  crates/pawsh-app/src/terminal_pane/canvas.rs  utf-8  48:1 \x1b[0m");
        init.push_str("\x1b[2;48r");
        engine.process_bytes(init.as_bytes());
        black_box(engine.sync_snapshot());

        let step_a = b"\x1b[48;1H\n\x1b[48;1H\x1b[2K\x1b[38;2;140;180;240m 101\x1b[0m | fn scrolled_line_a(x: usize) -> usize { x + 1 }\x1b[49;1H\x1b[2K\x1b[7m NORMAL  canvas.rs  101:1 \x1b[0m";
        let step_b = b"\x1b[48;1H\n\x1b[48;1H\x1b[2K\x1b[38;2;140;180;240m 102\x1b[0m | fn scrolled_line_b(x: usize) -> usize { x + 2 }\x1b[49;1H\x1b[2K\x1b[7m NORMAL  canvas.rs  102:1 \x1b[0m";

        group.bench_function("alt_screen_decstbm_jk_scroll_50x160", |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for i in 0..iters {
                    engine.process_bytes(if (i & 1) == 0 {
                        step_a.as_slice()
                    } else {
                        step_b.as_slice()
                    });
                    let start = Instant::now();
                    let snap = black_box(engine.sync_snapshot());
                    total += start.elapsed();
                    drop(snap);
                }
                total
            });
        });
    }

    group.finish();
}

fn bench_suite_b_scrollback(c: &mut Criterion) {
    let mut group = c.benchmark_group("scrollback");
    group.warm_up_time(Duration::from_millis(400));
    group.measurement_time(Duration::from_millis(1400));
    group.sample_size(20);

    let nav_size = TerminalSize::new(120, 40);
    let mut nav_engine = populate_engine_grid(nav_size, 100_000, 100_000);
    nav_engine.scroll_lines(50_000);
    black_box(nav_engine.sync_snapshot());

    for (label, step) in [("step_1", 1i32), ("step_5", 5), ("step_60", 60)] {
        let mut dir = 1i32;
        group.bench_function(BenchmarkId::new("navigate_100k", label), |b| {
            b.iter(|| {
                nav_engine.scroll_lines(step * dir);
                dir = -dir;
                black_box(nav_engine.sync_snapshot())
            });
        });
    }

    let search_engine = populate_engine_grid(nav_size, 50_000, 50_000);
    group.sample_size(15);
    group.measurement_time(Duration::from_millis(1800));

    group.bench_function(BenchmarkId::new("search_50k", "case_insensitive"), |b| {
        b.iter(|| {
            let hits = search_engine.search_text_with_options(black_box("error_marker_42"), false);
            black_box(hits.len())
        });
    });

    group.bench_function(BenchmarkId::new("search_50k", "case_sensitive"), |b| {
        b.iter(|| {
            let hits = search_engine.search_text_with_options(black_box("ERROR_MARKER_42"), true);
            black_box(hits.len())
        });
    });

    group.finish();
}

fn bench_suite_b_resize(c: &mut Criterion) {
    let mut group = c.benchmark_group("resize");
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_millis(2000));
    group.sample_size(10);

    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 10_000);
    let mut chunk = String::with_capacity(64 * 1024);
    for i in 0..10_000usize {
        let _ = write!(
            chunk,
            "[{i:05}] pawsh::resize_reflow_test: long wrapped diagnostic line with enough ASCII columns to wrap at 80 and unwrap at 200 (seq={i:08x})\r\n"
        );
        if chunk.len() >= 60 * 1024 {
            engine.process_bytes(chunk.as_bytes());
            chunk.clear();
        }
    }
    if !chunk.is_empty() {
        engine.process_bytes(chunk.as_bytes());
    }

    let dims = [
        TerminalSize::new(200, 60),
        TerminalSize::new(132, 43),
        TerminalSize::new(80, 24),
    ];

    group.bench_function("storm_10k_history", |b| {
        b.iter(|| {
            for step in 0..200 {
                engine.resize(black_box(dims[step % dims.len()]));
            }
            black_box(engine.generation())
        });
    });

    group.finish();
}

// ---------------------------------------------------------------------------
// Suite C — OSC 133 Semantic Command Blocks & Collapse/Expand Projection
// ---------------------------------------------------------------------------

fn gen_osc133_semantic_stream(block_count: usize) -> Vec<u8> {
    let mut out = String::with_capacity(block_count * 256);
    for i in 0..block_count {
        if i % 20 == 0 {
            let _ = write!(
                out,
                "\x1b]7;file://devbox/home/user/project_{:03}\x07",
                i / 20
            );
        }
        let exit_code = i32::from(i % 17 == 0);
        let _ = write!(
            out,
            "\x1b]133;A\x07user@pawsh:~/proj$ \x1b]133;B\x07cargo test --package mod_{i:04}\r\n\
             \x1b]133;C\x07running 4 tests for mod_{i:04}\r\n\
             test unit::alpha_{i:04} ... ok\r\n\
             test unit::beta_{i:04} ... ok\r\n\
             result: status={exit_code}\r\n\
             \x1b]133;D;{exit_code}\x07"
        );
    }
    out.into_bytes()
}

fn bench_suite_osc133(c: &mut Criterion) {
    let mut group = c.benchmark_group("osc133");
    group.warm_up_time(Duration::from_millis(400));
    group.measurement_time(Duration::from_millis(1400));
    group.sample_size(15);

    // 1. Plain ASCII flood overhead with active OSC 133/7 SIMD scanner + TermProxy.
    let ascii_4m = gen_plain_ascii_flood(4 * 1024 * 1024);
    group.throughput(Throughput::Bytes(ascii_4m.len() as u64));
    {
        let mut engine = TerminalEngine::new(TerminalSize::new(200, 60), 10_000);
        engine.process_bytes(&ascii_4m[..256 * 1024]);
        group.bench_with_input(
            BenchmarkId::new("plain_flood_overhead", "200x60"),
            &ascii_4m,
            |b, payload| {
                b.iter(|| {
                    for chunk in payload.chunks(64 * 1024) {
                        engine.process_bytes(black_box(chunk));
                    }
                    black_box(engine.generation())
                });
            },
        );
    }

    // 2. Semantic OSC 133 stream with 1,000 full A/B/C/D command blocks + OSC 7 CWD updates.
    let semantic_1000 = gen_osc133_semantic_stream(1_000);
    group.throughput(Throughput::Bytes(semantic_1000.len() as u64));
    group.bench_with_input(
        BenchmarkId::new("semantic_stream_1000_blocks", "80x24"),
        &semantic_1000,
        |b, payload| {
            b.iter(|| {
                let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 10_000);
                for chunk in payload.chunks(4096) {
                    engine.process_bytes(black_box(chunk));
                }
                black_box((engine.command_blocks().len(), engine.cwd().is_some()))
            });
        },
    );

    // 3. Collapse/expand toggle + projected snapshot synchronization on 200x60 viewport.
    group.sample_size(25);
    group.throughput(Throughput::Elements(2));
    {
        let mut engine = TerminalEngine::new(TerminalSize::new(200, 60), 10_000);
        let stream = gen_osc133_semantic_stream(40);
        engine.process_bytes(&stream);
        black_box(engine.sync_snapshot());
        let target_ids: Vec<_> = engine
            .command_blocks()
            .iter()
            .rev()
            .take(4)
            .map(|b| b.id)
            .collect();
        let toggle_id = target_ids[0];
        // Pre-collapse two older blocks so the viewport exercises multi-block projection.
        for &id in &target_ids[1..3] {
            engine.set_block_collapsed(id, true);
        }
        black_box(engine.sync_snapshot());

        group.bench_function(
            BenchmarkId::new("collapse_expand_snapshot", "200x60"),
            |b| {
                b.iter(|| {
                    engine.toggle_block_collapsed(black_box(toggle_id));
                    let collapsed_snap = black_box(engine.sync_snapshot());
                    engine.toggle_block_collapsed(black_box(toggle_id));
                    let expanded_snap = black_box(engine.sync_snapshot());
                    black_box((
                        collapsed_snap.visible_blocks.len(),
                        expanded_snap.visible_blocks.len(),
                    ))
                });
            },
        );
    }

    group.finish();
}

// ---------------------------------------------------------------------------
// Suite D — High-Performance Chunked Console Search & Strided Minimap
// ---------------------------------------------------------------------------

fn bench_suite_d_search_and_minimap(c: &mut Criterion) {
    let mut group = c.benchmark_group("search_index");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(1200));
    group.sample_size(15);

    let size = TerminalSize::new(120, 40);
    let cancel = AtomicU64::new(1);

    for (label, lines) in [("10k", 10_000usize), ("50k", 50_000), ("100k", 100_000)] {
        let engine = populate_engine_grid(size, lines, lines);

        // Cold page extraction from TerminalEngine into SearchIndex.
        group.bench_function(BenchmarkId::new("cold_extract", label), |b| {
            b.iter(|| {
                let mut index = SearchIndex::new();
                index.sync_from_engine(black_box(&engine));
                black_box(index.page_count())
            });
        });

        // Warm re-queries (zero engine lock, zero grid extraction).
        let mut warm = SearchIndex::new();
        warm.sync_from_engine(&engine);

        let q_cs = SearchQuery {
            pattern: "ERROR_MARKER_42".to_string(),
            case_sensitive: true,
            whole_word: false,
            use_regex: false,
        };
        let q_ci = SearchQuery {
            pattern: "error_marker_42".to_string(),
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
        };
        let q_ww = SearchQuery {
            pattern: "ERROR_MARKER_42_TIMEOUT".to_string(),
            case_sensitive: false,
            whole_word: true,
            use_regex: false,
        };
        let q_re = SearchQuery {
            pattern: r"ERROR_MARKER_\d+_TIMEOUT".to_string(),
            case_sensitive: false,
            whole_word: false,
            use_regex: true,
        };

        group.bench_function(BenchmarkId::new("warm_literal_cs", label), |b| {
            b.iter(|| {
                let snap = warm
                    .execute_query(black_box(&q_cs), &cancel, 1)
                    .expect("warm search query should complete");
                black_box(snap.matches.len())
            });
        });

        group.bench_function(BenchmarkId::new("warm_literal_ci", label), |b| {
            b.iter(|| {
                let snap = warm
                    .execute_query(black_box(&q_ci), &cancel, 1)
                    .expect("warm search query should complete");
                black_box(snap.matches.len())
            });
        });

        group.bench_function(BenchmarkId::new("warm_whole_word", label), |b| {
            b.iter(|| {
                let snap = warm
                    .execute_query(black_box(&q_ww), &cancel, 1)
                    .expect("warm search query should complete");
                black_box(snap.matches.len())
            });
        });

        group.bench_function(BenchmarkId::new("warm_regex", label), |b| {
            b.iter(|| {
                let snap = warm
                    .execute_query(black_box(&q_re), &cancel, 1)
                    .expect("warm search query should complete");
                black_box(snap.matches.len())
            });
        });

        // Prefix-narrowing fast path ("ERROR_MARKER" -> "ERROR_MARKER_42_TIMEOUT").
        let q_prefix = SearchQuery {
            pattern: "ERROR_MARKER".to_string(),
            case_sensitive: true,
            whole_word: false,
            use_regex: false,
        };
        let q_narrow = SearchQuery {
            pattern: "ERROR_MARKER_42_TIMEOUT".to_string(),
            case_sensitive: true,
            whole_word: false,
            use_regex: false,
        };
        group.bench_function(BenchmarkId::new("warm_prefix_narrow", label), |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    let _ = warm.execute_query(&q_prefix, &cancel, 1);
                    let start = Instant::now();
                    let snap = warm
                        .execute_query(black_box(&q_narrow), &cancel, 1)
                        .expect("warm search query should complete");
                    total += start.elapsed();
                    black_box(snap.matches.len());
                }
                total
            });
        });
    }

    // Incremental tail refresh after appending 16 lines to a 100k-line scrollback buffer.
    {
        let mut inc_engine = populate_engine_grid(size, 120_000, 100_000);
        let mut inc_index = SearchIndex::new();
        inc_index.sync_from_engine(&inc_engine);
        let tail_chunk =
            b"[append] INFO session::tail: incremental line update checksum=deadbeef\r\n"
                .repeat(16);
        group.bench_function("incremental_tail_100k", |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    inc_engine.process_bytes(&tail_chunk);
                    let start = Instant::now();
                    inc_index.sync_from_engine(black_box(&inc_engine));
                    total += start.elapsed();
                    black_box(inc_index.last_sync_reused_pages());
                }
                total
            });
        });
    }

    group.finish();

    let mut mm_group = c.benchmark_group("minimap");
    mm_group.warm_up_time(Duration::from_millis(300));
    mm_group.measurement_time(Duration::from_millis(1000));
    mm_group.sample_size(25);

    let engine_100k = populate_engine_grid(size, 100_000, 100_000);
    mm_group.bench_function("sample_100k_512_buckets", |b| {
        b.iter(|| {
            let snap = engine_100k.compute_minimap(black_box(512));
            black_box(snap.buckets.len())
        });
    });

    let mut engine_cached = populate_engine_grid(size, 100_000, 100_000);
    black_box(engine_cached.sample_minimap(512));
    mm_group.bench_function("sample_100k_cached_hit", |b| {
        b.iter(|| {
            let snap = engine_cached.sample_minimap(black_box(512));
            black_box(snap.buckets.len())
        });
    });

    // Incremental 1-line append cache miss cost on a 100k-line scrollback buffer.
    let mut engine_dirty = populate_engine_grid(size, 100_000, 100_000);
    black_box(engine_dirty.sample_minimap(512));
    let one_line = b"[dirty] INFO pawsh::minimap incremental line append\r\n";
    mm_group.bench_function("sample_100k_dirty_1_line", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                engine_dirty.process_bytes(one_line);
                let start = Instant::now();
                let snap = black_box(engine_dirty.sample_minimap(512));
                total += start.elapsed();
                drop(snap);
            }
            total
        });
    });

    // Contended `Mutex<TerminalEngine>` read (current `SessionWorkerHandle::sample_minimap` path)
    // vs lock-free `ArcSwap<MinimapSnapshot>` read under an active background VTE stream.
    {
        let stream_payload = gen_plain_ascii_flood(128 * 1024);
        let shared_engine = Arc::new(Mutex::new(populate_engine_grid(size, 100_000, 100_000)));
        {
            let mut guard = shared_engine.lock();
            black_box(guard.sample_minimap(512));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let bg_engine = Arc::clone(&shared_engine);
        let bg_stop = Arc::clone(&stop);
        let bg_payload = stream_payload.clone();
        let producer = std::thread::spawn(move || {
            let mut offset = 0usize;
            while !bg_stop.load(Ordering::Relaxed) {
                let end = (offset + 4096).min(bg_payload.len());
                {
                    let mut guard = bg_engine.lock();
                    guard.process_bytes(&bg_payload[offset..end]);
                }
                offset = if end >= bg_payload.len() { 0 } else { end };
                std::thread::yield_now();
            }
        });

        mm_group.bench_function("mutex_contended_read_100k", |b| {
            b.iter(|| {
                let snap = shared_engine.lock().sample_minimap(black_box(512));
                black_box(snap.buckets.len())
            });
        });

        stop.store(true, Ordering::Relaxed);
        let _ = producer.join();

        let initial_mm = shared_engine.lock().sample_minimap(512);
        let published = Arc::new(ArcSwap::from(initial_mm));
        let stop_lf = Arc::new(AtomicBool::new(false));
        let bg_pub = Arc::clone(&published);
        let bg_stop_lf = Arc::clone(&stop_lf);
        let bg_engine_lf = Arc::clone(&shared_engine);
        let producer_lf = std::thread::spawn(move || {
            let mut offset = 0usize;
            while !bg_stop_lf.load(Ordering::Relaxed) {
                let end = (offset + 4096).min(stream_payload.len());
                let snap = {
                    let mut guard = bg_engine_lf.lock();
                    guard.process_bytes(&stream_payload[offset..end]);
                    guard.sample_minimap(512)
                };
                bg_pub.store(snap);
                offset = if end >= stream_payload.len() { 0 } else { end };
                std::thread::yield_now();
            }
        });

        mm_group.bench_function("arcswap_lockfree_read_100k", |b| {
            b.iter(|| {
                let snap = published.load();
                black_box(snap.buckets.len())
            });
        });

        stop_lf.store(true, Ordering::Relaxed);
        let _ = producer_lf.join();
    }

    // Search match 2px Y-bucket deduplication scan (mirrors `MinimapElement::paint` uncached loop).
    for (label, count) in [("1k", 1_000usize), ("50k", 50_000), ("100k", 100_000)] {
        let matches: Vec<SearchMatch> = (0..count)
            .map(|i| SearchMatch::single_line(i as u64, 0, 12))
            .collect();
        let search_snap = SearchMatchSnapshot {
            query: SearchQuery::default(),
            matches: Arc::from(matches),
            active_index: Some(0),
            capped: false,
            generation: 1,
            error: None,
        };
        let total_lines = count.max(1) as f32;
        let track_h = 720.0_f32;
        let mut out_buckets: Vec<f32> = Vec::with_capacity(512);

        mm_group.bench_with_input(
            BenchmarkId::new("search_tick_bucketing", label),
            &search_snap,
            |b, snap| {
                b.iter(|| {
                    out_buckets.clear();
                    let mut last_bucket_y: i32 = i32::MIN;
                    for m in snap.matches.iter() {
                        let frac = (m.abs_line as f32 / total_lines).clamp(0.0, 1.0);
                        let y = frac * (track_h - 2.0);
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "y is a finite viewport coordinate in [0.0, 720.0]"
                        )]
                        let y_bucket = (y * 0.5).floor() as i32;
                        if y_bucket == last_bucket_y {
                            continue;
                        }
                        last_bucket_y = y_bucket;
                        out_buckets.push(y);
                    }
                    black_box(out_buckets.len())
                });
            },
        );
    }

    mm_group.finish();
}

fn main() {
    let is_list = std::env::args().any(|arg| arg == "--list");
    if !is_list {
        print_snapshot_alloc_report();
    }

    let mut criterion = Criterion::default().configure_from_args();
    bench_suite_a_vte(&mut criterion);
    bench_suite_b_snapshots(&mut criterion);
    bench_suite_b_scrollback(&mut criterion);
    bench_suite_b_resize(&mut criterion);
    bench_suite_osc133(&mut criterion);
    bench_suite_d_search_and_minimap(&mut criterion);
    criterion.final_summary();
}
