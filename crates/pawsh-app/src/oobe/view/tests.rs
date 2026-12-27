use super::preview::PreviewPaletteBlend;
use super::*;
use crate::oobe::state::{OobeAppearanceMode, OobeLaunchConfig, OobeResult, OobeStep};
use gpui_kit::{WindowHandle, size};
use pawsh_core::{
    Locale, ThemePalette, ThemeTone, contrast_ratio, current_locale, set_global_locale,
};
use pawsh_ui::motion::{MotionPolicy, MotionPreset};
use pawsh_ui::theme_runtime::{
    ResolvedTheme, accent_foreground_rgb, rgb_to_hsla, swatch_dot_border,
};

type BoundsProbeMap = OobeBoundsProbeMap;

#[test]
fn accent_button_fg_meets_wcag_aa_across_core_light_and_dark_themes() {
    for tone in [ThemeTone::Dark, ThemeTone::Light] {
        let resolved = ResolvedTheme::core_default_for_tone(tone);
        let fg_rgb = accent_foreground_rgb(resolved.palette.colors.accent);
        let ratio = contrast_ratio(fg_rgb, resolved.palette.colors.accent);
        assert!(
            ratio >= 4.5,
            "accent button contrast too low for {tone:?}: {ratio:.2}"
        );
        assert_eq!(resolved.accent_fg, rgb_to_hsla(fg_rgb, 1.0));
    }
    // Bright OS yellow/cyan accents automatically select dark ink with >= 4.5:1 contrast.
    for bright in [RgbColor::from_u32(0xFFCC00), RgbColor::from_u32(0x22D3EE)] {
        let palette = ThemePalette::core_default().with_accent(bright);
        let resolved = ResolvedTheme::resolve(&palette, &pawsh_core::SurfaceStyle::core_opaque());
        assert_eq!(resolved.accent_fg, rgb_to_hsla(RgbColor::BLACK, 1.0));
        assert!(contrast_ratio(accent_foreground_rgb(bright), bright) >= 4.5);
    }
    const {
        assert!(OOBE_WINDOW_WIDTH >= OOBE_MIN_WIDTH);
        assert!(OOBE_WINDOW_HEIGHT >= OOBE_MIN_HEIGHT);
    }
}

#[test]
fn swatch_dot_border_boosts_contrast_for_light_and_dark_extremes() {
    let light = ResolvedTheme::core_default_for_tone(ThemeTone::Light);
    let dark = ResolvedTheme::core_default_for_tone(ThemeTone::Dark);

    let snow_on_light = swatch_dot_border(RgbColor::from_u32(0xFAFBFD), &light);
    let accent_on_light = swatch_dot_border(RgbColor::from_u32(0x2563EB), &light);
    assert!(snow_on_light.a > accent_on_light.a);

    let obsidian_on_dark = swatch_dot_border(RgbColor::from_u32(0x090B10), &dark);
    let accent_on_dark = swatch_dot_border(RgbColor::from_u32(0x60A5FA), &dark);
    assert!(obsidian_on_dark.a > accent_on_dark.a);
}

#[test]
fn preview_palette_blend_interpolates_smoothly_on_balanced_and_snaps_on_low_end() {
    let dark = ThemePalette::core_default();
    let light = ThemePalette::core_light_default();
    let t0 = Instant::now();

    let mut blend = PreviewPaletteBlend::settled(&dark);
    assert!(!blend.is_animating());

    // Balanced: smoothly interpolates Hsla between dark and light palettes.
    let balanced = MotionPolicy::balanced();
    blend.retarget(&light, &balanced, t0);
    assert!(blend.is_animating());
    let mid = blend.advance_to(t0 + Duration::from_millis(60));
    let dark_c = MiniTerminalColors::from_palette(&dark);
    let light_c = MiniTerminalColors::from_palette(&light);
    assert!(mid.term_bg.l > dark_c.term_bg.l && mid.term_bg.l < light_c.term_bg.l);

    let done = blend.advance_to(t0 + Duration::from_millis(500));
    assert!(!blend.is_animating());
    assert_eq!(done.term_bg, light_c.term_bg);

    // Low-End & Off: snap immediately with zero animation frames.
    for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
        blend.retarget(&dark, &policy, t0);
        assert!(!blend.is_animating());
        assert_eq!(blend.current.term_bg, dark_c.term_bg);
        blend.retarget(&light, &policy, t0);
        assert!(!blend.is_animating());
        assert_eq!(blend.current.term_bg, light_c.term_bg);
    }
}

