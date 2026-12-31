#[cfg(target_os = "windows")]
use super::platform_chrome::NotifyIconDataW;
use super::platform_chrome::{
    TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
    WindowsTaskbarProgressOp, plan_windows_taskbar_progress_ops,
};
use super::*;
use pawsh_config::{AudioBellMode, QuakeEdge, QuakeSettings};
use pawsh_plugin_api::{TerminalProgressState, TerminalProgressUpdate};
use std::time::{Duration, Instant};

#[test]
fn quake_bounds_computes_all_four_screen_edges_accurately() {
    let display = Bounds::new(point(px(100.0), px(50.0)), size(px(1600.0), px(1000.0)));

    let top = compute_quake_bounds(
        display,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Top,
            height_percent: 40,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(f32::from(top.origin.x), 100.0);
    assert_eq!(f32::from(top.origin.y), 50.0);
    assert_eq!(f32::from(top.size.width), 1600.0);
    assert_eq!(f32::from(top.size.height), 400.0);

    let bottom = compute_quake_bounds(
        display,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Bottom,
            height_percent: 30,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(f32::from(bottom.origin.y), 750.0);
    assert_eq!(f32::from(bottom.size.height), 300.0);

    let left = compute_quake_bounds(
        display,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Left,
            height_percent: 50,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(f32::from(left.origin.x), 100.0);
    assert_eq!(f32::from(left.size.width), 800.0);
    assert_eq!(f32::from(left.size.height), 1000.0);

    let right = compute_quake_bounds(
        display,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Right,
            height_percent: 25,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(f32::from(right.origin.x), 1300.0);
    assert_eq!(f32::from(right.size.width), 400.0);
    assert_eq!(f32::from(right.size.height), 1000.0);
}

#[test]
fn physical_quake_rect_handles_secondary_negative_and_hidpi_monitors() {
    // Secondary monitor to the left of primary with negative X origin at 150% DPI.
    let top = compute_physical_quake_rect(
        -2560,
        0,
        0,
        1380,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Top,
            height_percent: 40,
            ..QuakeSettings::default()
        },
        1.5,
    );
    assert_eq!(top, (-2560, 0, 2560, 552));

    let bottom = compute_physical_quake_rect(
        1920,
        0,
        5760,
        2100,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Bottom,
            height_percent: 30,
            ..QuakeSettings::default()
        },
        2.0,
    );
    assert_eq!(bottom, (1920, 1470, 3840, 630));

    let right = compute_physical_quake_rect(
        0,
        0,
        1920,
        1040,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Right,
            height_percent: 50,
            ..QuakeSettings::default()
        },
        1.0,
    );
    assert_eq!(right, (960, 0, 960, 1040));
}

#[test]
fn macos_quake_nsrect_uses_bottom_left_appkit_coordinates() {
    // Visible frame with 70px bottom Dock and 25px top menu bar on 1512x982 display.
    let top = compute_macos_quake_nsrect(
        0.0,
        70.0,
        1512.0,
        887.0,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Top,
            height_percent: 40,
            ..QuakeSettings::default()
        },
    );
    // h = round(887 * 0.4) = 355; top origin y = 70 + 887 - 355 = 602.
    assert_eq!(top, (0.0, 602.0, 1512.0, 355.0));

    let bottom = compute_macos_quake_nsrect(
        0.0,
        70.0,
        1512.0,
        887.0,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Bottom,
            height_percent: 30,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(bottom, (0.0, 70.0, 1512.0, 266.0));

    let right = compute_macos_quake_nsrect(
        1512.0,
        0.0,
        2560.0,
        1415.0,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Right,
            height_percent: 25,
            ..QuakeSettings::default()
        },
    );
    assert_eq!(right, (1512.0 + 1920.0, 0.0, 640.0, 1415.0));
}

#[test]
fn quake_bounds_support_centered_width_and_edge_margin_with_safe_clamping() {
    let display = Bounds::new(point(px(0.0), px(0.0)), size(px(1600.0), px(1000.0)));
    let cfg = QuakeSettings {
        enabled: true,
        edge: QuakeEdge::Top,
        height_percent: 50,
        width_percent: 75,
        edge_margin_px: 20,
        ..QuakeSettings::default()
    };
    let top = compute_quake_bounds(display, &cfg);
    // Inset display: x=20, y=20, w=1560, h=960 -> 75% w=1170, 50% h=480, centered x=20+195=215
    assert_eq!(f32::from(top.origin.x), 215.0);
    assert_eq!(f32::from(top.origin.y), 20.0);
    assert_eq!(f32::from(top.size.width), 1170.0);
    assert_eq!(f32::from(top.size.height), 480.0);

    let right = compute_quake_bounds(
        display,
        &QuakeSettings {
            edge: QuakeEdge::Right,
            ..cfg.clone()
        },
    );
    // w=round(1560*0.5)=780, h=round(960*0.75)=720, y=20+120=140, x=20+1560-780=800
    assert_eq!(f32::from(right.origin.x), 800.0);
    assert_eq!(f32::from(right.origin.y), 140.0);
    assert_eq!(f32::from(right.size.width), 780.0);
    assert_eq!(f32::from(right.size.height), 720.0);

    // Physical HiDPI 2x scaling for margins and centered width.
    let phys = compute_physical_quake_rect(0, 0, 2000, 1000, &cfg, 2.0);
    // margin = 40px -> inset 1920x920 -> w=1440, h=460, x=40+240=280, y=40
    assert_eq!(phys, (280, 40, 1440, 460));

    // AppKit bottom-left origin coordinates.
    let mac = compute_macos_quake_nsrect(0.0, 50.0, 1600.0, 1000.0, &cfg);
    // inset x0=20, y0=70, dw=1560, dh=960 -> w=1170, h=480, x=215, y=70+960-480=550
    assert_eq!(mac, (215.0, 550.0, 1170.0, 480.0));

    // Tiny display safely clamps margin so visor never shrinks below minimum usable dimensions.
    let tiny = Bounds::new(point(px(0.0), px(0.0)), size(px(340.0), px(200.0)));
    let tiny_rect = compute_quake_bounds(
        tiny,
        &QuakeSettings {
            enabled: true,
            edge: QuakeEdge::Bottom,
            height_percent: 100,
            width_percent: 100,
            edge_margin_px: 48,
            ..QuakeSettings::default()
        },
    );
    assert!(f32::from(tiny_rect.size.width) >= QUAKE_MIN_LOGICAL_WIDTH);
    assert!(f32::from(tiny_rect.size.height) >= QUAKE_MIN_LOGICAL_HEIGHT);
}

