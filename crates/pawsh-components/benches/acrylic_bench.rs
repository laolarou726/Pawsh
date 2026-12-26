//! Pre-optimization & regression Criterion benchmarks for `pawsh-components` acrylic CPU blur,
//! scratch reuse vs cold allocation, micro-grain textures, elevation shadow plans, and headless
//! `AcrylicBackdrop` element rendering.

#![allow(
    clippy::print_stderr,
    reason = "benchmark harness prints acrylic allocation and paint-plan diagnostics to stderr"
)]

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use gpui_kit::{
    Bounds, Context, Render, TestAppContext, Window, div, point, prelude::*, px, rgba, size,
};
use pawsh_components::acrylic::{
    AcrylicBackdrop, AcrylicBlurScratch, AcrylicSurfaceKind, BackdropBlurLayer,
    WindowBackdropBlurMap, acrylic_noise_image, build_vibrant_backdrop_image_padded, fill_rgb_rect,
    fill_rgb_vertical_gradient,
};
use pawsh_components::{ComponentTheme, Elevation};
use pawsh_motion::MotionPolicy;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct TrackingAlloc;

static TRACKING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: TrackingAlloc = TrackingAlloc;

// SAFETY: `TrackingAlloc` forwards every allocation/deallocation/reallocation call straight to
// `std::alloc::System` without altering layout, alignment, or provenance.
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
        // SAFETY: Caller upholds `GlobalAlloc::dealloc` preconditions.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACKING.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        // SAFETY: Caller upholds `GlobalAlloc::realloc` preconditions.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    TRACKING.store(true, Ordering::SeqCst);
    let out = f();
    TRACKING.store(false, Ordering::SeqCst);
    (
        out,
        ALLOC_COUNT.load(Ordering::SeqCst),
        ALLOC_BYTES.load(Ordering::SeqCst),
    )
}

fn synthetic_terminal_rgb(width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut rgb = vec![0u8; w * h * 3];
    fill_rgb_vertical_gradient(&mut rgb, w, h, 0, 0, w, h, [18, 22, 32], [11, 14, 21]);
    // Titlebar + status bar strips
    let top_h = (h / 18).max(4);
    let bot_h = (h / 24).max(3);
    fill_rgb_rect(&mut rgb, w, h, 0, 0, w, top_h, [28, 34, 48]);
    fill_rgb_rect(
        &mut rgb,
        w,
        h,
        0,
        h.saturating_sub(bot_h),
        w,
        h,
        [24, 30, 42],
    );
    // Simulated colored terminal spans across rows
    let row_step = (h / 32).max(2);
    for r in (top_h + 2..h.saturating_sub(bot_h + 2)).step_by(row_step) {
        let len = (w * (40 + (r * 17) % 55)) / 100;
        let color = match (r / row_step) % 4 {
            0 => [92, 168, 248],
            1 => [82, 210, 140],
            2 => [235, 190, 95],
            _ => [180, 188, 204],
        };
        fill_rgb_rect(&mut rgb, w, h, 6, r, len.min(w), (r + 2).min(h), color);
    }
    rgb
}

