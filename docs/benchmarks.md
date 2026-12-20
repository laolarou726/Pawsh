# Pawsh Performance Benchmarks & Stress Test Report (Before vs. After)

> **Validation Protocol:** Identical Criterion benchmark IDs (`--baseline before`) and deterministic release stress tests captured immediately **BEFORE** the SOTA refactoring & optimization pass (Wave 2.0) and **AFTER** full 5-layer universal plugin integration (Wave 2C).  
> **Host Hardware:** Apple M3 Pro (`12` CPU cores, `36 GB` unified memory), macOS `27.3` (Build `26C62`)  
> **Rust Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1 (3acc79c0c 2026-11-05)` (Edition `2024`)  
> **Benchmark Harness:** `criterion 0.5.1` + gated zero-distortion `TrackingAlloc` (`#[global_allocator]`)

---

## Executive Highlights

The optimization architecture eliminates all four P0 bottlenecks—monolithic root-entity re-renders, full-grid snapshot copies & per-frame clones, stateless CoreText row re-shaping, and UI-thread VTE parsing over unbounded channels—while simultaneously decoupling all 7 non-core features into a zero-overhead universal plugin platform:

| Workload / Metric | Before (Wave 2.0) | After (Wave 2C) | Improvement |
| :--- | :---: | :---: | :---: |
| **4-Pane Snapshot Clone (`200×60`)** | `153.70 µs` (`1.92 MB`) | **`15.81 ns` (`0 B`)** | **9,719× faster · 0 B alloc** |
| **Idle Cursor Blink Prep (`200×60`)** | `169.22 µs` (`318` allocs, `59` shapes) | **`254.5 ns` (`0` allocs, `0` shapes)** | **665× faster · 0 allocs** |
| **Idle Cursor Blink Prep (`4× 100×30`)** | `260.08 µs` (`1,026` allocs, `116` shapes) | **`541.1 ns` (`0` allocs, `0` shapes)** | **481× faster · 0 allocs** |
| **120Hz Contended UI Snapshot (`p99`)** | `707.4 µs` (max `1,644 µs`) | **`1.08 µs` (max `2.12 µs`)** | **655× lower tail latency** |
| **60Hz Contended Input Encode (`p99`)** | `960.0 µs` (max `1,092 µs`) | **`6.50 µs` (max `7.29 µs`)** | **148× lower tail latency** |
| **1-Row Dirty Canvas Prep (`200×60`)** | `169.67 µs` (`577 KB`, `60` shapes) | **`1.28 µs` (`2.1 KB`, `0` shapes)** | **132× faster · 270× less RAM** |
| **1-Line Scroll Canvas Prep (`200×60`)** | `170.06 µs` (`578 KB`, `60` shapes) | **`2.37 µs` (`2.1 KB`, `0` shapes)** | **71.7× faster · 59/60 LRU hits** |
| **1-Row Dirty Engine Snapshot (`200×60`)** | `52.99 µs` (`480 KB`) | **`1.16 µs` (`3.9 KB`)** | **45.5× faster · 122× less RAM** |
| **100k Scrollback Step-1 + Snapshot** | `24.70 µs` | **`0.75 µs`** | **33.1× faster** |
| **Real 31.3 MiB PTY Flood Throughput** | `4.21 MiB/s` (`7.43 s`) | **`47.92 MiB/s` (`0.65 s`)** | **11.4× faster E2E** |
| **Real 31.3 MiB PTY Flood Peak Queue** | `29.76 MiB` (`229,891` chunks) | **`0.15 MiB` (`64` chunks)** | **198× lower peak RAM** |
| **Real 31.3 MiB PTY Flood UI Wakeups** | `1,890` (2× over 120Hz budget) | **`59` (`<= 96` 120Hz budget)** | **32.0× fewer UI wakeups** |
| **Dense CJK/Emoji/Icons (`200×60`)** | `429.44 µs` (`7,880` allocs, `3,300` shapes) | **`85.10 µs` (`93` allocs, `967` shapes)** | **5.05× faster · 84.7× fewer allocs** |
| **50k-Line Scrollback Search (CI)** | `27.15 ms` | **`5.54 ms`** | **4.90× faster (SIMD `memchr`)** |

