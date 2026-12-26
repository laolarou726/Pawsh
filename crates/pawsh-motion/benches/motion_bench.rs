//! Pre-optimization & regression Criterion benchmarks for `pawsh-motion`:
//! batched analytic spring integration, `SpringValue` / `PresenceController` stepping across
//! presets (`Ultra`, `Balanced`, `LowEnd`, `Minimal`, `Off`), `MotionPolicy` gating, and
//! headless 44-control `HoverMotionElement` mouse-sweep overhead.

#![allow(
    clippy::print_stderr,
    reason = "benchmark harness prints hover motion RAF diagnostics to stderr"
)]

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use gpui_kit::{
    Context, Render, SpringState, TestAppContext, Window, div, point, prelude::*, px, size,
};
use pawsh_motion::{
    MotionPolicy, MotionPreset, MotionSettings, PresenceController, SpringPreset, SpringValue,
    with_hover_motion,
};
use std::hint::black_box;
use std::time::{Duration, Instant};

fn bench_motion_spring(c: &mut Criterion) {
    let mut group = c.benchmark_group("motion_spring");
    let dt = 1.0_f32 / 60.0;

    for count in [10usize, 50usize] {
        let specs: Vec<_> = (0..count)
            .map(|i| SpringPreset::ALL[i % SpringPreset::ALL.len()].spec())
            .collect();
        let initial_states = vec![
            SpringState {
                position: 0.15,
                velocity: 1.2,
            };
            count
        ];

        group.bench_function(
            BenchmarkId::new("spring_step_batch", format!("{count}_controls")),
            |b| {
                let mut states = initial_states.clone();
                b.iter(|| {
                    let mut settled = 0usize;
                    for (st, spec) in states.iter_mut().zip(specs.iter()) {
                        let next = spec.step(black_box(*st), black_box(1.0), dt);
                        if spec.is_settled(next, 1.0, 0.002) {
                            settled += 1;
                            *st = SpringState {
                                position: 0.0,
                                velocity: 0.0,
                            };
                        } else {
                            *st = next;
                        }
                    }
                    black_box(settled)
                });
            },
        );
    }

    let presets = [
        ("ultra", MotionPolicy::ultra()),
        ("low_end", MotionPolicy::low_end()),
        ("off", MotionPolicy::instant()),
    ];
    let frame_step = Duration::from_micros(16_667);

    for count in [10usize, 50usize] {
        for (preset_label, policy) in presets {
            let t0 = Instant::now();
            let mut values: Vec<SpringValue> = (0..count)
                .map(|i| {
                    let mut v =
                        SpringValue::new(0.0, SpringPreset::ALL[i % SpringPreset::ALL.len()]);
                    v.set_target(1.0, &policy, t0);
                    v
                })
                .collect();
            let mut now = t0;
            let mut toggle = true;

            group.bench_function(
                BenchmarkId::new(
                    format!("spring_value_advance_{count}"),
                    preset_label,
                ),
                |b| {
                    b.iter(|| {
                        now += frame_step;
                        toggle = !toggle;
                        let target = if toggle { 1.0 } else { 0.0 };
                        let mut sum = 0.0_f32;
                        for v in &mut values {
                            v.set_target(target, black_box(&policy), now);
                            sum += v.advance_to(now + frame_step, black_box(&policy));
                        }
                        black_box(sum)
                    });
                },
            );

            let mut controllers: Vec<PresenceController> = (0..count)
                .map(|_| {
                    let mut ctrl = PresenceController::for_overlay(false, &policy);
                    ctrl.set_open_at(true, t0);
                    ctrl
                })
                .collect();
            let mut p_now = t0;
            let mut open = true;

            group.bench_function(
                BenchmarkId::new(
                    format!("presence_advance_{count}"),
                    preset_label,
                ),
                |b| {
                    b.iter(|| {
                        p_now += frame_step;
                        open = !open;
                        let mut active = 0usize;
                        for ctrl in &mut controllers {
                            ctrl.set_open_at(open, p_now);
                            ctrl.advance_to(p_now + frame_step);
                            if ctrl.is_animating() {
                                active += 1;
                            }
                        }
                        black_box(active)
                    });
                },
            );
        }
    }

    group.finish();
}

