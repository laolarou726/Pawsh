//! Headless terminal canvas render-preparation benchmarks (`canvas_prep`) exercising
//! Pawsh's real two-tier `TerminalCanvasCache` pipeline (Tier 1 ASCII direct glyph path,
//! Tier 2 CJK/emoji/icon batched + `grapheme_lru` path, per-row generation slot cache,
//! and scroll-resilient content-hash LRU) across 7 workloads × 3 layouts (21 exact IDs
//! matching the Wave 2.0 `before` baseline).

#![allow(
    clippy::print_stderr,
    reason = "benchmark harness prints diagnostic summary to stderr"
)]

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use pawsh_app::terminal_pane::graphics::rgba_to_render_image;
use pawsh_app::terminal_pane::prep::bench_prep::HeadlessPanePrep;
use pawsh_app::terminal_pane::prep::{FramePrepStats, is_pua_or_icon_glyph};
use pawsh_app::terminal_pane::vector_glyphs::{
    VectorPrimitive, build_vector_glyph_primitives, horizontal_coalesce_strips,
};
use pawsh_components::acrylic::{AcrylicBlurScratch, fill_rgb_rect, fill_rgb_vertical_gradient};
use pawsh_core::{
    BackdropMode, CellFlags, ColorSpec, CompactCell, CursorState, HighlightSpan, HighlightStyle,
    PackedColor, RgbColor, RowFlags, RowHighlighter, SelectionPoint, SurfaceStyle,
    TerminalModeFlags, TerminalRow, TerminalSelection, TerminalSize, TerminalSnapshot,
    ThemePalette, resolve_xterm_256,
};
use pawsh_ui::ResolvedTheme;
use rustc_hash::FxHasher;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hash::{Hash, Hasher};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct TrackingAlloc;

static TRACKING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: TrackingAlloc = TrackingAlloc;

// SAFETY: `TrackingAlloc` forwards every call straight to `std::alloc::System` without
// modifying layout, alignment, or pointer provenance, upholding `GlobalAlloc`'s contract.
unsafe impl GlobalAlloc for TrackingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: Caller upholds `GlobalAlloc::alloc` preconditions for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller upholds `GlobalAlloc::dealloc` preconditions (`ptr` came from `System.alloc` with `layout`).
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        // SAFETY: Caller upholds `GlobalAlloc::realloc` preconditions for `(ptr, layout, new_size)`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[inline]
fn usize_to_u16_sat(v: usize) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

#[inline]
fn usize_to_low_u8(v: usize) -> u8 {
    v.to_le_bytes()[0]
}

#[inline]
fn u64_to_usize_sat(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    TRACKING.store(true, Ordering::SeqCst);
    let out = f();
    TRACKING.store(false, Ordering::SeqCst);
    let count = ALLOC_COUNT.load(Ordering::SeqCst);
    let bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    (out, count, bytes)
}

#[derive(Clone, Copy)]
struct PaneLayout {
    label: &'static str,
    panes: usize,
    cols: usize,
    rows: usize,
}

const LAYOUTS: [PaneLayout; 3] = [
    PaneLayout {
        label: "80x24",
        panes: 1,
        cols: 80,
        rows: 24,
    },
    PaneLayout {
        label: "200x60",
        panes: 1,
        cols: 200,
        rows: 60,
    },
    PaneLayout {
        label: "4x_100x30",
        panes: 4,
        cols: 100,
        rows: 30,
    },
];

#[derive(Clone, Copy)]
enum WorkloadKind {
    IdleCursorBlink,
    OneRowDirtyAscii,
    FullChurnAscii,
    HeavyTruecolorBg,
    DenseCjkEmojiIcons,
    ScrollShift1Line,
    SelectionDrag15Rows,
}

impl WorkloadKind {
    fn name(self) -> &'static str {
        match self {
            Self::IdleCursorBlink => "idle_cursor_blink",
            Self::OneRowDirtyAscii => "1_row_dirty_ascii",
            Self::FullChurnAscii => "full_churn_ascii",
            Self::HeavyTruecolorBg => "heavy_truecolor_bg",
            Self::DenseCjkEmojiIcons => "dense_cjk_emoji_icons",
            Self::ScrollShift1Line => "scroll_shift_1_line",
            Self::SelectionDrag15Rows => "selection_drag_15_rows",
        }
    }
}

const WORKLOADS: [WorkloadKind; 7] = [
    WorkloadKind::IdleCursorBlink,
    WorkloadKind::OneRowDirtyAscii,
    WorkloadKind::FullChurnAscii,
    WorkloadKind::HeavyTruecolorBg,
    WorkloadKind::DenseCjkEmojiIcons,
    WorkloadKind::ScrollShift1Line,
    WorkloadKind::SelectionDrag15Rows,
];

const DECORATION_MASK: CellFlags = CellFlags::UNDERLINE
    .union(CellFlags::DOUBLE_UNDERLINE)
    .union(CellFlags::UNDERCURL)
    .union(CellFlags::STRIKEOUT);