#[gpui_kit::test]
fn oobe_window_view_renders_all_steps_transitions_motion_presets_and_exit_handoff(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::oobe::state::{default_theme_options, full_catalog_plugin_options};
    use pawsh_ui::motion::MotionSettings;

    let finished_results: Rc<RefCell<Vec<OobeResult>>> = Rc::new(RefCell::new(Vec::new()));
    let results_sink = Rc::clone(&finished_results);

    let launch = OobeLaunchConfig {
        initial_locale: Some(Locale::En),
        system_tone: ThemeTone::Dark,
        system_accent: Some(RgbColor::from_u32(0x38BDF8)),
        system_high_contrast: pawsh_core::SystemHighContrast::inactive(),
        initial_use_system_accent: false,
        themes: default_theme_options(),
        plugins: Some(full_catalog_plugin_options()),
        initial_cursor_blink_style: CursorBlinkStyle::Solid,
        initial_motion_settings: MotionSettings::from_preset(MotionPreset::Balanced),
        motion_plugin_enabled: true,
        core_reduce_motion: None,
        os_reduce_motion: false,
        ..OobeLaunchConfig::default()
    };

    let win = cx.open_window(size(px(OOBE_WINDOW_WIDTH), px(OOBE_WINDOW_HEIGHT)), {
        move |window, cx| {
            let sink = Rc::clone(&results_sink);
            let cb: OobeFinishCallback = Box::new(move |result, _window, _cx| {
                sink.borrow_mut().push(result);
            });
            OobeWindowView::new(launch, cb, window, cx)
        }
    });
    cx.run_until_parked();

    // 1. Initial Step 1 renders cleanly and syncs Balanced global MotionPolicy.
    let global_policy = cx.update(|cx| MotionPolicy::from_cx(cx));
    assert!(global_policy.enabled);
    assert!(global_policy.should_animate_oobe_slide());
    assert!(!cx.update(|cx| cx.reduce_motion()));

    // 2. Forward step transition (Language -> ThemeAndColors) mounts outgoing + incoming layers.
    win.update(cx, |view, _window, cx| {
        view.go_to_step(OobeStep::ThemeAndColors, cx);
        assert_eq!(view.state().step, OobeStep::ThemeAndColors);
        assert!(view.page_transition.is_transitioning());
        assert_eq!(view.page_transition.outgoing(), Some(&OobeStep::Language));
    })
    .unwrap();
    cx.run_until_parked();

    // Advance realistic GPUI animation frames past transition settle and verify Step 2 theme
    // switching blends smoothly.
    for _ in 0..45 {
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    win.update(cx, |view, _window, cx| {
        assert!(!view.page_transition.is_transitioning());
        assert!(view.page_transition.outgoing().is_none());
        let opposite_mode = if view.state().preview_tone() == ThemeTone::Light {
            OobeAppearanceMode::Dark
        } else {
            OobeAppearanceMode::Light
        };
        view.set_appearance_mode(opposite_mode, cx);
        assert!(view.preview_blend.is_animating());
        view.go_to_step(OobeStep::Plugins, cx);
    })
    .unwrap();
    cx.run_until_parked();

    // 3. Switch live to Low-End PC preset -> 30fps cap, fade-only (no horizontal slide).
    win.update(cx, |view, _window, cx| {
        view.set_motion_preset(MotionPreset::LowEnd, cx);
        assert_eq!(view.motion_policy().max_fps(), Some(30.0));
        assert!(!view.motion_policy().should_animate_oobe_slide());
        view.go_to_step(OobeStep::Ready, cx);
        assert!(view.page_transition.is_transitioning());
        assert_eq!(
            view.page_transition
                .incoming_offset(OOBE_STEP_SLIDE_PX, &view.motion_policy()),
            0.0
        );
    })
    .unwrap();
    cx.run_until_parked();

    // 4. Switch live to Off preset -> reduce_motion = true, instant step swap & zero new RAFs.
    win.update(cx, |view, _window, cx| {
        view.set_motion_preset(MotionPreset::Off, cx);
        assert!(!view.motion_policy().enabled);
        assert!(cx.reduce_motion());
    })
    .unwrap();
    cx.run_until_parked();
    // Drain any RAFs queued from the earlier Balanced frames, then transition under Off.
    let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    win.update(cx, |view, _window, cx| {
        view.go_to_step(OobeStep::ThemeAndColors, cx);
        assert!(!view.page_transition.is_transitioning());
        assert!(view.page_transition.outgoing().is_none());
    })
    .unwrap();
    cx.run_until_parked();
    let off_rafs = win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(
        off_rafs, 0,
        "Off preset must schedule zero animation frames"
    );

    // 5. Switch back to Balanced, reach Ready, and double-trigger finish -> exit handoff runs
    //    once without double-launching and persists updated MotionSettings.
    win.update(cx, |view, window, cx| {
        view.set_motion_preset(MotionPreset::Balanced, cx);
        view.go_to_step(OobeStep::Ready, cx);
        view.finish(false, window, cx);
        // Rapid double-click must be ignored by OobeExitGuard.
        view.finish(false, window, cx);
        view.finish(true, window, cx);
        assert!(view.exit_phase.is_some());
        assert!(view.exit_guard.is_exiting_or_done());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        finished_results.borrow().is_empty(),
        "finish callback waits for the 180ms Balanced exit handoff"
    );

    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    let results = finished_results.borrow();
    assert_eq!(
        results.len(),
        1,
        "double-launch guard must invoke callback once"
    );
    assert!(!results[0].skipped);
    assert_eq!(
        results[0].motion_settings.as_ref().map(|m| m.preset),
        Some(MotionPreset::Balanced)
    );
}

#[gpui_kit::test]
fn oobe_all_four_steps_layout_cleanly_at_default_and_min_sizes_in_en_and_zh(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::oobe::state::{default_theme_options, full_catalog_plugin_options};
    use pawsh_ui::motion::MotionSettings;

    let prev_locale = current_locale();

    for (win_w, win_h) in [
        (OOBE_WINDOW_WIDTH, OOBE_WINDOW_HEIGHT),
        (OOBE_MIN_WIDTH, OOBE_MIN_HEIGHT),
    ] {
        for locale in [Locale::En, Locale::ZhCn] {
            let probe: BoundsProbeMap = Rc::new(RefCell::new(HashMap::new()));
            let launch = OobeLaunchConfig {
                initial_locale: Some(locale),
                system_tone: ThemeTone::Dark,
                system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                system_high_contrast: pawsh_core::SystemHighContrast::inactive(),
                initial_use_system_accent: false,
                themes: default_theme_options(),
                plugins: Some(full_catalog_plugin_options()),
                initial_cursor_blink_style: CursorBlinkStyle::Solid,
                initial_motion_settings: MotionSettings::from_preset(MotionPreset::Off),
                motion_plugin_enabled: true,
                core_reduce_motion: None,
                os_reduce_motion: false,
                initial_cloud_sync_auto_sync: false,
                initial_cloud_sync_debounce_secs: crate::oobe::state::OOBE_AUTO_SYNC_DEFAULT_SECS,
            };
            let probe_for_view = Rc::clone(&probe);
            let win = cx.open_window(size(px(win_w), px(win_h)), move |window, cx| {
                let cb: OobeFinishCallback = Box::new(|_, _, _| {});
                let mut view = OobeWindowView::new(launch, cb, window, cx);
                view.attach_bounds_probe(probe_for_view);
                view
            });
            cx.run_until_parked();

            let draw_and_check =
                |step_label: &str,
                 win: &mut WindowHandle<OobeWindowView>,
                 cx: &mut gpui_kit::TestAppContext| {
                    probe.borrow_mut().clear();
                    cx.update_window((*win).into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                    let ctx_tag = format!("{step_label} @ {win_w}x{win_h} {locale:?}");
                    let map = probe.borrow();
                    let titlebar = map.get("titlebar").expect(&ctx_tag);
                    assert!(
                        (f32::from(titlebar.size.height) - OOBE_TITLEBAR_HEIGHT).abs() <= 1.5,
                        "{ctx_tag}: titlebar height mismatch {}",
                        f32::from(titlebar.size.height)
                    );
                    let footer = map.get("footer").expect(&ctx_tag);
                    assert!(
                        f32::from(footer.size.height) >= 54.0,
                        "{ctx_tag}: footer height collapsed {}",
                        f32::from(footer.size.height)
                    );
                };

            // Step 1: Language
            let mut win = win;
            win.update(cx, |view, window, cx| {
                view.set_locale(Some(locale), window, cx);
                view.go_to_step(OobeStep::Language, cx);
            })
            .unwrap();
            cx.run_until_parked();
            draw_and_check("step1", &mut win, cx);
            {
                let map = probe.borrow();
                let col = map["s1-column"];
                assert!(f32::from(col.size.width) <= 521.0);
                for key in ["s1-lang-auto", "s1-lang-en", "s1-lang-zh"] {
                    let b = map[key];
                    assert!(
                        f32::from(b.size.width) >= 360.0,
                        "step1 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(b.size.width)
                    );
                    assert!(
                        f32::from(b.size.height) <= 92.0,
                        "step1 {key} unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(b.size.height)
                    );
                }
            }

            // Step 2: Appearance (with customize disclosure expanded)
            win.update(cx, |view, _window, cx| {
                view.go_to_step(OobeStep::ThemeAndColors, cx);
                view.customize_appearance_open = true;
                cx.notify();
            })
            .unwrap();
            cx.run_until_parked();
            draw_and_check("step2", &mut win, cx);
            {
                let map = probe.borrow();
                let left = map["s2-left"];
                let preview = map["s2-preview"];
                assert!(
                    f32::from(left.size.width) >= 320.0,
                    "step2 left too narrow at {win_w}x{win_h} {locale:?}: {}",
                    f32::from(left.size.width)
                );
                assert!(
                    f32::from(preview.size.width) >= 240.0,
                    "step2 preview too narrow at {win_w}x{win_h} {locale:?}: {}",
                    f32::from(preview.size.width)
                );
                let right_edge = f32::from(preview.origin.x + preview.size.width);
                assert!(
                    right_edge <= win_w + 1.0,
                    "step2 preview overflows viewport at {win_w}x{win_h} {locale:?}: {right_edge}"
                );
                let t0 = map["s2-theme-0"];
                assert!(
                    f32::from(t0.size.width) >= 140.0,
                    "step2 theme card too narrow at {win_w}x{win_h} {locale:?}: {}",
                    f32::from(t0.size.width)
                );
            }

            // Step 3: Workspace Setup (with individual plugins expanded)
            win.update(cx, |view, _window, cx| {
                view.go_to_step(OobeStep::Plugins, cx);
                view.customize_plugins_open = true;
                cx.notify();
            })
            .unwrap();
            cx.run_until_parked();
            draw_and_check("step3", &mut win, cx);
            {
                let map = probe.borrow();
                for key in ["s3-profile-0", "s3-profile-1", "s3-profile-2"] {
                    let b = map[key];
                    assert!(
                        f32::from(b.size.width) >= 180.0,
                        "step3 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(b.size.width)
                    );
                }
                let p0 = map["s3-plugin-row-0"];
                assert!(
                    f32::from(p0.size.width) >= 400.0,
                    "step3 plugin row too narrow at {win_w}x{win_h} {locale:?}: {}",
                    f32::from(p0.size.width)
                );
                assert!(
                    f32::from(p0.size.height) <= 96.0,
                    "step3 plugin row unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                    f32::from(p0.size.height)
                );
            }

            // Step 4: Ready summary table
            win.update(cx, |view, _window, cx| {
                view.go_to_step(OobeStep::Ready, cx);
            })
            .unwrap();
            cx.run_until_parked();
            draw_and_check("step4", &mut win, cx);
            {
                let map = probe.borrow();
                let col = map["s4-column"];
                assert!(f32::from(col.size.width) <= 561.0);
                for key in [
                    "s4-row-lang",
                    "s4-row-theme",
                    "s4-row-features",
                    "s4-row-motion",
                ] {
                    let b = map[key];
                    assert!(
                        f32::from(b.size.width) >= 400.0,
                        "step4 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(b.size.width)
                    );
                    assert!(
                        f32::from(b.size.height) <= 68.0,
                        "step4 {key} unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(b.size.height)
                    );
                }
            }
        }
    }

    set_global_locale(prev_locale);
}
