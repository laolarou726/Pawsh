//! Standalone reusable GPUI 0.3 motion library (`pawsh-motion`).
//!
//! Zero application or domain coupling — depends strictly on `gpui` and `serde`.
//! Provides:
//! - Pure easing curves, cubic-bezier evaluation, and scalar/`Pixels`/`Hsla` interpolation (`easing`)
//! - Analytic velocity-preserving spring presets bridged to GPUI 0.3 `SpringConfig` (`spring`)
//! - Semantic duration & travel tokens (`tokens`)
//! - Low-end PC performance presets & granular serializable settings (`settings`)
//! - Runtime `Copy` + `gpui_kit::Global` [`MotionPolicy`] (`policy`)
//! - Cross-platform OS reduced-motion detection (`system`)
//! - Zero-relayout [`PrepaintMotionElement`] and retargetable per-`ElementId` [`MotionValueElement`] (`elements`)
//! - Ergonomic [`MotionExt`] transition presets (`presets`)
//! - Stateful [`PresenceController`], [`PresenceSlot`], [`PageTransitionController`],
//!   [`SpringValue`], [`StaggerGroup`], and [`FrameBudgetSampler`] (`controllers`)

pub mod controllers;
pub mod easing;
pub mod elements;
pub mod policy;
pub mod presets;
pub mod scroll;
pub mod settings;
pub mod spring;
pub mod system;
pub mod tokens;

pub use controllers::{
    FrameBudgetSampler, PageTransitionController, PresenceController, PresencePhase, PresenceSlot,
    SpringValue, StaggerGroup, StaggerTiming,
};
pub use easing::{
    EasingCurve, cubic_bezier, cubic_bezier_eval, ease_in_cubic, ease_in_out_cubic,
    ease_in_out_quart, ease_out_back_subtle, ease_out_cubic, ease_out_expo, ease_out_quart,
    ease_out_quint, lerp_f32, lerp_f32_clamped, lerp_hsla, lerp_px, linear,
};
pub use elements::{
    HoverMotionElement, MotionChannel, MotionValueElement, PrepaintMotionElement,
    schedule_frame_wake, with_hover_motion, with_hover_motion_cx, with_motion_value,
};
pub use policy::{
    CURSOR_BINARY_TICK, CURSOR_BREATHING_TICK, MotionPolicy, binary_cursor_blink,
    cursor_breathing_opacity,
};
pub use presets::{
    MotionExt, PopoverEdge, TransitionDirection, TransitionPreset, apply_transition_preset,
};
pub use scroll::{
    SMOOTH_SCROLL_POS_EPSILON_PX, SMOOTH_SCROLL_VEL_EPSILON_PX, SmoothScrollAxis,
    SmoothScrollElement, SmoothScrollExt,
};
pub use settings::{
    MAX_DURATION_SCALE, MAX_MAX_FPS, MIN_DURATION_SCALE, MIN_MAX_FPS, MotionPreset, MotionSettings,
    ReducedMotionMode,
};
pub use spring::{MAX_SPRING_DT_SECS, SpringPreset, SpringSpec};
pub use system::{
    detect_os_reduce_motion, parse_gnome_enable_animations, parse_kde_animation_duration_factor,
    parse_macos_reduce_motion, parse_windows_client_area_animation,
};
pub use tokens::MotionTokens;