fn finalize_row(cells: Vec<CompactCell>, generation: u64) -> Arc<TerminalRow> {
    let mut hasher = FxHasher::default();
    let mut last_vis = None;
    let mut ascii_only = true;
    let mut has_wide_or_icon = false;
    let mut has_zerowidth = false;
    let mut has_explicit_bg = false;
    let mut has_decorations = false;

    for (col, cell) in cells.iter().enumerate() {
        cell.ch.hash(&mut hasher);
        cell.fg.raw_bits().hash(&mut hasher);
        cell.bg.raw_bits().hash(&mut hasher);
        cell.flags.bits().hash(&mut hasher);

        if !cell.bg.is_default_bg() || cell.flags.contains(CellFlags::INVERSE) {
            has_explicit_bg = true;
        }
        if cell.flags.intersects(DECORATION_MASK) {
            has_decorations = true;
        }
        if cell.flags.intersects(
            CellFlags::WIDE_CHAR
                | CellFlags::WIDE_CHAR_SPACER
                | CellFlags::LEADING_WIDE_CHAR_SPACER,
        ) || is_pua_or_icon_glyph(cell.ch)
        {
            has_wide_or_icon = true;
            ascii_only = false;
        }
        if cell.flags.contains(CellFlags::HAS_ZEROWIDTH) {
            has_zerowidth = true;
            ascii_only = false;
        }
        let cp = cell.ch as u32;
        if !(0x20..=0x7E).contains(&cp) {
            ascii_only = false;
        }
        if cell.ch != ' '
            || cell.flags.intersects(DECORATION_MASK)
            || cell.flags.contains(CellFlags::WIDE_CHAR)
        {
            last_vis = Some(usize_to_u16_sat(col));
        }
    }

    let mut flags = RowFlags::empty();
    if ascii_only {
        flags |= RowFlags::ASCII_ONLY;
    }
    if has_wide_or_icon {
        flags |= RowFlags::HAS_WIDE_OR_ICON;
    }
    if has_zerowidth {
        flags |= RowFlags::HAS_ZEROWIDTH;
    }
    if has_explicit_bg {
        flags |= RowFlags::HAS_EXPLICIT_BG;
    }
    if has_decorations {
        flags |= RowFlags::HAS_DECORATIONS;
    }

    Arc::new(TerminalRow {
        generation,
        content_hash: hasher.finish(),
        cells: cells.into_boxed_slice(),
        extras: None,
        last_visible_col: last_vis,
        row_flags: flags,
        timestamp_unix_ms: 0,
    })
}

fn build_ascii_row(cols: usize, seed: usize, generation: u64) -> Arc<TerminalRow> {
    let line = format!(
        "2026-12-19T12:00:{:02}.{:03}Z INFO pawsh::render frame={:05} latency=0.42ms status=OK path=/usr/local/bin/pawsh",
        seed % 60,
        (seed * 37) % 1000,
        seed
    );
    let mut cells = vec![CompactCell::blank(); cols];
    for (c, ch) in line.chars().enumerate() {
        if c >= cols {
            break;
        }
        let fg = match c {
            0..=23 => PackedColor::from(ColorSpec::Indexed(8)),
            25..=28 => PackedColor::from(ColorSpec::Indexed(2)),
            30..=45 => PackedColor::from(ColorSpec::Indexed(6)),
            _ => PackedColor::DEFAULT_FG,
        };
        cells[c] = CompactCell {
            ch,
            fg,
            bg: PackedColor::DEFAULT_BG,
            flags: if (25..=28).contains(&c) {
                CellFlags::BOLD
            } else {
                CellFlags::empty()
            },
            extra_idx: CompactCell::NO_EXTRA,
        };
    }
    finalize_row(cells, generation)
}

fn build_truecolor_row(
    cols: usize,
    row_idx: usize,
    seed: usize,
    generation: u64,
) -> Arc<TerminalRow> {
    let mut cells = vec![CompactCell::blank(); cols];
    for (c, cell) in cells.iter_mut().enumerate() {
        let ch = b"0123456789ABCDEFabcdef#*=+-:."[(row_idx * 13 + c * 7 + seed) % 29] as char;
        let r = usize_to_low_u8(((c * 255) / cols.max(1)) ^ (seed & 0x7F));
        let g = usize_to_low_u8(((row_idx * 255) / 60) ^ ((seed * 3) & 0x7F));
        let b = usize_to_low_u8((c + row_idx + seed) * 19);
        *cell = CompactCell {
            ch,
            fg: PackedColor::from(ColorSpec::Rgb(RgbColor::new(255 - r / 2, 255 - g / 2, 200))),
            bg: PackedColor::from(ColorSpec::Rgb(RgbColor::new(r / 2, g / 2, b / 2))),
            flags: if c % 11 == 0 {
                CellFlags::UNDERLINE
            } else {
                CellFlags::empty()
            },
            extra_idx: CompactCell::NO_EXTRA,
        };
    }
    finalize_row(cells, generation)
}