---

## Suite A — VTE / Engine Throughput (`pawsh-term/benches/engine_bench.rs`)

Measures raw `vte` + `alacritty_terminal` parsing throughput (`Throughput::Bytes`, `10,000`-line scrollback ring buffer pre-warmed). Match-before-lock `EngineEventProxy` eliminates inner event mutex overhead on ignored VT events while preserving full `150–200 MiB/s` single-core parser throughput.

| Benchmark ID | Payload / Chunking | Before (Median) | After (Median) | Criterion Delta |
| :--- | :--- | :---: | :---: | :---: |
| `vte/plain_ascii_flood/80x24_64k` | 4 MiB ASCII logs, 64 KiB | `21.00 ms` (`190.45 MiB/s`) | **`20.13 ms` (`198.70 MiB/s`)** | **`+3.0%` faster** (`p<0.05`) |
| `vte/plain_ascii_flood/200x60_64k` | 4 MiB ASCII logs, 64 KiB | `25.57 ms` (`156.44 MiB/s`) | `25.78 ms` (`155.18 MiB/s`) | `-1.1%` (within noise, `p=0.35`) |
| `vte/plain_ascii_flood/200x60_4k` | 4 MiB ASCII logs, 4 KiB | `26.99 ms` (`148.23 MiB/s`) | **`26.43 ms` (`151.37 MiB/s`)** | `+1.6%` (within noise, `p=0.48`) |
| `vte/heavy_sgr_truecolor/80x24` | 2 MiB 24-bit RGB + 256 SGR | `10.90 ms` (`183.58 MiB/s`) | **`10.51 ms` (`190.35 MiB/s`)** | `+1.3%` (within noise, `p=0.39`) |
| `vte/heavy_sgr_truecolor/200x60` | 2 MiB 24-bit RGB + 256 SGR | `12.48 ms` (`160.26 MiB/s`) | `12.55 ms` (`159.36 MiB/s`) | `-1.1%` (within noise, `p=0.20`) |
| `vte/tui_redraw_storm/80x24` | 1,000 alt-screen frames | `2.62 ms` (`191.97 MiB/s`) | `2.72 ms` (`185.24 MiB/s`) | `-3.2%` *(1-bit damage tracking)* |
| `vte/tui_redraw_storm/200x60` | 1,000 alt-screen frames | `5.17 ms` (`157.96 MiB/s`) | `5.34 ms` (`152.84 MiB/s`) | `-3.0%` *(1-bit damage tracking)* |
| `vte/wide_cjk_emoji_combining/80x24` | 1 MiB CJK + ZWJ + PUA | `5.62 ms` (`177.82 MiB/s`) | `5.81 ms` (`172.02 MiB/s`) | `-4.1%` |
| `vte/wide_cjk_emoji_combining/200x60` | 1 MiB CJK + ZWJ + PUA | `6.61 ms` (`151.36 MiB/s`) | `6.80 ms` (`147.04 MiB/s`) | `-1.4%` (within noise, `p=0.12`) |

---

## Suite B — Snapshots, Damage Tracking, Scrollback & Resize (`pawsh-term/benches/engine_bench.rs`)

### Timing & Exact Heap Allocations (`TrackingAlloc`)