#[cfg(test)]
mod gpui_tests {
    use super::*;
    use gpui_kit::{
        Bounds, Context, InputEvent, Pixels, Render, TestAppContext, Window, canvas, div, point,
        prelude::*, px, size,
    };
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    struct PrepaintOffsetTestView {
        offset: gpui_kit::Point<Pixels>,
        painted_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl Render for PrepaintOffsetTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let captured = Rc::clone(&self.painted_bounds);
            let probe = canvas(
                move |bounds, _window, _cx| {
                    *captured.borrow_mut() = Some(bounds);
                },
                |_bounds, (), _window, _cx| {},
            )
            .w(px(40.0))
            .h(px(20.0));

            div().size_full().child(probe.prepaint_clip(self.offset))
        }
    }

    #[gpui_kit::test]
    fn prepaint_motion_element_translates_without_mutating_layout(cx: &mut TestAppContext) {
        let painted = Rc::new(RefCell::new(None));
        let window = cx.open_window(size(px(200.0), px(120.0)), {
            let painted = Rc::clone(&painted);
            move |_, _| PrepaintOffsetTestView {
                offset: point(px(18.0), px(-6.0)),
                painted_bounds: painted,
            }
        });
        cx.run_until_parked();

        let bounds = painted
            .borrow()
            .expect("probe canvas should have prepainted");
        assert_eq!(bounds.origin, point(px(18.0), px(-6.0)));
        assert_eq!(bounds.size, size(px(40.0), px(20.0)));

        // Updating offset shifts painted origin directly with zero size change.
        window
            .update(cx, |view, _, cx| {
                view.offset = point(px(0.0), px(0.0));
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let settled = painted.borrow().unwrap();
        assert_eq!(settled.origin, point(px(0.0), px(0.0)));
        assert_eq!(settled.size, size(px(40.0), px(20.0)));
    }

    struct MotionValueTestView {
        target: f32,
        policy: MotionPolicy,
        recorded: Rc<RefCell<Vec<f32>>>,
    }

    impl Render for MotionValueTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let recorded = Rc::clone(&self.recorded);
            div().size_full().child(with_motion_value(
                "test-motion-scalar",
                div(),
                self.target,
                &self.policy,
                SpringPreset::Snappy,
                Duration::from_millis(160),
                move |el, val| {
                    recorded.borrow_mut().push(val);
                    el.opacity(val.clamp(0.0, 1.0))
                },
            ))
        }
    }

    #[gpui_kit::test]
    fn motion_value_element_retargets_with_spring_caps_fps_on_low_end_and_snaps_off(
        cx: &mut TestAppContext,
    ) {
        // 1. Ultra preset: spring animates across frames and preserves velocity on retarget.
        let recorded = Rc::new(RefCell::new(Vec::new()));
        let window = cx.open_window(size(px(100.0), px(100.0)), {
            let recorded = Rc::clone(&recorded);
            move |_, _| MotionValueTestView {
                target: 0.0,
                policy: MotionPolicy::ultra(),
                recorded,
            }
        });
        cx.run_until_parked();
        assert_eq!(*recorded.borrow(), vec![0.0]);

        window
            .update(cx, |v, _, cx| {
                v.target = 1.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();

        cx.executor().advance_clock(Duration::from_millis(40));
        let ran = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(ran > 0, "expected spring to request animation frame");
        cx.run_until_parked();

        let mid = *recorded.borrow().last().unwrap();
        assert!(mid > 0.05 && mid < 1.0, "expected mid-flight spring {mid}");

        // Retarget back to 0.0 while moving positive -> velocity briefly carries above `mid`.
        window
            .update(cx, |v, _, cx| {
                v.target = 0.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(4));
        let _ = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        let after_retarget = *recorded.borrow().last().unwrap();
        assert!(
            after_retarget >= mid,
            "expected preserved upward momentum: {after_retarget} vs {mid}"
        );

        // 2. Low-End preset: uses eased fallback with 30fps timer cap (no vsync RAF spam).
        let low_recorded = Rc::new(RefCell::new(Vec::new()));
        let low_window = cx.open_window(size(px(100.0), px(100.0)), {
            let low_recorded = Rc::clone(&low_recorded);
            move |_, _| MotionValueTestView {
                target: 0.0,
                policy: MotionPolicy::low_end(),
                recorded: low_recorded,
            }
        });
        cx.run_until_parked();

        low_window
            .update(cx, |v, _, cx| {
                v.target = 1.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        // Low-End uses timer-based max_fps instead of immediate RAF.
        let raf_count = low_window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            raf_count, 0,
            "max_fps cap should schedule timer, not vsync RAF"
        );

        cx.executor().advance_clock(Duration::from_millis(40));
        cx.run_until_parked();
        let low_mid = *low_recorded.borrow().last().unwrap();
        assert!(
            low_mid > 0.1 && low_mid < 1.0,
            "unexpected low-end mid {low_mid}"
        );

        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        assert!((*low_recorded.borrow().last().unwrap() - 1.0).abs() < 1e-3);

        // 3. Off / Instant preset: snaps on the same frame with zero frame requests.
        let off_recorded = Rc::new(RefCell::new(Vec::new()));
        let off_window = cx.open_window(size(px(100.0), px(100.0)), {
            let off_recorded = Rc::clone(&off_recorded);
            move |_, _| MotionValueTestView {
                target: 0.0,
                policy: MotionPolicy::instant(),
                recorded: off_recorded,
            }
        });
        cx.run_until_parked();

        off_window
            .update(cx, |v, _, cx| {
                v.target = 1.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(*off_recorded.borrow().last().unwrap(), 1.0);
        let off_raf = off_window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(off_raf, 0);
    }

    type ControllerSamples = Rc<RefCell<Vec<(f32, Option<&'static str>, Option<usize>)>>>;

    struct ControllersTestView {
        policy: MotionPolicy,
        presence: PresenceController,
        slot: PresenceSlot<&'static str>,
        pages: PageTransitionController<usize>,
        samples: ControllerSamples,
    }

    impl Render for ControllersTestView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = self.presence.tick_with_cx(window, cx, &self.policy, false);
            let _slot_p = self.slot.tick_with_cx(window, cx, &self.policy);
            let _page_p = self.pages.tick_with_cx(window, cx, &self.policy);
            self.samples.borrow_mut().push((
                p,
                self.slot.rendered().copied(),
                self.pages.outgoing().copied(),
            ));
            div().size_full()
        }
    }

    #[gpui_kit::test]
    fn controllers_step_deterministically_and_degrade_under_low_end_and_off(
        cx: &mut TestAppContext,
    ) {
        let samples = Rc::new(RefCell::new(Vec::new()));
        let policy = MotionPolicy::low_end();
        let window = cx.open_window(size(px(120.0), px(120.0)), {
            let samples = Rc::clone(&samples);
            move |_, _| ControllersTestView {
                policy,
                presence: PresenceController::new(false, &policy),
                slot: PresenceSlot::new(&policy),
                pages: PageTransitionController::new(0),
                samples,
            }
        });
        cx.run_until_parked();

        window
            .update(cx, |view, _, cx| {
                let now = cx.background_executor().now();
                view.presence.set_open_at(true, now);
                view.slot.set_target(Some("settings"), now, &view.policy);
                view.pages
                    .transition_to(1, TransitionDirection::Forward, &view.policy, now);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();

        // Low-End panel_animations == false => presence snaps immediately to 1.0,
        // while overlay slot and page transition remain in flight with 30fps timers.
        let (p_now, slot_now, outgoing_now) = *samples.borrow().last().unwrap();
        assert_eq!(p_now, 1.0);
        assert_eq!(slot_now, Some("settings"));
        assert_eq!(outgoing_now, Some(0));

        // Advance timer past Low-End durations; page settles and drops outgoing layer.
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        let (_, _, outgoing_after) = *samples.borrow().last().unwrap();
        assert_eq!(outgoing_after, None);

        // Dismiss overlay slot under Low-End -> stays mounted while exiting, then unmounts.
        window
            .update(cx, |view, _, cx| {
                let now = cx.background_executor().now();
                view.slot.set_target(None, now, &view.policy);
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(samples.borrow().last().unwrap().1, Some("settings"));

        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        assert_eq!(samples.borrow().last().unwrap().1, None);
    }

    struct GlobalMotionExtView {
        step_epoch: u64,
    }

    impl Render for GlobalMotionExtView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let policy = MotionPolicy::from_cx(cx);
            div()
                .size_full()
                .child(div().w(px(60.0)).h(px(20.0)).motion_enter(
                    ("page-enter", self.step_epoch),
                    &policy,
                    TransitionPreset::PageEnter {
                        direction: TransitionDirection::Forward,
                    },
                ))
                .child(div().w(px(60.0)).h(px(20.0)).motion_stagger(
                    ("stagger-item", self.step_epoch),
                    &policy,
                    2,
                    10.0,
                ))
        }
    }

    #[gpui_kit::test]
    fn global_motion_policy_and_motion_ext_honor_reduce_motion(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(MotionPolicy::ultra());
            assert!(MotionPolicy::from_cx(cx).enabled);
            assert!(MotionPolicy::from_cx(cx).allows_springs());
        });

        let window = cx.open_window(size(px(160.0), px(120.0)), |_, _| GlobalMotionExtView {
            step_epoch: 1,
        });
        cx.run_until_parked();

        // Ultra policy schedules animation frames for MotionExt transitions.
        let active_frames = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(
            active_frames > 0,
            "expected active frames under Ultra policy"
        );
        cx.run_until_parked();

        // Global reduce_motion forces MotionPolicy::from_cx -> instant and 0 frames on new mounts.
        cx.update(|cx| {
            cx.set_reduce_motion(true);
            assert!(!MotionPolicy::from_cx(cx).enabled);
            assert!(MotionPolicy::from_cx(cx).effective_reduced_motion());
        });
        window
            .update(cx, |view, _, cx| {
                view.step_epoch = 2;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        // Drain any RAF callbacks queued before `set_reduce_motion(true)`, then verify 0 new frames.
        let _ = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        let reduced_frames = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            reduced_frames, 0,
            "expected zero frames under reduce_motion"
        );

        // Fresh window opened while reduce_motion is active schedules 0 frames from mount.
        let fresh_window = cx.open_window(size(px(160.0), px(120.0)), |_, _| GlobalMotionExtView {
            step_epoch: 1,
        });
        cx.run_until_parked();
        let fresh_frames = fresh_window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            fresh_frames, 0,
            "fresh reduced-motion window should schedule 0 frames"
        );
    }

    struct HoverMotionTestView {
        enabled: bool,
        policy: MotionPolicy,
        recorded: Rc<RefCell<Vec<f32>>>,
    }

    impl Render for HoverMotionTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let recorded = Rc::clone(&self.recorded);
            div()
                .size_full()
                .relative()
                .child(
                    div()
                        .absolute()
                        .left(px(20.0))
                        .top(px(20.0))
                        .child(with_hover_motion(
                            "test-hover-scalar",
                            self.enabled,
                            &self.policy,
                            move |t| {
                                recorded.borrow_mut().push(t);
                                div().w(px(60.0)).h(px(30.0)).opacity(t.clamp(0.0, 1.0))
                            },
                        )),
                )
        }
    }

    #[gpui_kit::test]
    fn hover_motion_animates_enter_exit_retarget_and_mouse_exit(cx: &mut TestAppContext) {
        use gpui_kit::MouseExitEvent;

        let recorded = Rc::new(RefCell::new(Vec::new()));
        let window = cx.open_window(size(px(200.0), px(120.0)), {
            let recorded = Rc::clone(&recorded);
            move |_, _| HoverMotionTestView {
                enabled: true,
                policy: MotionPolicy::ultra(),
                recorded,
            }
        });
        cx.run_until_parked();
        assert_eq!(*recorded.borrow().last().unwrap(), 0.0);

        // Move pointer into element bounds (20..80, 20..50).
        window
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();

        cx.executor().advance_clock(Duration::from_millis(40));
        let ran = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(ran > 0, "expected hover-in transition frame");
        cx.run_until_parked();
        let mid_in = *recorded.borrow().last().unwrap();
        assert!(
            mid_in > 0.05 && mid_in < 0.99,
            "expected mid-flight hover-in {mid_in}"
        );

        // Reverse mid-flight by leaving bounds -> smoothly returns to 0.0.
        window
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(150.0), px(90.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(250));
        for _ in 0..8 {
            let r = window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            if r == 0 {
                break;
            }
        }
        assert!(
            *recorded.borrow().last().unwrap() <= 0.005,
            "expected hover to settle back to 0.0, got {}",
            recorded.borrow().last().unwrap()
        );

        // Hover again and settle to 1.0, then dispatch MouseExitEvent -> smoothly returns to 0.0.
        window
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(250));
        for _ in 0..8 {
            let r = window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            if r == 0 {
                break;
            }
        }
        assert!(
            *recorded.borrow().last().unwrap() >= 0.995,
            "expected hover to settle at 1.0, got {}",
            recorded.borrow().last().unwrap()
        );

        window
            .update(cx, |_, window, cx| {
                window.dispatch_event(
                    MouseExitEvent {
                        position: point(px(40.0), px(30.0)),
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(40));
        let exit_ran = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(exit_ran > 0, "expected MouseExitEvent to animate hover out");
        cx.run_until_parked();
        let mid_out = *recorded.borrow().last().unwrap();
        assert!(
            mid_out > 0.0 && mid_out < 0.99,
            "expected mid-flight hover-out {mid_out}"
        );
    }

    #[gpui_kit::test]
    fn hover_motion_skips_capture_listeners_on_low_end_off_and_reduce_motion_and_throttles_max_fps(
        cx: &mut TestAppContext,
    ) {
        // LowEnd, Minimal, and Off disable control_transitions -> zero global capture mouse
        // listeners installed, zero view re-renders on MouseMove, and zero RAF frames.
        for policy in [
            MotionPolicy::low_end(),
            MotionPolicy::minimal(),
            MotionPolicy::instant(),
        ] {
            elements::reset_hover_capture_listener_installs();
            let recorded = Rc::new(RefCell::new(Vec::new()));
            let window = cx.open_window(size(px(200.0), px(120.0)), {
                let recorded = Rc::clone(&recorded);
                move |_, _| HoverMotionTestView {
                    enabled: true,
                    policy,
                    recorded,
                }
            });
            cx.run_until_parked();
            assert_eq!(
                elements::hover_capture_listener_installs(),
                0,
                "{:?} must install 0 global hover capture listeners",
                policy.preset
            );
            let initial_renders = recorded.borrow().len();
            assert_eq!(*recorded.borrow().last().unwrap(), 0.0);

            window
                .update(cx, |_, window, cx| {
                    window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
                })
                .unwrap();
            cx.run_until_parked();
            assert_eq!(
                recorded.borrow().len(),
                initial_renders,
                "{:?} must not trigger full-view re-render on hover sweep",
                policy.preset
            );
            let raf = window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            assert_eq!(raf, 0);
        }

        // Disabled hover installs 0 listeners and stays at 0.0 even when pointer is inside bounds.
        elements::reset_hover_capture_listener_installs();
        let disabled_rec = Rc::new(RefCell::new(Vec::new()));
        let disabled_win = cx.open_window(size(px(200.0), px(120.0)), {
            let disabled_rec = Rc::clone(&disabled_rec);
            move |_, _| HoverMotionTestView {
                enabled: false,
                policy: MotionPolicy::ultra(),
                recorded: disabled_rec,
            }
        });
        cx.run_until_parked();
        assert_eq!(elements::hover_capture_listener_installs(), 0);
        disabled_win
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(*disabled_rec.borrow().last().unwrap(), 0.0);

        // Custom capped policy: control_transitions=true, max_fps=30 -> timer wakeup, not vsync RAF.
        let mut capped = MotionPolicy::ultra();
        capped.max_fps = Some(30.0);
        let capped_rec = Rc::new(RefCell::new(Vec::new()));
        let capped_win = cx.open_window(size(px(200.0), px(120.0)), {
            let capped_rec = Rc::clone(&capped_rec);
            move |_, _| HoverMotionTestView {
                enabled: true,
                policy: capped,
                recorded: capped_rec,
            }
        });
        cx.run_until_parked();
        capped_win
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();
        let vsync_raf = capped_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            vsync_raf, 0,
            "max_fps cap should schedule timer, not vsync RAF"
        );
        cx.executor().advance_clock(Duration::from_millis(45));
        cx.run_until_parked();
        let capped_mid = *capped_rec.borrow().last().unwrap();
        assert!(
            capped_mid > 0.05 && capped_mid < 1.0,
            "expected timer-driven hover mid value {capped_mid}"
        );

        // Global reduce_motion also takes the zero-listener fast path with 0 frames.
        cx.update(|cx| cx.set_reduce_motion(true));
        elements::reset_hover_capture_listener_installs();
        let rm_rec = Rc::new(RefCell::new(Vec::new()));
        let rm_win = cx.open_window(size(px(200.0), px(120.0)), {
            let rm_rec = Rc::clone(&rm_rec);
            move |_, _| HoverMotionTestView {
                enabled: true,
                policy: MotionPolicy::ultra(),
                recorded: rm_rec,
            }
        });
        cx.run_until_parked();
        assert_eq!(elements::hover_capture_listener_installs(), 0);
        rm_win
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(point(px(40.0), px(30.0)), cx);
            })
            .unwrap();
        cx.run_until_parked();
        let rm_raf = rm_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(rm_raf, 0);
    }
}
