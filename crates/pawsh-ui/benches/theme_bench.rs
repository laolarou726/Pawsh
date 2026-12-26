//! Pre-optimization & regression Criterion benchmarks for `pawsh-ui` theme resolution,
//! `ComponentTheme` derivation, `sync_gpui_kit_theme` memoization, high-contrast shadow
//! zero-allocation invariants, and window backdrop mapping.

#![allow(
    clippy::print_stderr,
    reason = "benchmark harness prints theme shadow verification diagnostics to stderr"
)]

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use gpui_kit::TestAppContext;
use pawsh_core::{BackdropMode, SurfaceStyle, SystemHighContrast, ThemePalette, ThemeTone};
use pawsh_motion::MotionPolicy;
use pawsh_ui::{
    Elevation, ResolvedTheme, SystemAppearance, UiExtensionRegistry, sync_gpui_kit_theme,
};
use std::hint::black_box;
use std::time::Duration;

fn bench_theme_resolve(c: &mut Criterion) {
    let dark_palette = ThemePalette::core_default();
    let light_palette = ThemePalette::core_light_default();
    let hc_dark_palette = ThemePalette::core_high_contrast_dark();
    let hc_light_palette = ThemePalette::core_high_contrast_light();
    let acrylic = SurfaceStyle::acrylic_default();
    let opaque = SurfaceStyle::core_opaque();

    let mut group = c.benchmark_group("theme_resolve");

    for (label, palette, style) in [
        ("dark_acrylic", &dark_palette, &acrylic),
        ("light_acrylic", &light_palette, &acrylic),
        ("dark_opaque", &dark_palette, &opaque),
        ("high_contrast_dark", &hc_dark_palette, &acrylic),
        ("high_contrast_light", &hc_light_palette, &acrylic),
    ] {
        group.bench_function(BenchmarkId::new("resolve", label), |b| {
            b.iter(|| black_box(ResolvedTheme::resolve(black_box(palette), black_box(style))));
        });
    }

    let base_dark = ResolvedTheme::resolve(&dark_palette, &acrylic);
    group.bench_function("with_ui_preferences/scale_150_compact", |b| {
        b.iter(|| black_box(base_dark.with_ui_preferences(black_box(1.5), black_box(true))));
    });

    let registry = UiExtensionRegistry::new();
    let appearances = [
        ("dark", SystemAppearance::dark()),
        (
            "light",
            SystemAppearance::new(
                ThemeTone::Light,
                None,
                SystemHighContrast::inactive(),
                false,
            ),
        ),
        (
            "high_contrast_dark",
            SystemAppearance::new(
                ThemeTone::Dark,
                None,
                SystemHighContrast::active_with_tone(Some(ThemeTone::Dark)),
                false,
            ),
        ),
    ];
    for (label, appearance) in appearances {
        group.bench_function(
            BenchmarkId::new("registry_resolve_appearance", label),
            |b| {
                b.iter(|| {
                    black_box(
                        registry.resolve_appearance_for_system_appearance(black_box(appearance)),
                    )
                });
            },
        );
    }

    group.finish();
}

fn bench_theme_kit_sync(c: &mut Criterion) {
    let dark = ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::acrylic_default(),
    );
    let light = ResolvedTheme::resolve(
        &ThemePalette::core_light_default(),
        &SurfaceStyle::acrylic_default(),
    );
    let ultra = MotionPolicy::ultra();
    let mut ultra_slow = ultra;
    ultra_slow.panel_duration = Duration::from_millis(320);

    let cx = TestAppContext::single();
    // Prime memoization slot before measuring hit vs miss.
    cx.update(|cx| sync_gpui_kit_theme(&dark, Some(ultra), cx));

    let mut group = c.benchmark_group("theme_kit_sync");

    group.bench_function("sync_gpui_kit_theme/cache_hit", |b| {
        b.iter(|| {
            cx.update(|cx| {
                sync_gpui_kit_theme(black_box(&dark), Some(black_box(ultra)), cx);
            });
        });
    });

    let mut flip = false;
    group.bench_function("sync_gpui_kit_theme/cache_miss_alternating", |b| {
        b.iter(|| {
            flip = !flip;
            let theme = if flip { &light } else { &dark };
            cx.update(|cx| {
                sync_gpui_kit_theme(black_box(theme), Some(black_box(ultra)), cx);
            });
        });
    });

    let mut slow_flip = false;
    group.bench_function("sync_gpui_kit_theme/panel_duration_only_miss", |b| {
        b.iter(|| {
            slow_flip = !slow_flip;
            let pol = if slow_flip { ultra_slow } else { ultra };
            cx.update(|cx| {
                sync_gpui_kit_theme(black_box(&dark), Some(black_box(pol)), cx);
            });
        });
    });

    cx.quit();
    group.finish();
}