| Benchmark ID | Before Time | After Time | Speedup / Delta | Before Bytes (`allocs`) | After Bytes (`allocs`) | Memory Change |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `snapshot/1_row_dirty_80x24` | `8.77 µs` | **`556.5 ns`** | **15.8× faster (`-93.7%`)** | `76,800 B` (`1`) | **`1,720 B` (`4`)** | **44.7× less (`-97.8%`)** |
| `snapshot/1_row_dirty_200x60` | `52.99 µs` | **`1.165 µs`** | **45.5× faster (`-97.8%`)** | `480,000 B` (`1`) | **`3,928 B` (`4`)** | **122.2× less (`-99.2%`)** |
| `snapshot/full_churn_80x24` | `8.61 µs` | `12.93 µs` | `+50.2%` *(1)* | `76,800 B` (`1`) | **`32,816 B` (`50`)** | **2.34× less (`-57.3%`)** |
| `snapshot/full_churn_200x60` | `53.20 µs` | `79.88 µs` | `+46.7%` *(1)* | `480,000 B` (`1`) | **`196,976 B` (`122`)** | **2.44× less (`-59.0%`)** |
| `snapshot/clone_for_render_200x60` | `153.70 µs` | **`15.81 ns`** | **9,719× faster (`-99.99%`)** | `1,920,000 B` (`4`) | **`0 B` (`0`)** | **100% eliminated** |
| `scrollback/navigate_100k/step_1` | `24.70 µs` | **`746.5 ns`** | **33.1× faster (`-97.0%`)** | — | — | `39/40` `Arc<TerminalRow>` reused |
| `scrollback/navigate_100k/step_5` | `24.53 µs` | **`3.240 µs`** | **7.6× faster (`-86.9%`)** | — | — | `35/40` `Arc<TerminalRow>` reused |
| `scrollback/navigate_100k/step_60` | `24.78 µs` | `30.32 µs` | `+22.6%` *(1)* | — | — | Full 40-row jump w/ `content_hash` |
| `scrollback/search_50k/case_insensitive` | `27.15 ms` | **`5.54 ms`** | **4.90× faster (`-79.6%`)** | — | — | SIMD `memchr::memmem` ASCII path |
| `scrollback/search_50k/case_sensitive` | `8.42 ms` | **`5.39 ms`** | **1.56× faster (`-35.9%`)** | — | — | SIMD `memchr::memmem` ASCII path |
| `resize/storm_10k_history` | `1.095 s` | `1.091 s` | `-0.4%` (`p=0.67`) | — | — | Bounded by `alacritty_terminal` reflow |

> *(1) Architectural Trade-off:* On a 100% full-screen redraw (`full_churn` or `step_60` > viewport height), `sync_snapshot()` runs off the UI thread and invests ~`26 µs` extra per 12,000-cell screen to wrap rows in `Arc<TerminalRow>`, compute `RowFlags` (`ASCII_ONLY`, `HAS_WIDE_OR_ICON`, `HAS_EXPLICIT_BG`, `HAS_DECORATIONS`), and compute position-independent `FxHasher` `content_hash`es while cutting cell storage by **59%** (`40B -> 16B Copy CompactCell`). That off-thread work directly unlocks the **45×–9,719×** UI-thread speedups in partial updates, rendering clones, Tier 1 zero-shaping ASCII frames, and scroll-shift LRU cache hits below.

---

## Suite C — Headless Canvas Render Prep & Allocation Counts (`pawsh-app/benches/render_prep_bench.rs`)

Measures CPU render-preparation time, exact per-frame heap allocations (`TrackingAlloc`), background quads, and GPUI `window.text_system().shape_line(...)` CoreText/HarfBuzz call counts across all 7 workloads × 3 layouts (**21/21 benchmarks improved, `p < 0.05`**).

### C.1 `80×24` (Single Pane)