fn bench_motion_policy(c: &mut Criterion) {
    let mut group = c.benchmark_group("motion_policy");

    for (label, preset, os_reduce) in [
        ("ultra", MotionPreset::Ultra, false),
        ("balanced", MotionPreset::Balanced, false),
        ("low_end", MotionPreset::LowEnd, false),
        ("minimal", MotionPreset::Minimal, false),
        ("off", MotionPreset::Off, false),
        ("os_reduce_motion", MotionPreset::Ultra, true),
    ] {
        let settings = MotionSettings::from_preset(preset);
        group.bench_function(BenchmarkId::new("from_settings", label), |b| {
            b.iter(|| {
                black_box(MotionPolicy::from_settings(
                    black_box(&settings),
                    black_box(os_reduce),
                ))
            });
        });
    }

    for (label, policy) in [
        ("ultra", MotionPolicy::ultra()),
        ("balanced", MotionPolicy::balanced()),
        ("low_end", MotionPolicy::low_end()),
        ("minimal", MotionPolicy::minimal()),
        ("off", MotionPolicy::instant()),
    ] {
        group.bench_function(BenchmarkId::new("capability_gates", label), |b| {
            b.iter(|| {
                let p = black_box(&policy);
                let flags = u32::from(p.should_animate_control())
                    + u32::from(p.should_animate_page())
                    + u32::from(p.should_animate_overlay())
                    + u32::from(p.should_animate_panel())
                    + u32::from(p.allows_springs())
                    + u32::from(p.allows_smooth_scrolling())
                    + u32::from(p.allows_stagger())
                    + u32::from(p.allows_animated_shadows())
                    + u32::from(p.allows_smooth_cursor())
                    + u32::from(p.frame_interval().is_some());
                let cursor = p.cursor_opacity_at(black_box(0.42), false);
                let delay = p.stagger_delay(black_box(5));
                black_box((flags, cursor, delay))
            });
        });
    }

    group.finish();
}

const HOVER_CONTROL_COUNT: usize = 44;

struct HoverSweepBenchView {
    policy: MotionPolicy,
}

impl Render for HoverSweepBenchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full().flex().flex_wrap().gap(px(4.0)).p(px(8.0));
        for i in 0..HOVER_CONTROL_COUNT {
            root = root.child(with_hover_motion(
                ("bench-hover-ctrl", i),
                true,
                &self.policy,
                |t| div().w(px(36.0)).h(px(22.0)).opacity(0.6 + 0.4 * t),
            ));
        }
        root
    }
}

fn bench_motion_hover_sweep(c: &mut Criterion) {
    let mut cx = TestAppContext::single();
    let window = cx.open_window(size(px(520.0), px(240.0)), |_, _| HoverSweepBenchView {
        policy: MotionPolicy::ultra(),
    });
    cx.run_until_parked();

    let sweep_points = [
        point(px(24.0), px(18.0)),
        point(px(64.0), px(18.0)),
        point(px(104.0), px(18.0)),
        point(px(144.0), px(18.0)),
        point(px(24.0), px(44.0)),
        point(px(64.0), px(44.0)),
        point(px(500.0), px(220.0)),
    ];

    if !std::env::args().any(|a| a == "--list") {
        eprintln!("\n=== HoverMotion 44-Control Sweep Diagnostic ===");
        for (label, policy) in [
            ("ultra", MotionPolicy::ultra()),
            ("low_end", MotionPolicy::low_end()),
            ("off", MotionPolicy::instant()),
        ] {
            let _ = window.update(&mut cx, |view, _, cx| {
                view.policy = policy;
                cx.notify();
            });
            cx.run_until_parked();
            let mut raf_callbacks = 0usize;
            for &pt in &sweep_points {
                let _ = window.update(&mut cx, |_, win, cx| {
                    win.simulate_mouse_move(pt, cx);
                });
                cx.run_until_parked();
                if let Ok(n) = window.update(&mut cx, |_, win, cx| win.simulate_next_frame(cx)) {
                    raf_callbacks += n;
                }
                cx.run_until_parked();
            }
            eprintln!("hover_44_controls/{label:<8} immediate_raf_callbacks={raf_callbacks}");
        }
        eprintln!("===============================================\n");
    }

    let mut group = c.benchmark_group("motion_hover_sweep");
    for (label, policy) in [
        ("ultra", MotionPolicy::ultra()),
        ("low_end", MotionPolicy::low_end()),
        ("off", MotionPolicy::instant()),
    ] {
        let _ = window.update(&mut cx, |view, _, cx| {
            view.policy = policy;
            cx.notify();
        });
        cx.run_until_parked();

        let mut step = 0usize;
        group.bench_function(BenchmarkId::new("44_controls_mouse_move", label), |b| {
            b.iter(|| {
                let pt = sweep_points[step % sweep_points.len()];
                step = step.wrapping_add(1);
                let _ = window.update(&mut cx, |_, win, cx| {
                    win.simulate_mouse_move(black_box(pt), cx);
                });
                cx.run_until_parked();
            });
        });
    }

    cx.quit();
    group.finish();
}

criterion_group!(
    benches,
    bench_motion_spring,
    bench_motion_policy,
    bench_motion_hover_sweep
);
criterion_main!(benches);