fn build_cjk_emoji_icon_row(
    cols: usize,
    row_idx: usize,
    seed: usize,
    generation: u64,
) -> Arc<TerminalRow> {
    const CJK: &[char] = &[
        '终', '端', '渲', '染', '性', '能', '优', '化', '測', '試', '日', '本', '語', '한', '글',
    ];
    const ICONS: &[char] = &['\u{E0A0}', '\u{E0B0}', '\u{F07B}', '\u{F120}', '\u{F489}'];
    const EMOJI: &[char] = &['🚀', '⚡', '🔥', '✨', '🦀'];

    let mut cells = vec![CompactCell::blank(); cols];
    let tag = format!("{:04x} ", (seed * 31 + row_idx) & 0xFFFF);
    let mut c = 0;
    for ch in tag.chars() {
        if c >= cols {
            break;
        }
        cells[c] = CompactCell {
            ch,
            fg: PackedColor::from(ColorSpec::Indexed(8)),
            bg: PackedColor::DEFAULT_BG,
            flags: CellFlags::empty(),
            extra_idx: CompactCell::NO_EXTRA,
        };
        c += 1;
    }
    let mut idx = row_idx + seed;
    while c < cols {
        match idx % 5 {
            0 => {
                cells[c] = CompactCell {
                    ch: ICONS[idx % ICONS.len()],
                    fg: PackedColor::from(ColorSpec::Indexed(6)),
                    bg: PackedColor::DEFAULT_BG,
                    flags: CellFlags::empty(),
                    extra_idx: CompactCell::NO_EXTRA,
                };
                c += 1;
            }
            1 | 2 => {
                if c + 1 < cols {
                    cells[c] = CompactCell {
                        ch: CJK[idx % CJK.len()],
                        fg: PackedColor::DEFAULT_FG,
                        bg: PackedColor::DEFAULT_BG,
                        flags: CellFlags::WIDE_CHAR,
                        extra_idx: CompactCell::NO_EXTRA,
                    };
                    cells[c + 1] = CompactCell {
                        ch: ' ',
                        fg: PackedColor::DEFAULT_FG,
                        bg: PackedColor::DEFAULT_BG,
                        flags: CellFlags::WIDE_CHAR_SPACER,
                        extra_idx: CompactCell::NO_EXTRA,
                    };
                    c += 2;
                } else {
                    c += 1;
                }
            }
            3 => {
                if c + 1 < cols {
                    cells[c] = CompactCell {
                        ch: EMOJI[idx % EMOJI.len()],
                        fg: PackedColor::DEFAULT_FG,
                        bg: PackedColor::DEFAULT_BG,
                        flags: CellFlags::WIDE_CHAR,
                        extra_idx: CompactCell::NO_EXTRA,
                    };
                    cells[c + 1] = CompactCell {
                        ch: ' ',
                        fg: PackedColor::DEFAULT_FG,
                        bg: PackedColor::DEFAULT_BG,
                        flags: CellFlags::WIDE_CHAR_SPACER,
                        extra_idx: CompactCell::NO_EXTRA,
                    };
                    c += 2;
                } else {
                    c += 1;
                }
            }
            _ => {
                let word = "pawsh ";
                for ch in word.chars() {
                    if c >= cols {
                        break;
                    }
                    cells[c] = CompactCell {
                        ch,
                        fg: PackedColor::from(ColorSpec::Indexed(2)),
                        bg: PackedColor::DEFAULT_BG,
                        flags: CellFlags::empty(),
                        extra_idx: CompactCell::NO_EXTRA,
                    };
                    c += 1;
                }
            }
        }
        idx += 1;
    }
    finalize_row(cells, generation)
}

fn build_snapshot(kind: WorkloadKind, cols: usize, rows: usize, gen_base: u64) -> TerminalSnapshot {
    let mut snap_rows = Vec::with_capacity(rows);
    for r in 0..rows {
        let row = match kind {
            WorkloadKind::HeavyTruecolorBg => build_truecolor_row(cols, r, 0, gen_base + r as u64),
            WorkloadKind::DenseCjkEmojiIcons => {
                build_cjk_emoji_icon_row(cols, r, 0, gen_base + r as u64)
            }
            _ => build_ascii_row(cols, r, gen_base + r as u64),
        };
        snap_rows.push(row);
    }

    let selection = if matches!(kind, WorkloadKind::SelectionDrag15Rows) {
        Some(TerminalSelection {
            start: SelectionPoint { line: 2, col: 4 },
            end: SelectionPoint {
                line: i32::try_from((rows.saturating_sub(1)).min(16)).unwrap_or(16),
                col: cols.saturating_sub(8),
            },
            block: false,
        })
    } else {
        None
    };

    TerminalSnapshot {
        size: TerminalSize::new(usize_to_u16_sat(cols), usize_to_u16_sat(rows)),
        rows: snap_rows.into(),
        cursor: CursorState {
            col: 12.min(cols.saturating_sub(1)),
            row: rows.saturating_sub(1),
            shape: pawsh_core::CursorShape::Block,
            visible: true,
        },
        mode: TerminalModeFlags::empty(),
        display_offset: 0,
        history_size: 2000,
        title: Some(Arc::from("pawsh")),
        selection,
        generation: gen_base,
        damaged_rows_hint: 0,
        abs_top_line: 0,
        cwd: None,
        visible_blocks: pawsh_core::empty_visible_blocks(),
        prompt_marks: pawsh_core::empty_prompt_marks(),
    }
}