| Benchmark ID | Before Time | After Time | Speedup | Before Allocs (`Bytes`) | After Allocs (`Bytes`) | Shape Calls (`Before -> After`) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `canvas_prep/idle_cursor_blink/80x24` | `36.13 µs` | **`124.5 ns`** | **290×** (`-99.65%`) | `246` (`117.1 KB`) | **`0` (`0 B`)** | `23 ->` **`0`** (`24/24` hit) |
| `canvas_prep/1_row_dirty_ascii/80x24` | `36.33 µs` | **`769.6 ns`** | **47.2×** (`-97.88%`) | `248` (`118.3 KB`) | **`3` (`1.6 KB`)** | `24 ->` **`0`** (`23/24` hit) |
| `canvas_prep/full_churn_ascii/80x24` | `43.56 µs` | **`14.24 µs`** | **3.06×** (`-67.56%`) | `248` (`118.9 KB`) | **`72` (`39.3 KB`)** | `24 ->` **`0`** *(Tier 1 ASCII)* |
| `canvas_prep/heavy_truecolor_bg/80x24` | `105.50 µs` | **`53.27 µs`** | **1.98×** (`-49.51%`) | `347` (`289.8 KB`) | **`120` (`84.7 KB`)** | `24 ->` **`0`** *(Tier 1 + LUT)* |
| `canvas_prep/dense_cjk_emoji_icons/80x24` | `101.62 µs` | **`26.36 µs`** | **3.86×** (`-74.07%`) | `2,332` (`413.0 KB`) | **`72` (`13.8 KB`)** | `913 ->` **`307`** (`3.0×` fewer) |
| `canvas_prep/scroll_shift_1_line/80x24` | `36.68 µs` | **`1.109 µs`** | **33.1×** (`-96.97%`) | `248` (`118.3 KB`) | **`3` (`1.6 KB`)** | `24 ->` **`0`** (`23/24` LRU hit) |
| `canvas_prep/selection_drag_15_rows/80x24` | `35.06 µs` | **`175.7 ns`** | **200×** (`-99.50%`) | `261` (`119.0 KB`) | **`4` (`1.7 KB`)** | `23 ->` **`0`** (`23/24` hit) |

### C.2 `200×60` (Single Large Pane)

| Benchmark ID | Before Time | After Time | Speedup | Before Allocs (`Bytes`) | After Allocs (`Bytes`) | Shape Calls (`Before -> After`) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `canvas_prep/idle_cursor_blink/200x60` | `169.22 µs` | **`254.5 ns`** | **665×** (`-99.85%`) | `318` (`576.3 KB`) | **`0` (`0 B`)** | `59 ->` **`0`** (`60/60` hit) |
| `canvas_prep/1_row_dirty_ascii/200x60` | `169.67 µs` | **`1.283 µs`** | **132×** (`-99.26%`) | `320` (`577.5 KB`) | **`3` (`2.1 KB`)** | `60 ->` **`0`** (`59/60` hit) |
| `canvas_prep/full_churn_ascii/200x60` | `152.63 µs` | **`61.26 µs`** | **2.49×** (`-60.42%`) | `320` (`576.1 KB`) | **`180` (`128.2 KB`)** | `60 ->` **`0`** *(Tier 1 ASCII)* |
| `canvas_prep/heavy_truecolor_bg/200x60` | `663.84 µs` | **`359.64 µs`** | **1.85×** (`-46.03%`) | `684` (`1,616.3 KB`) | **`300` (`515.5 KB`)** | `60 ->` **`0`** *(Tier 1 + LUT)* |
| `canvas_prep/dense_cjk_emoji_icons/200x60` | `429.44 µs` | **`85.10 µs`** | **5.05×** (`-80.34%`) | `7,880` (`1,495.6 KB`) | **`93` (`38.6 KB`)** | `3,300 ->` **`967`** (`3.4×` fewer) |
| `canvas_prep/scroll_shift_1_line/200x60` | `170.06 µs` | **`2.372 µs`** | **71.7×** (`-98.59%`) | `320` (`577.5 KB`) | **`3` (`2.1 KB`)** | `60 ->` **`0`** (`59/60` LRU hit) |
| `canvas_prep/selection_drag_15_rows/200x60` | `165.90 µs` | **`345.9 ns`** | **480×** (`-99.79%`) | `333` (`578.2 KB`) | **`4` (`2.2 KB`)** | `59 ->` **`0`** (`59/60` hit) |

### C.3 `4× 100×30` (4-Pane Split Layout)