#[test]
fn quake_controller_grace_and_toggle_debounce_guard_transient_events() {
    let mut ctrl = QuakeWindowController::new(true);
    let t0 = Instant::now();
    assert_eq!(ctrl.remaining_show_grace(t0), None);
    ctrl.mark_shown(t0);
    assert!(ctrl.visible);
    assert!(ctrl.is_within_show_grace(t0 + Duration::from_millis(200)));
    assert_eq!(
        ctrl.remaining_show_grace(t0 + Duration::from_millis(200)),
        Some(Duration::from_millis(200))
    );
    assert!(!ctrl.is_within_show_grace(t0 + Duration::from_millis(450)));
    assert_eq!(
        ctrl.remaining_show_grace(t0 + Duration::from_millis(450)),
        None
    );

    assert!(!ctrl.should_debounce_toggle(t0));
    assert!(ctrl.should_debounce_toggle(t0 + Duration::from_millis(20)));
    assert!(!ctrl.should_debounce_toggle(t0 + Duration::from_millis(100)));
}

#[test]
fn audio_bell_off_is_zero_cost_noop() {
    play_audio_bell(&AudioBellMode::Off);
}

#[test]
fn macos_window_level_maps_always_on_top_to_appkit_levels() {
    assert_eq!(macos_window_level(false), MACOS_NORMAL_WINDOW_LEVEL);
    assert_eq!(macos_window_level(false), 0);
    assert_eq!(macos_window_level(true), MACOS_FLOATING_WINDOW_LEVEL);
    assert_eq!(macos_window_level(true), 3);
}

#[cfg(target_os = "windows")]
#[test]
fn notify_icon_data_v1_size_matches_win32_abi() {
    #[cfg(target_pointer_width = "64")]
    assert_eq!(size_of::<NotifyIconDataW>(), 168);
    #[cfg(target_pointer_width = "32")]
    assert_eq!(size_of::<NotifyIconDataW>(), 152);
}

#[test]
fn windows_taskbar_progress_ops_enforce_win32_state_value_contract() {
    // Hidden emits ONLY TBPF_NOPROGRESS (never SetProgressValue).
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate::hidden()).as_slice(),
        &[WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS)]
    );
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Hidden,
            progress: Some(50),
        })
        .as_slice(),
        &[WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS)]
    );

    // Indeterminate resets via TBPF_NOPROGRESS before TBPF_INDETERMINATE and never calls SetValue.
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Indeterminate,
            progress: Some(50),
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_NOPROGRESS),
            WindowsTaskbarProgressOp::SetState(TBPF_INDETERMINATE),
        ]
    );

    // Normal defaults omitted progress to 0 and clamps >100.
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: None,
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_NORMAL),
            WindowsTaskbarProgressOp::SetValue {
                completed: 0,
                total: 100,
            },
        ]
    );
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Normal,
            progress: Some(150),
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_NORMAL),
            WindowsTaskbarProgressOp::SetValue {
                completed: 100,
                total: 100,
            },
        ]
    );

    // Error and Paused default omitted progress to 100 so Explorer never shows a stale/generic bar.
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Error,
            progress: None,
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_ERROR),
            WindowsTaskbarProgressOp::SetValue {
                completed: 100,
                total: 100,
            },
        ]
    );
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Paused,
            progress: None,
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_PAUSED),
            WindowsTaskbarProgressOp::SetValue {
                completed: 100,
                total: 100,
            },
        ]
    );
    assert_eq!(
        plan_windows_taskbar_progress_ops(TerminalProgressUpdate {
            state: TerminalProgressState::Paused,
            progress: Some(42),
        })
        .as_slice(),
        &[
            WindowsTaskbarProgressOp::SetState(TBPF_PAUSED),
            WindowsTaskbarProgressOp::SetValue {
                completed: 42,
                total: 100,
            },
        ]
    );
}