/// Applies one realistic frame mutation for `kind` on `snap`, returning the next snapshot.
fn step_workload_snapshot(
    base: &TerminalSnapshot,
    kind: WorkloadKind,
    tick: u64,
) -> TerminalSnapshot {
    let cols = base.size.cols as usize;
    let rows = base.size.rows as usize;
    let tick_usize = u64_to_usize_sat(tick);
    match kind {
        WorkloadKind::IdleCursorBlink => base.clone(),
        WorkloadKind::OneRowDirtyAscii => {
            let mut next_rows: Vec<Arc<TerminalRow>> = base.rows.iter().cloned().collect();
            let last = rows.saturating_sub(1);
            next_rows[last] = build_ascii_row(cols, tick_usize.wrapping_add(1000), 10_000 + tick);
            TerminalSnapshot {
                rows: next_rows.into(),
                generation: base.generation + tick,
                damaged_rows_hint: u32::try_from(last)
                    .ok()
                    .and_then(|shift| 1u64.checked_shl(shift))
                    .unwrap_or(0),
                ..base.clone()
            }
        }
        WorkloadKind::FullChurnAscii => {
            let next_rows: Vec<Arc<TerminalRow>> = (0..rows)
                .map(|r| {
                    build_ascii_row(
                        cols,
                        r + tick_usize * (rows + 17),
                        100_000 + tick * (rows as u64) + r as u64,
                    )
                })
                .collect();
            TerminalSnapshot {
                rows: next_rows.into(),
                generation: base.generation + tick,
                damaged_rows_hint: u64::MAX,
                ..base.clone()
            }
        }
        WorkloadKind::HeavyTruecolorBg => {
            let next_rows: Vec<Arc<TerminalRow>> = (0..rows)
                .map(|r| {
                    build_truecolor_row(
                        cols,
                        r,
                        tick_usize,
                        200_000 + tick * (rows as u64) + r as u64,
                    )
                })
                .collect();
            TerminalSnapshot {
                rows: next_rows.into(),
                generation: base.generation + tick,
                damaged_rows_hint: u64::MAX,
                ..base.clone()
            }
        }
        WorkloadKind::DenseCjkEmojiIcons => {
            let next_rows: Vec<Arc<TerminalRow>> = (0..rows)
                .map(|r| {
                    build_cjk_emoji_icon_row(
                        cols,
                        r,
                        tick_usize,
                        300_000 + tick * (rows as u64) + r as u64,
                    )
                })
                .collect();
            TerminalSnapshot {
                rows: next_rows.into(),
                generation: base.generation + tick,
                damaged_rows_hint: u64::MAX,
                ..base.clone()
            }
        }
        WorkloadKind::ScrollShift1Line => {
            let mut next_rows: Vec<Arc<TerminalRow>> = Vec::with_capacity(rows);
            if rows > 1 {
                next_rows.extend(base.rows[1..].iter().cloned());
            }
            next_rows.push(build_ascii_row(cols, 50_000 + tick_usize, 400_000 + tick));
            TerminalSnapshot {
                rows: next_rows.into(),
                generation: base.generation + tick,
                damaged_rows_hint: u64::MAX,
                ..base.clone()
            }
        }
        WorkloadKind::SelectionDrag15Rows => {
            let mut next = base.clone();
            let end_col = ((cols.saturating_sub(14)) + (tick_usize % 12)).min(cols - 1);
            next.selection = Some(TerminalSelection {
                start: SelectionPoint { line: 2, col: 4 },
                end: SelectionPoint {
                    line: i32::try_from((rows.saturating_sub(1)).min(16)).unwrap_or(16),
                    col: end_col,
                },
                block: false,
            });
            next
        }
    }
}

fn prepare_multi_pane(
    panes: &mut [HeadlessPanePrep],
    snapshots: &[TerminalSnapshot],
    theme: &ResolvedTheme,
) -> FramePrepStats {
    let mut total = FramePrepStats::default();
    for (pane, snap) in panes.iter_mut().zip(snapshots.iter()) {
        let s = pane.prepare_frame(snap, theme, true);
        total.total_rows += s.total_rows;
        total.slot_hits += s.slot_hits;
        total.lru_hits += s.lru_hits;
        total.blank_skips += s.blank_skips;
        total.tier1_builds += s.tier1_builds;
        total.tier2_builds += s.tier2_builds;
        total.bg_quads += s.bg_quads;
        total.ascii_glyphs += s.ascii_glyphs;
        total.shape_calls += s.shape_calls;
        total.grapheme_hits += s.grapheme_hits;
        total.text_runs += s.text_runs;
    }
    total
}