fn bench_acrylic_blur(c: &mut Criterion) {
    let dims: [(&str, u32, u32, f32); 2] = [("320x200", 320, 200, 4.0), ("640x400", 640, 400, 2.0)];
    let radii: [f32; 3] = [8.0, 18.0, 28.0];

    if !std::env::args().any(|a| a == "--list") {
        eprintln!("\n=== Acrylic Blur Allocation Report (pre/post comparison) ===");
        for (label, w, h, downscale) in dims {
            let rgb = synthetic_terminal_rgb(w, h);
            let mut scratch = AcrylicBlurScratch::new();
            let _ = scratch.build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, downscale, false);
            let (_, warm_allocs, warm_bytes) = measure_allocs(|| {
                scratch.build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, downscale, false)
            });
            let _ = scratch.build_vibrant_bgra_padded(w, h, &rgb, 18.0, downscale, false);
            let (_, bgra_allocs, bgra_bytes) = measure_allocs(|| {
                scratch
                    .build_vibrant_bgra_padded(w, h, &rgb, 18.0, downscale, false)
                    .map(<[u8]>::len)
            });
            let (_, cold_allocs, cold_bytes) = measure_allocs(|| {
                build_vibrant_backdrop_image_padded(w, h, &rgb, 18.0, downscale, false)
            });
            eprintln!(
                "{label:<8} warm_img: allocs={warm_allocs:>3} bytes={warm_bytes:>8} | zero_alloc_bgra: allocs={bgra_allocs:>2} bytes={bgra_bytes:>6} | cold_img: allocs={cold_allocs:>3} bytes={cold_bytes:>9}"
            );
        }
        let noise = acrylic_noise_image();
        let sz = noise.size(0);
        let noise_w = usize::try_from(i32::from(sz.width)).unwrap_or(0);
        let noise_h = usize::try_from(i32::from(sz.height)).unwrap_or(0);
        let noise_bytes = noise_w * noise_h * 4;
        eprintln!("acrylic_noise_image: {noise_w}x{noise_h} ({noise_bytes} B)");
        eprintln!("============================================================\n");
    }

    let mut group = c.benchmark_group("acrylic_blur");

    for (dim_label, w, h, downscale) in dims {
        let rgb = synthetic_terminal_rgb(w, h);
        group.throughput(Throughput::Elements(u64::from(w) * u64::from(h)));

        // Reused scratch producing padded BGRA RenderImage across blur radii 8 / 18 / 28.
        for radius in radii {
            let mut scratch = AcrylicBlurScratch::new();
            let _ =
                scratch.build_vibrant_backdrop_image_padded(w, h, &rgb, radius, downscale, false);
            let id = BenchmarkId::new(
                "vibrant_padded_reused_scratch",
                format!("{dim_label}_r{radius:.0}"),
            );
            group.bench_with_input(id, &rgb, |b, src| {
                b.iter(|| {
                    black_box(scratch.build_vibrant_backdrop_image_padded(
                        w,
                        h,
                        black_box(src),
                        black_box(radius),
                        downscale,
                        false,
                    ))
                });
            });
        }

        // Steady-state zero-alloc internal BGRA buffer vs cold per-call scratch allocation.
        let mut zero_alloc_scratch = AcrylicBlurScratch::new();
        let _ = zero_alloc_scratch.build_vibrant_bgra_padded(w, h, &rgb, 18.0, downscale, false);
        group.bench_with_input(
            BenchmarkId::new("vibrant_bgra_zero_alloc", format!("{dim_label}_r18")),
            &rgb,
            |b, src| {
                b.iter(|| {
                    let len = zero_alloc_scratch
                        .build_vibrant_bgra_padded(
                            w,
                            h,
                            black_box(src),
                            black_box(18.0),
                            downscale,
                            false,
                        )
                        .map(<[u8]>::len);
                    black_box(len)
                });
            },
        );

        group.bench_with_input(
            BenchmarkId::new("vibrant_padded_cold_alloc", format!("{dim_label}_r18")),
            &rgb,
            |b, src| {
                b.iter(|| {
                    black_box(build_vibrant_backdrop_image_padded(
                        w,
                        h,
                        black_box(src),
                        black_box(18.0),
                        downscale,
                        false,
                    ))
                });
            },
        );
    }

    // Raw RGB fill pipeline (background wash + chrome strips + 200 terminal spans at 640x400).
    let mut fill_scratch = AcrylicBlurScratch::new();
    let _ = fill_scratch.prepare_rgb(640, 400);
    group.throughput(Throughput::Elements(640 * 400));
    group.bench_function("rgb_fill_pipeline/640x400_200_rects", |b| {
        b.iter(|| {
            if let Some(rgb) = fill_scratch.prepare_rgb(640, 400) {
                fill_rgb_vertical_gradient(
                    rgb,
                    640,
                    400,
                    0,
                    0,
                    640,
                    400,
                    [18, 22, 32],
                    [11, 14, 21],
                );
                for i in 0..200usize {
                    let y0 = 20 + (i % 36) * 10;
                    let x0 = (i * 13) % 480;
                    fill_rgb_rect(rgb, 640, 400, x0, y0, x0 + 96, y0 + 6, [120, 175, 240]);
                }
                black_box(rgb[0]);
            }
        });
    });

    group.finish();
}

fn bench_acrylic_grain(c: &mut Criterion) {
    let mut group = c.benchmark_group("acrylic_grain");
    // Prime static OnceLock so steady-state hit cost is isolated.
    let _ = black_box(acrylic_noise_image());
    group.bench_function("noise_image_cached_hit", |b| {
        b.iter(|| black_box(acrylic_noise_image()));
    });
    group.finish();
}

struct AcrylicBenchView {
    kind: AcrylicSurfaceKind,
    theme: ComponentTheme,
}

impl Render for AcrylicBenchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().relative().child(
            div().w(px(520.0)).h(px(360.0)).relative().child(
                AcrylicBackdrop::new(self.kind, self.theme.modal_bg, &self.theme).radius(12.0),
            ),
        )
    }
}