| Benchmark ID | Before Time | After Time | Speedup | Before Allocs (`Bytes`) | After Allocs (`Bytes`) | Shape Calls (`Before -> After`) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `canvas_prep/idle_cursor_blink/4x_100x30` | `260.08 µs` | **`541.1 ns`** | **481×** (`-99.79%`) | `1,026` (`682.0 KB`) | **`0` (`0 B`)** | `116 ->` **`0`** (`120/120` hit) |
| `canvas_prep/1_row_dirty_ascii/4x_100x30` | `262.98 µs` | **`3.766 µs`** | **69.8×** (`-98.58%`) | `1,034` (`686.8 KB`) | **`12` (`8.1 KB`)** | `120 ->` **`0`** (`116/120` hit) |
| `canvas_prep/full_churn_ascii/4x_100x30` | `227.79 µs` | **`90.09 µs`** | **2.53×** (`-60.85%`) | `1,034` (`684.1 KB`) | **`360` (`241.9 KB`)** | `120 ->` **`0`** *(Tier 1 ASCII)* |
| `canvas_prep/heavy_truecolor_bg/4x_100x30` | `613.23 µs` | **`346.43 µs`** | **1.77×** (`-44.05%`) | `1,526` (`1,540.3 KB`) | **`600` (`525.1 KB`)** | `120 ->` **`0`** *(Tier 1 + LUT)* |
| `canvas_prep/dense_cjk_emoji_icons/4x_100x30` | `582.73 µs` | **`164.53 µs`** | **3.54×** (`-71.68%`) | `13,746` (`2,330.9 KB`) | **`360` (`83.1 KB`)** | `5,708 ->` **`1,920`** (`3.0×` fewer) |
| `canvas_prep/scroll_shift_1_line/4x_100x30` | `264.59 µs` | **`6.862 µs`** | **38.6×** (`-97.45%`) | `1,034` (`687.0 KB`) | **`12` (`8.1 KB`)** | `120 ->` **`0`** (`116/120` LRU hit) |
| `canvas_prep/selection_drag_15_rows/4x_100x30` | `254.61 µs` | **`791.8 ns`** | **322×** (`-99.69%`) | `1,086` (`689.7 KB`) | **`16` (`8.1 KB`)** | `116 ->` **`0`** (`116/120` hit) |

> *Note on Live GPU Impact:* On macOS CoreText / HarfBuzz, eliminating `60–120` `shape_line` calls on every ASCII frame (via Tier 1 direct `paint_glyph` + pre-shaped `[4][95]` ASCII atlas) and cutting `dense_cjk_emoji_icons` shaping calls by `3×–3.4×` (with contiguous CJK batching + 1,024-entry `grapheme_lru` for Nerd Font PUA icons and ZWJ emoji) removes an additional **~1–8 ms/frame** of OS text-shaping time on top of the pure-Rust prep speedups measured above.

---

## Suite D — Concurrency Contention & End-to-End PTY Stress Tests (`pawsh-term/tests/stress_tests.rs`, Release)

Executed with strict post-optimization assertions enabled (`4/4` passed in `4.54 s`):