fn bench_canvas_prep(c: &mut Criterion) {
    let theme = ResolvedTheme::core_default();

    // Emit allocation & shaping telemetry table once per run for before/after comparison.
    eprintln!("\n=== Canvas Prep Allocation & Work Report (Optimized Two-Tier Cache) ===");
    eprintln!(
        "{:<24} {:<10} {:>10} {:>12} {:>8} {:>11} {:>9} {:>9}",
        "workload",
        "layout",
        "allocs/fr",
        "bytes/fr",
        "bg_quads",
        "shape_calls",
        "text_runs",
        "cache_hit"
    );
    for kind in WORKLOADS {
        for layout in LAYOUTS {
            let base_snaps: Vec<TerminalSnapshot> = (0..layout.panes)
                .map(|p| build_snapshot(kind, layout.cols, layout.rows, 1 + (p as u64) * 1000))
                .collect();
            let mut panes: Vec<HeadlessPanePrep> =
                (0..layout.panes).map(|_| HeadlessPanePrep::new()).collect();
            // Warm frame 0 so steady-state cache behavior is measured cleanly.
            let _ = prepare_multi_pane(&mut panes, &base_snaps, &theme);

            let next_snaps: Vec<TerminalSnapshot> = base_snaps
                .iter()
                .map(|s| step_workload_snapshot(s, kind, 1))
                .collect();

            let (stats, allocs, bytes) =
                measure_allocs(|| prepare_multi_pane(&mut panes, &next_snaps, &theme));
            eprintln!(
                "{:<24} {:<10} {:>10} {:>12} {:>8} {:>11} {:>9} {:>9}",
                kind.name(),
                layout.label,
                allocs,
                bytes,
                stats.bg_quads,
                stats.shape_calls,
                stats.text_runs,
                stats.slot_hits + stats.lru_hits + stats.blank_skips,
            );
        }
    }
    eprintln!("========================================================================\n");

    let mut group = c.benchmark_group("canvas_prep");
    for kind in WORKLOADS {
        for layout in LAYOUTS {
            let id = BenchmarkId::new(kind.name(), layout.label);
            let mut rolling_snaps: Vec<TerminalSnapshot> = (0..layout.panes)
                .map(|p| build_snapshot(kind, layout.cols, layout.rows, 1 + (p as u64) * 1000))
                .collect();

            let mut panes: Vec<HeadlessPanePrep> =
                (0..layout.panes).map(|_| HeadlessPanePrep::new()).collect();
            let _ = prepare_multi_pane(&mut panes, &rolling_snaps, &theme);
            let mut tick: u64 = 1;

            group.bench_function(id, |b| {
                b.iter_batched(
                    || {
                        let t = tick;
                        tick = tick.wrapping_add(1);
                        if matches!(kind, WorkloadKind::ScrollShift1Line) {
                            // Advance rolling_snaps continuously so every iteration shifts all
                            // rows up by 1 line (genuinely exercising scroll-shift LRU hits!).
                            for snap in &mut rolling_snaps {
                                *snap = step_workload_snapshot(snap, kind, t);
                            }
                            rolling_snaps.clone()
                        } else {
                            rolling_snaps
                                .iter()
                                .map(|snap| step_workload_snapshot(snap, kind, t))
                                .collect()
                        }
                    },
                    |snaps| {
                        black_box(prepare_multi_pane(
                            &mut panes,
                            black_box(&snaps),
                            black_box(&theme),
                        ))
                    },
                    BatchSize::SmallInput,
                );
            });
        }
    }
    group.finish();
}