fn bench_theme_shadows_and_chrome(c: &mut Criterion) {
    let dark_acrylic = ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::acrylic_default(),
    );
    let hc_dark = ResolvedTheme::resolve(
        &ThemePalette::core_high_contrast_dark(),
        &SurfaceStyle::acrylic_default(),
    );
    let hc_light = ResolvedTheme::resolve(
        &ThemePalette::core_high_contrast_light(),
        &SurfaceStyle::acrylic_default(),
    );

    let ultra = MotionPolicy::ultra();
    let low_end = MotionPolicy::low_end();
    let off = MotionPolicy::instant();

    // Assert high-contrast shadow count == 0 across all elevations & helpers.
    for (name, hc) in [("hc_dark", &hc_dark), ("hc_light", &hc_light)] {
        assert_eq!(
            hc.surface_style.backdrop_mode,
            BackdropMode::Opaque,
            "{name} must coerce backdrop_mode to Opaque"
        );
        let total = hc
            .components
            .elevation_shadow(Elevation::Flat, &ultra)
            .len()
            + hc.components
                .elevation_shadow(Elevation::Control, &ultra)
                .len()
            + hc.components
                .elevation_shadow(Elevation::Popover, &ultra)
                .len()
            + hc.components
                .elevation_shadow(Elevation::Modal, &ultra)
                .len()
            + hc.components.control_shadow().len()
            + hc.components.thumb_shadow().len()
            + hc.components.popover_shadow(&ultra).len()
            + hc.components.modal_shadow(&ultra).len();
        assert_eq!(total, 0, "{name} must allocate 0 BoxShadows");
    }

    if !std::env::args().any(|a| a == "--list") {
        let dark_ultra_modal = dark_acrylic.components.modal_shadow(&ultra).len();
        let dark_low_modal = dark_acrylic.components.modal_shadow(&low_end).len();
        eprintln!(
            "\n=== Theme Shadow Report ===\nhc_dark=0 hc_light=0 | dark_acrylic modal_shadows: ultra={dark_ultra_modal} low_end={dark_low_modal}\n"
        );
    }

    let mut group = c.benchmark_group("theme_shadows_and_chrome");

    group.bench_function("shadow_allocation/high_contrast_zero", |b| {
        b.iter(|| {
            let ct = black_box(&hc_dark.components);
            let total = ct.elevation_shadow(Elevation::Control, &ultra).len()
                + ct.elevation_shadow(Elevation::Popover, &ultra).len()
                + ct.elevation_shadow(Elevation::Modal, &ultra).len()
                + ct.control_shadow().len()
                + ct.thumb_shadow().len();
            black_box(total)
        });
    });

    for (label, policy) in [("ultra", ultra), ("low_end", low_end), ("off", off)] {
        group.bench_function(
            BenchmarkId::new("shadow_allocation_dark_acrylic", label),
            |b| {
                b.iter(|| {
                    let ct = black_box(&dark_acrylic.components);
                    let total = ct
                        .elevation_shadow(Elevation::Flat, black_box(&policy))
                        .len()
                        + ct.elevation_shadow(Elevation::Control, black_box(&policy))
                            .len()
                        + ct.elevation_shadow(Elevation::Popover, black_box(&policy))
                            .len()
                        + ct.elevation_shadow(Elevation::Modal, black_box(&policy))
                            .len();
                    black_box(total)
                });
            },
        );
    }

    // 100-tick opacity/blur slider drag sweep checking clamped style + DWM backdrop dedup.
    let base_style = SurfaceStyle::acrylic_default();
    group.bench_function("chrome/backdrop_appearance_100_slider_ticks", |b| {
        b.iter(|| {
            let mut last_key: Option<pawsh_ui::BackdropSurfaceKey> = None;
            let mut dwm_ipc_calls = 0usize;
            for tick in 0..100u32 {
                let mut style = base_style.clone();
                style.window_opacity = 0.50 + (tick as f32) * 0.005;
                style.blur_radius = 10.0 + (tick as f32) * 0.2;
                let clamped = style.clamped();
                let key = pawsh_ui::BackdropSurfaceKey {
                    mode: clamped.backdrop_mode,
                    is_light: false,
                    tier: pawsh_ui::BackdropQualityTier::Full,
                };
                if last_key != Some(key) {
                    let _plan = pawsh_ui::resolve_windows_backdrop_plan(
                        22_621,
                        key.mode,
                        key.tier,
                        key.is_light,
                    );
                    last_key = Some(key);
                    dwm_ipc_calls += 1;
                }
            }
            assert_eq!(dwm_ipc_calls, 1);
            black_box(dwm_ipc_calls)
        });
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_theme_resolve,
    bench_theme_kit_sync,
    bench_theme_shadows_and_chrome
);
criterion_main!(benches);