| Stress Test | Before (Wave 2.0) | After (Wave 2C — `SessionWorkerHandle`) | Improvement & Target Gate |
| :--- | :--- | :--- | :--- |
| **`contention_writer_vs_120hz_reader_and_input`** | Throughput: `157.98 MiB/s` (`475.6 MiB` / `3.01 s`)<br/>**120Hz snapshot:** `p50=306.4 µs`, `p95=521.2 µs`, **`p99=707.4 µs`**, `max=1,644.1 µs`<br/>**60Hz input encode:** `p50=223.5 µs`, `p95=488.5 µs`, **`p99=960.0 µs`**, `max=1,092.3 µs` | Throughput: **`151.68 MiB/s`** (`455.5 MiB` / `3.00 s`)<br/>**120Hz snapshot (`ArcSwap`):** `p50=0.33 µs`, `p95=0.67 µs`, **`p99=1.08 µs`**, `max=2.12 µs`<br/>**60Hz input (lock-free):** `p50=1.21 µs`, `p95=3.75 µs`, **`p99=6.50 µs`**, `max=7.29 µs`<br/>**15Hz `with_engine` (32 KiB yield):** `p50=91.5 µs`, **`p99=211.5 µs`** | **655×** lower snapshot `p99` (`1.08 µs < 200 µs` PASS)<br/>**148×** lower input `p99` (`6.50 µs < 1,000 µs` PASS)<br/>`151.68 MiB/s > 80 MiB/s` PASS |
| **`e2e_pty_flood_bounded_memory_and_pacing`** (`31.28 MiB` real PTY flood) | Elapsed: `7,431.9 ms` (**`4.21 MiB/s`**)<br/>**Peak queued:** **`29.76 MiB`** (`229,891` chunks)<br/>**UI wakeups:** **`1,890`** *(2× over 120Hz budget `≤ 944`)*<br/>`exit_code=Some(0)`, `marker_hits=1` | Elapsed: **`652.7 ms`** (**`47.92 MiB/s`**)<br/>**Peak queued:** **`0.15 MiB`** (`153,750 B`, `64` chunks max)<br/>**UI wakeups:** **`59`** (`59` frames painted; 120Hz budget `≤ 96`)<br/>`exit_code=Some(0)`, `marker_hits=1` | **11.4×** faster E2E throughput<br/>**198×** lower peak RAM (`0.15 MiB ≤ 5 MiB` PASS)<br/>**32.0×** fewer UI wakeups (`59 ≤ 96` PASS) |
| **`e2e_4pane_concurrent_pty_flood_responsiveness`** | `0.40 MiB` flood parsed across 3 panes (single-threaded pump); 15 pings<br/>Interactive RTT: `p50=0.32 ms`, `p95=1.04 ms`, `max=1.11 ms` | **`4.09 MiB`** flood parsed concurrently across 3 independent background workers (`10.2×` more active flood); 15 pings<br/>Interactive RTT: **`p50=2.03 ms`, `p95=2.47 ms`, `max=2.57 ms`** | **`2.47 ms < 50 ms`** strict gate PASS (`20×` headroom under 3-pane flood) |
| **`e2e_resize_storm_under_active_pty_output`** | `100` resizes in `552.2 ms` (`0.18 MiB` parsed); per-resize `p50=1.24 ms`, `p99=3.69 ms` | `100` resizes in `699.1 ms` while parsing **`17.64 MiB`** (`98×` more live output); per-resize `p50=2.60 ms`, `p99=6.54 ms`; 0 panics, 0 deadlocks, clean child reap | Deadlock-free PTY teardown + grid invariants verified PASS |

---

## Reproducing Benchmarks & Live GPU Frame Telemetry

### 1. Re-running Criterion Benchmarks & Stress Tests
```bash
# Run VTE, Snapshot, Scrollback, and Resize benchmarks (Suites A & B)
cargo bench -p pawsh-term --bench engine_bench

# Compare against a previously saved baseline (e.g. `before`)
cargo bench -p pawsh-term --bench engine_bench -- --baseline before

# Run Headless Render-Prep & TrackingAlloc benchmarks (Suite C)
cargo bench -p pawsh-app --bench render_prep_bench
cargo bench -p pawsh-app --bench render_prep_bench -- --baseline before

# Run Release Concurrency & E2E PTY Flood Stress Tests (Suite D)
cargo test --release -p pawsh-term --test stress_tests -- --nocapture --test-threads=1
```

### 2. Live Metal / DirectX / Vulkan Frame-Time Telemetry (`PAWSH_PERF_LOG=1`)
Pawsh includes opt-in, zero-overhead frame telemetry inside `TerminalCanvas` (gated behind a single `OnceLock<bool>` check when unset). To inspect live `prepaint` and `paint` timings, cache hit rate, Tier 1 ASCII fast-path coverage, and quad counts while running Pawsh interactively:

```bash
PAWSH_PERF_LOG=1 cargo run --release -p pawsh-app --bin pawsh
```

When enabled, Pawsh logs rolling frame metrics (`prepaint_us`, `paint_us`, row cache hits, Tier 1 vs. Tier 2 shaping counts, and background quads) to stderr without affecting normal builds when the environment variable is unset.