/// Lightweight multi-keyword bench highlighter (zero cross-crate plugin dependency) measuring
/// real `TerminalCanvasCache::prepare_frame` highlighting overhead across idle, 1-row dirty,
/// scroll-shift, and full-churn 200x60 workloads.
struct BenchLogHighlighter {
    rules: [(&'static str, HighlightStyle); 8],
}

impl BenchLogHighlighter {
    fn new() -> Self {
        Self {
            rules: [
                (
                    "ERROR",
                    HighlightStyle {
                        fg: Some(RgbColor::new(248, 113, 113)),
                        bg: Some(RgbColor::new(69, 10, 10)),
                        bold: true,
                        italic: false,
                        underline: false,
                    },
                ),
                (
                    "WARN",
                    HighlightStyle {
                        fg: Some(RgbColor::new(251, 191, 36)),
                        bg: None,
                        bold: true,
                        italic: false,
                        underline: false,
                    },
                ),
                (
                    "INFO",
                    HighlightStyle {
                        fg: Some(RgbColor::new(56, 189, 248)),
                        bg: None,
                        bold: true,
                        italic: false,
                        underline: false,
                    },
                ),
                (
                    "status=OK",
                    HighlightStyle {
                        fg: Some(RgbColor::new(52, 211, 153)),
                        bg: None,
                        bold: false,
                        italic: false,
                        underline: true,
                    },
                ),
                (
                    "latency=",
                    HighlightStyle {
                        fg: Some(RgbColor::new(192, 132, 252)),
                        bg: None,
                        bold: false,
                        italic: true,
                        underline: false,
                    },
                ),
                (
                    "pawsh::render",
                    HighlightStyle {
                        fg: Some(RgbColor::new(129, 140, 248)),
                        bg: None,
                        bold: false,
                        italic: false,
                        underline: false,
                    },
                ),
                (
                    "/usr/local/bin/pawsh",
                    HighlightStyle {
                        fg: Some(RgbColor::new(148, 163, 184)),
                        bg: None,
                        bold: false,
                        italic: false,
                        underline: true,
                    },
                ),
                (
                    "CRITICAL",
                    HighlightStyle {
                        fg: Some(RgbColor::new(255, 255, 255)),
                        bg: Some(RgbColor::new(220, 38, 38)),
                        bold: true,
                        italic: false,
                        underline: false,
                    },
                ),
            ],
        }
    }
}

impl RowHighlighter for BenchLogHighlighter {
    fn revision(&self) -> u64 {
        1
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        for (prio, (needle, style)) in self.rules.iter().enumerate() {
            let mut offset = 0usize;
            while let Some(rel) = row_text[offset..].find(needle) {
                let byte_start = offset + rel;
                let byte_end = byte_start + needle.len();
                let (sc, ec) = match col_map {
                    Some(map) => (map[byte_start], map[byte_end]),
                    None => (usize_to_u16_sat(byte_start), usize_to_u16_sat(byte_end)),
                };
                out.push(HighlightSpan::new(sc, ec, *style, usize_to_u16_sat(prio)));
                offset = byte_end;
            }
        }
    }
}

fn bench_canvas_prep_highlight(c: &mut Criterion) {
    let theme = ResolvedTheme::core_default();
    let hl = BenchLogHighlighter::new();
    let mut group = c.benchmark_group("canvas_prep");

    // 1. Disabled highlighter overhead check (200x60 1-row dirty, highlighter = None)
    {
        let base = build_snapshot(WorkloadKind::OneRowDirtyAscii, 200, 60, 1);
        let mut pane = HeadlessPanePrep::new();
        let _ = pane.prepare_frame_with_highlighter(&base, &theme, true, None);
        let mut tick = 1u64;
        group.bench_function("highlight_disabled_200x60", |b| {
            b.iter_batched(
                || {
                    let t = tick;
                    tick = tick.wrapping_add(1);
                    step_workload_snapshot(&base, WorkloadKind::OneRowDirtyAscii, t)
                },
                |snap| {
                    black_box(pane.prepare_frame_with_highlighter(
                        black_box(&snap),
                        black_box(&theme),
                        true,
                        None,
                    ))
                },
                BatchSize::SmallInput,
            );
        });
    }

    // 2. Idle cursor blink with highlighter active (100% slot hits -> 0 matcher calls!)
    {
        let snap = build_snapshot(WorkloadKind::IdleCursorBlink, 200, 60, 1);
        let mut pane = HeadlessPanePrep::new();
        let _ = pane.prepare_frame_with_highlighter(&snap, &theme, true, Some(&hl));
        group.bench_function("highlight_idle_blink_200x60", |b| {
            b.iter(|| {
                black_box(pane.prepare_frame_with_highlighter(
                    black_box(&snap),
                    black_box(&theme),
                    true,
                    Some(&hl),
                ))
            });
        });
    }

    // 3. 1 dirty row per frame (59 slot hits + 1 row highlighted)
    {
        let base = build_snapshot(WorkloadKind::OneRowDirtyAscii, 200, 60, 1);
        let mut pane = HeadlessPanePrep::new();
        let _ = pane.prepare_frame_with_highlighter(&base, &theme, true, Some(&hl));
        let mut tick = 1u64;
        group.bench_function("highlight_1_row_dirty_200x60", |b| {
            b.iter_batched(
                || {
                    let t = tick;
                    tick = tick.wrapping_add(1);
                    step_workload_snapshot(&base, WorkloadKind::OneRowDirtyAscii, t)
                },
                |snap| {
                    black_box(pane.prepare_frame_with_highlighter(
                        black_box(&snap),
                        black_box(&theme),
                        true,
                        Some(&hl),
                    ))
                },
                BatchSize::SmallInput,
            );
        });
    }

    // 4. Scroll shift by 1 line (59 LRU hits + 1 new bottom row highlighted!)
    {
        let mut rolling = build_snapshot(WorkloadKind::ScrollShift1Line, 200, 60, 1);
        let mut pane = HeadlessPanePrep::new();
        let _ = pane.prepare_frame_with_highlighter(&rolling, &theme, true, Some(&hl));
        let mut tick = 1u64;
        group.bench_function("highlight_scroll_shift_1_line_200x60", |b| {
            b.iter_batched(
                || {
                    let t = tick;
                    tick = tick.wrapping_add(1);
                    rolling = step_workload_snapshot(&rolling, WorkloadKind::ScrollShift1Line, t);
                    rolling.clone()
                },
                |snap| {
                    black_box(pane.prepare_frame_with_highlighter(
                        black_box(&snap),
                        black_box(&theme),
                        true,
                        Some(&hl),
                    ))
                },
                BatchSize::SmallInput,
            );
        });
    }

    // 5. Full 60-row churn with highlighter active
    {
        let base = build_snapshot(WorkloadKind::FullChurnAscii, 200, 60, 1);
        let mut pane = HeadlessPanePrep::new();
        let _ = pane.prepare_frame_with_highlighter(&base, &theme, true, Some(&hl));
        let mut tick = 1u64;
        group.bench_function("highlight_full_churn_200x60", |b| {
            b.iter_batched(
                || {
                    let t = tick;
                    tick = tick.wrapping_add(1);
                    step_workload_snapshot(&base, WorkloadKind::FullChurnAscii, t)
                },
                |snap| {
                    black_box(pane.prepare_frame_with_highlighter(
                        black_box(&snap),
                        black_box(&theme),
                        true,
                        Some(&hl),
                    ))
                },
                BatchSize::SmallInput,
            );
        });
    }

    group.finish();
}

fn bench_vector_glyphs_and_graphics(c: &mut Criterion) {
    let mut vg_group = c.benchmark_group("vector_glyphs");

    // 200-column TUI row mixing corners, borders, blocks, shades, and Braille using reused scratch.
    let mixed_row: Vec<char> = (0..200)
        .map(|i| match i % 10 {
            0 => '┌',
            1..=4 => '─',
            5 => '┬',
            6 => '█',
            7 => '▒',
            8 => '⣿',
            _ => '┐',
        })
        .collect();
    vg_group.bench_function("build_primitives_200cols_reused_scratch", |b| {
        let mut scratch: Vec<VectorPrimitive> = Vec::with_capacity(8);
        b.iter(|| {
            let mut total = 0usize;
            for &ch in black_box(&mixed_row) {
                build_vector_glyph_primitives(ch, 9.0, 18.0, &mut scratch);
                total += scratch.len();
            }
            black_box(total)
        });
    });

    // 200-column horizontal border / progress bar strip check.
    let border_row = ['─'; 200];
    vg_group.bench_function("horizontal_coalesce_200cols", |b| {
        b.iter(|| {
            let mut runs = 0usize;
            let row = black_box(&border_row);
            let mut i = 0usize;
            while i < row.len() {
                if let Some(strips) = horizontal_coalesce_strips(row[i], 9.0, 18.0) {
                    let ch = row[i];
                    while i < row.len() && row[i] == ch {
                        i += 1;
                    }
                    runs += 1 + usize::from(strips.1.is_some());
                } else {
                    i += 1;
                }
            }
            black_box(runs)
        });
    });
    vg_group.finish();

    let mut gfx_group = c.benchmark_group("graphics");
    for (label, w, h) in [("256x256", 256u32, 256u32), ("1024x768", 1024, 768)] {
        let rgba: Vec<u8> = (0..(w as usize * h as usize * 4))
            .map(|i| usize_to_low_u8(i.wrapping_mul(31)))
            .collect();
        gfx_group.bench_with_input(
            BenchmarkId::new("rgba_to_render_image", label),
            &rgba,
            |b, buf| {
                b.iter(|| {
                    black_box(
                        rgba_to_render_image(w, h, black_box(buf))
                            .expect("valid RGBA benchmark dimensions"),
                    )
                });
            },
        );
    }
    gfx_group.finish();
}

fn rasterize_4pane_backdrop_rgb(
    scratch: &mut AcrylicBlurScratch,
    buf_w: u32,
    buf_h: u32,
    panes: &[TerminalSnapshot; 4],
    theme: &ResolvedTheme,
) {
    let bw = buf_w as usize;
    let bh = buf_h as usize;
    let c = &theme.palette.colors;
    let ansi_rgb = &theme.ansi_rgb;
    let base_bg = c.bg;
    let term_bg = c.term_bg;
    let term_fg = c.term_fg;

    let Some(rgb) = scratch.prepare_rgb(buf_w, buf_h) else {
        return;
    };
    let top_wash = base_bg.lerp(c.surface, 0.035);
    fill_rgb_vertical_gradient(
        rgb,
        bw,
        bh,
        0,
        0,
        bw,
        bh,
        [top_wash.r, top_wash.g, top_wash.b],
        [base_bg.r, base_bg.g, base_bg.b],
    );

    let half_w = bw / 2;
    let half_h = bh / 2;
    for (idx, snap) in panes.iter().enumerate() {
        let px0 = (idx % 2) * half_w;
        let py0 = (idx / 2) * half_h;
        let px1 = if idx % 2 == 0 { half_w } else { bw };
        let py1 = if idx < 2 { half_h } else { bh };
        let pane_w = px1.saturating_sub(px0).max(1);
        let pane_h = py1.saturating_sub(py0).max(1);
        let rows = snap.rows.len().max(1);
        let cols = usize::from(snap.size.cols).max(1);

        for (r_idx, row) in snap.rows.iter().enumerate() {
            let ry0 = py0 + (r_idx * pane_h) / rows;
            let ry1 = (py0 + ((r_idx + 1) * pane_h) / rows).max(ry0 + 1).min(py1);
            let visible_end = row
                .last_visible_col
                .map_or(0, |last| (usize::from(last) + 1).min(row.cells.len()));
            for (c_idx, cell) in row.cells[..visible_end].iter().enumerate() {
                let cx0 = px0 + (c_idx * pane_w) / cols;
                let cx1 = (px0 + ((c_idx + 1) * pane_w) / cols).max(cx0 + 1).min(px1);
                let fg = match cell.fg.tag() {
                    PackedColor::TAG_RGB => RgbColor::from_u32(cell.fg.raw_bits() & 0x00FF_FFFF),
                    PackedColor::TAG_INDEXED => {
                        resolve_xterm_256((cell.fg.raw_bits() & 0xFF) as u8, ansi_rgb)
                    }
                    _ => term_fg,
                };
                let bg = match cell.bg.tag() {
                    PackedColor::TAG_RGB => RgbColor::from_u32(cell.bg.raw_bits() & 0x00FF_FFFF),
                    PackedColor::TAG_INDEXED => {
                        resolve_xterm_256((cell.bg.raw_bits() & 0xFF) as u8, ansi_rgb)
                    }
                    _ => term_bg,
                };
                let painted = if cell.ch == ' ' {
                    bg
                } else {
                    bg.lerp(fg, 0.48)
                };
                fill_rgb_rect(
                    rgb,
                    bw,
                    bh,
                    cx0,
                    ry0,
                    cx1,
                    ry1,
                    [painted.r, painted.g, painted.b],
                );
            }
        }
    }
}

fn bench_backdrop_and_theme_cache(c: &mut Criterion) {
    let palette = ThemePalette::core_default();
    let acrylic_style = SurfaceStyle::acrylic_default();
    let theme = ResolvedTheme::resolve(&palette, &acrylic_style);

    let panes_4: [TerminalSnapshot; 4] = std::array::from_fn(|p| {
        build_snapshot(
            WorkloadKind::HeavyTruecolorBg,
            100,
            30,
            1 + (p as u64) * 500,
        )
    });

    if !std::env::args().any(|a| a == "--list") {
        eprintln!("\n=== Backdrop Pipeline & Theme-Gen Invalidation Report ===");
        for (label, bw, bh, scale) in [
            ("640x400_2x", 640u32, 400u32, 2.0f32),
            ("320x200_4x", 320, 200, 4.0),
        ] {
            let mut scratch = AcrylicBlurScratch::new();
            rasterize_4pane_backdrop_rgb(&mut scratch, bw, bh, &panes_4, &theme);
            let _ = scratch.build_vibrant_from_rgb_padded(24.0, scale, false);
            let (_, allocs, bytes) = measure_allocs(|| {
                rasterize_4pane_backdrop_rgb(&mut scratch, bw, bh, &panes_4, &theme);
                scratch.build_vibrant_from_rgb_padded(24.0, scale, false)
            });
            eprintln!(
                "backdrop_pipeline/{label:<12} allocs/rebuild={allocs:>4}  bytes/rebuild={bytes:>9}"
            );
        }
        // Check current behavior: changing ONLY chrome_opacity bumps theme_gen and invalidates all rows.
        let snap_200x60 = build_snapshot(WorkloadKind::OneRowDirtyAscii, 200, 60, 1);
        let mut prep = HeadlessPanePrep::new();
        let _ = prep.prepare_frame(&snap_200x60, &theme, true);
        let dragged_style = SurfaceStyle {
            chrome_opacity: 0.72,
            backdrop_mode: BackdropMode::Acrylic,
            ..SurfaceStyle::acrylic_default()
        };
        let next_theme = ResolvedTheme::resolve(&palette, &dragged_style);
        let (stats, allocs, bytes) =
            measure_allocs(|| prep.prepare_frame(&snap_200x60, &next_theme, true));
        eprintln!(
            "theme_gen_invalidation/chrome_opacity_drag_200x60 slot_hits={} tier1_builds={} allocs={} bytes={}",
            stats.slot_hits, stats.tier1_builds, allocs, bytes
        );
        assert_eq!(
            stats.slot_hits, 60,
            "chrome_opacity drag must hit all 60 cached row slots"
        );
        assert_eq!(
            stats.tier1_builds, 0,
            "chrome_opacity drag must trigger 0 row rebuilds"
        );
        assert_eq!(
            allocs, 0,
            "chrome_opacity drag must allocate 0 bytes in terminal prep"
        );
        eprintln!("=========================================================\n");
    }

    let mut bd_group = c.benchmark_group("backdrop_pipeline");
    for (label, bw, bh, downscale) in [
        ("640x400_2x", 640u32, 400u32, 2.0_f32),
        ("320x200_4x", 320u32, 200u32, 4.0_f32),
    ] {
        let mut scratch = AcrylicBlurScratch::new();
        rasterize_4pane_backdrop_rgb(&mut scratch, bw, bh, &panes_4, &theme);
        let _ = scratch.build_vibrant_from_rgb_padded(24.0, downscale, false);

        bd_group.bench_function(
            BenchmarkId::new("raster_plus_blur_4pane_dense", label),
            |b| {
                b.iter(|| {
                    rasterize_4pane_backdrop_rgb(
                        &mut scratch,
                        bw,
                        bh,
                        black_box(&panes_4),
                        black_box(&theme),
                    );
                    black_box(scratch.build_vibrant_from_rgb_padded(24.0, downscale, false))
                });
            },
        );

        rasterize_4pane_backdrop_rgb(&mut scratch, bw, bh, &panes_4, &theme);
        bd_group.bench_function(BenchmarkId::new("blur_only_reused_scratch", label), |b| {
            b.iter(|| {
                black_box(scratch.build_vibrant_from_rgb_padded(black_box(24.0), downscale, false))
            });
        });
    }
    bd_group.finish();

    let mut tg_group = c.benchmark_group("theme_gen_invalidation");
    {
        let snap = build_snapshot(WorkloadKind::OneRowDirtyAscii, 200, 60, 1);
        let mut prep = HeadlessPanePrep::new();
        let _ = prep.prepare_frame(&snap, &theme, true);
        let mut tick: u32 = 0;

        tg_group.bench_function("chrome_opacity_drag_200x60", |b| {
            b.iter_batched(
                || {
                    tick = tick.wrapping_add(1);
                    let mut style = acrylic_style.clone();
                    style.chrome_opacity = 0.55 + ((tick % 30) as f32) * 0.01;
                    ResolvedTheme::resolve(&palette, &style)
                },
                |next_theme| {
                    black_box(prep.prepare_frame(black_box(&snap), black_box(&next_theme), true))
                },
                BatchSize::SmallInput,
            );
        });
    }
    tg_group.finish();
}

criterion_group!(
    benches,
    bench_canvas_prep,
    bench_canvas_prep_highlight,
    bench_vector_glyphs_and_graphics,
    bench_backdrop_and_theme_cache
);
criterion_main!(benches);