fn bench_acrylic_paint_plan(c: &mut Criterion) {
    let dark_acrylic = ComponentTheme {
        acrylic_blur: true,
        blur_radius: 24.0,
        ..ComponentTheme::dark_default()
    };
    let dark_opaque = ComponentTheme {
        acrylic_blur: false,
        blur_radius: 0.0,
        ..ComponentTheme::dark_default()
    };
    let high_contrast = ComponentTheme {
        high_contrast: true,
        shadow_alpha: 0.0,
        acrylic_blur: false,
        blur_radius: 0.0,
        ..ComponentTheme::dark_default()
    };

    let ultra = MotionPolicy::ultra();
    let low_end = MotionPolicy::low_end();
    let off = MotionPolicy::instant();

    // Verify high-contrast zero-shadow invariant.
    for elev in [
        Elevation::Flat,
        Elevation::Control,
        Elevation::Popover,
        Elevation::Modal,
    ] {
        assert!(
            high_contrast.elevation_shadow(elev, &ultra).is_empty(),
            "high-contrast theme must emit 0 shadows for {elev:?}"
        );
    }

    let mut group = c.benchmark_group("acrylic_paint_plan");

    for (label, theme, policy) in [
        ("dark_ultra", dark_acrylic, ultra),
        ("dark_low_end", dark_acrylic, low_end),
        ("dark_off", dark_acrylic, off),
        ("high_contrast_ultra", high_contrast, ultra),
    ] {
        group.bench_function(BenchmarkId::new("shadow_plan_all_elevations", label), |b| {
            b.iter(|| {
                let s0 = theme.elevation_shadow(Elevation::Flat, black_box(&policy));
                let s1 = theme.elevation_shadow(Elevation::Control, black_box(&policy));
                let s2 = theme.elevation_shadow(Elevation::Popover, black_box(&policy));
                let s3 = theme.elevation_shadow(Elevation::Modal, black_box(&policy));
                let s4 = theme.control_shadow();
                let s5 = theme.thumb_shadow();
                black_box(s0.len() + s1.len() + s2.len() + s3.len() + s4.len() + s5.len())
            });
        });
    }

    // Headless GPUI render/prepaint/paint pass over AcrylicBackdrop across all surface kinds
    // with a live blurred backdrop layer installed in `WindowBackdropBlurMap`.
    let mut cx = TestAppContext::single();
    let sample_rgb = synthetic_terminal_rgb(640, 400);
    let blurred_img = build_vibrant_backdrop_image_padded(640, 400, &sample_rgb, 24.0, 2.0, false)
        .expect("valid synthetic blurred backdrop image");
    let window = cx.open_window(size(px(800.0), px(600.0)), |_, _| AcrylicBenchView {
        kind: AcrylicSurfaceKind::FloatingModal,
        theme: dark_acrylic,
    });
    let win_id = window.window_id();
    cx.update(|cx| {
        let mut map = WindowBackdropBlurMap::default();
        let _ = map.set_window_layer(
            win_id,
            BackdropBlurLayer {
                image: Some(Arc::clone(&blurred_img)),
                viewport_bounds: Bounds::new(point(px(-2.0), px(-2.0)), size(px(804.0), px(604.0))),
                blur_radius: 24.0,
            },
        );
        cx.set_global(map);
    });
    cx.run_until_parked();

    for (label, kind, theme) in [
        (
            "floating_modal",
            AcrylicSurfaceKind::FloatingModal,
            dark_acrylic,
        ),
        (
            "floating_popover",
            AcrylicSurfaceKind::FloatingPopover,
            dark_acrylic,
        ),
        (
            "docked_panel",
            AcrylicSurfaceKind::DockedPanel,
            dark_acrylic,
        ),
        (
            "card_surface",
            AcrylicSurfaceKind::CardSurface,
            dark_acrylic,
        ),
        (
            "opaque_disabled",
            AcrylicSurfaceKind::FloatingModal,
            dark_opaque,
        ),
    ] {
        let _ = window.update(&mut cx, |view, _, cx| {
            view.kind = kind;
            view.theme = theme;
            view.theme.modal_bg = rgba(0x151B25CC).into();
            cx.notify();
        });
        cx.run_until_parked();

        group.bench_function(BenchmarkId::new("backdrop_element_render", label), |b| {
            b.iter(|| {
                let _ = window.update(&mut cx, |_, _, cx| cx.notify());
                cx.run_until_parked();
            });
        });
    }

    cx.quit();
    group.finish();
}

criterion_group!(
    benches,
    bench_acrylic_blur,
    bench_acrylic_grain,
    bench_acrylic_paint_plan
);
criterion_main!(benches);
