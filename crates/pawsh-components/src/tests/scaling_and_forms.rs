use crate::*;
use gpui_kit::{
    AbsoluteLength, Bounds, Context, Corners, Keystroke, Length, Modifiers, Pixels, Render,
    TestAppContext, Window, canvas, div, point, prelude::*, px, size,
};
use pawsh_motion::MotionPolicy;
use std::cell::Cell;
use std::rc::Rc;

fn make_key(key: &str, shift: bool, control: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift,
            control,
            ..Modifiers::default()
        },
        key: key.to_string(),
        key_char: None,
    }
}

#[test]
fn ui_scale_sanitizes_clamps_rounds_and_converts() {
    assert_eq!(UiScale::new(f32::NAN), UiScale::default());
    assert_eq!(UiScale::new(f32::INFINITY), UiScale::default());
    assert_eq!(UiScale::new(0.0), UiScale::default());
    assert_eq!(UiScale::new(-2.0), UiScale::default());
    assert_eq!(UiScale::new(0.1).factor(), UiScale::MIN);
    assert_eq!(UiScale::new(5.0).factor(), UiScale::MAX);
    assert_eq!(UiScale::new(1.254).factor(), 1.25);

    let s = UiScale::new(1.5);
    assert_eq!(s.percent(), 150);
    assert_eq!(s.rem_size(), px(24.0));
    assert_eq!(s.to_px(12.0), px(18.0));
    assert_eq!(s.to_px_f32(-10.0), -15.0);
    assert_eq!(s.to_px_f32(f32::NAN), 0.0);
    assert_eq!(s.to_px_f32(10.5).round(), 16.0);
    assert!((s.to_design(36.0) - 24.0).abs() < 1e-4);
    assert_eq!(s.to_design(f32::INFINITY), 0.0);
    assert_eq!(s.scale_corners(8.0), Corners::all(px(12.0)));
    assert_eq!(s.scale_corners(-4.0), Corners::all(px(0.0)));
    assert_eq!(
        s.scale_corner_radii(Corners {
            top_left: 4.0,
            top_right: 6.0,
            bottom_right: 8.0,
            bottom_left: 10.0,
        }),
        Corners {
            top_left: px(6.0),
            top_right: px(9.0),
            bottom_right: px(12.0),
            bottom_left: px(15.0),
        }
    );
}

#[test]
fn viewport_scale_metrics_clamps_safely_across_scales_and_narrow_viewports() {
    let invalid = ViewportScaleMetrics::new(size(px(0.0), px(0.0)), UiScale::new(1.5));
    assert!(!invalid.has_valid_width());
    assert!(!invalid.has_valid_height());
    assert_eq!(invalid.design_width_or(960.0), 960.0);
    assert!(invalid.is_at_least_design_width(640.0));
    assert_eq!(
        invalid.clamp_width_rems(320.0, 220.0, 296.0, 24.0),
        ui_rem(296.0)
    );

    for scale_f in [0.75_f32, 1.0, 1.5, 2.0] {
        let scale = UiScale::new(scale_f);
        // Normal viewport
        let normal = ViewportScaleMetrics::new(size(px(1200.0), px(800.0)), scale);
        assert!((normal.design_width() - 1200.0 / scale_f).abs() < 0.05);
        assert_eq!(
            normal.is_at_least_design_width(640.0),
            1200.0 / scale_f >= 640.0
        );

        let w_rems = normal.clamp_width_rems(520.0, 240.0, 520.0, 24.0);
        assert!(f32::from(w_rems.to_pixels(scale.rem_size())) <= 1200.0 - 24.0 + 0.1);

        let h_rems = normal.clamp_height_rems(600.0, 120.0, 600.0, 40.0, 16.0);
        assert!(
            f32::from(h_rems.to_pixels(scale.rem_size())) <= 800.0 - 40.0 * scale_f - 16.0 + 0.1
        );

        let w_px = normal.clamp_width_px(560.0, 300.0, 560.0, 32.0);
        assert!(f32::from(w_px) <= 1200.0 - 32.0 + 0.1);

        let drawer = normal.clamp_drawer_width_rems(280.0, 0.55, 120.0);
        assert!(drawer.0 > 0.0);

        // Anchored overlay respects scaled top/bottom chrome insets cleanly
        let rect = normal.clamp_anchored_rect(
            point(px(1180.0), px(4.0)),
            size(260.0, 320.0),
            38.0,
            26.0,
            8.0,
        );
        let expected_top = 38.0 * scale_f + 8.0;
        assert!(
            f32::from(rect.top) >= expected_top - 0.1,
            "anchored top {} must clear scaled top chrome {}",
            f32::from(rect.top),
            expected_top
        );
        let rect_w_px = f32::from(rect.width.to_pixels(scale.rem_size()));
        assert!(
            f32::from(rect.left) + rect_w_px <= 1200.0 - 8.0 + 0.1,
            "anchored menu must not overflow right viewport edge"
        );
        assert!(rect.scroll_max_height.0 <= rect.max_height.0 + 1e-4);

        // Ultra-narrow viewport must never panic or overflow
        let tiny = ViewportScaleMetrics::new(size(px(200.0), px(150.0)), scale);
        let tiny_w = tiny.clamp_width_rems(520.0, 240.0, 520.0, 24.0);
        assert!(f32::from(tiny_w.to_pixels(scale.rem_size())) <= 200.0 + 0.1);
        let tiny_px = tiny.clamp_width_px(560.0, 320.0, 560.0, 32.0);
        assert!(f32::from(tiny_px) <= 200.0 + 0.1);
        let tiny_h_px = tiny.clamp_height_px(600.0, 240.0, 600.0, 40.0, 32.0);
        assert!(f32::from(tiny_h_px) <= 150.0 + 0.1);
    }
}

#[test]
fn high_contrast_and_zero_alpha_themes_allocate_zero_shadows() {
    let ultra = MotionPolicy::ultra();
    for theme in [
        ComponentTheme::high_contrast_dark_default(),
        ComponentTheme::high_contrast_light_default(),
        ComponentTheme {
            shadow_alpha: 0.0,
            ..ComponentTheme::dark_default()
        },
    ] {
        assert_eq!(theme.control_shadow().len(), 0);
        assert_eq!(theme.thumb_shadow().len(), 0);
        assert_eq!(theme.popover_shadow(&ultra).len(), 0);
        assert_eq!(theme.modal_shadow(&ultra).len(), 0);
        assert_eq!(theme.elevation_shadow(Elevation::Control, &ultra).len(), 0);
        assert_eq!(theme.elevation_shadow(Elevation::Popover, &ultra).len(), 0);
        assert_eq!(theme.elevation_shadow(Elevation::Modal, &ultra).len(), 0);
        assert_eq!(overlay_shadow(&theme).len(), 0);
    }

    let dark = ComponentTheme::dark_default();
    assert_eq!(dark.danger_tint(), dark.tone_colors(Tone::Danger).0);
    assert_eq!(dark.danger_border(), dark.tone_colors(Tone::Danger).2);
    assert_eq!(dark.warning_tint(), dark.tone_colors(Tone::Warning).0);
    assert_eq!(dark.warning_border(), dark.tone_colors(Tone::Warning).2);
    assert_eq!(dark.elevation_shadow(Elevation::Modal, &ultra).len(), 2);
}

#[gpui_kit::test]
fn form_key_dispatch_handles_escape_submit_tab_shift_tab_modifiers_copy_and_paste(
    cx: &mut TestAppContext,
) {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Field {
        Host,
        Port,
        Pass,
    }

    let mut edit = TextEditState::new("secret-token");
    edit.select_all();

    // Unmodified vs modified Escape / Enter / Tab / Shift+Tab
    cx.update(|cx| {
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("escape", false, false),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::Dismiss
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("escape", false, true),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::Consumed
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("enter", false, false),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::Submit
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("enter", true, false),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::Consumed
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("tab", false, false),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::FocusNext
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("tab", true, false),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::FocusPrev
        );
        assert_eq!(
            FormKeyDispatch::dispatch_keystroke(
                &make_key("tab", false, true),
                Some(&mut edit),
                false,
                cx
            ),
            FormKeyAction::Consumed
        );
    });

    // Secret-aware copy and paste
    assert_eq!(FormKeyDispatch::handle_copy(&edit, false), "secret-token");
    assert_eq!(FormKeyDispatch::handle_copy(&edit, true), "");
    assert!(FormKeyDispatch::handle_paste(&mut edit, "new-value\nignored"));
    assert_eq!(edit.text(), "new-valueignored");

    // Wrap-around focus cycling
    let order = [Field::Host, Field::Port, Field::Pass];
    assert_eq!(
        FormKeyDispatch::cycle_focus(&order, None, false),
        Some(Field::Host)
    );
    assert_eq!(
        FormKeyDispatch::cycle_focus(&order, None, true),
        Some(Field::Pass)
    );
    assert_eq!(
        FormKeyDispatch::cycle_focus(&order, Some(Field::Pass), false),
        Some(Field::Host)
    );
    assert_eq!(
        FormKeyDispatch::cycle_focus(&order, Some(Field::Host), true),
        Some(Field::Pass)
    );
    assert_eq!(
        FormKeyDispatch::cycle_focus::<Field>(&[], None, false),
        None
    );
}

#[gpui_kit::test]
fn text_input_scales_glyph_hit_geometry_and_form_field_with_ui_scale(cx: &mut TestAppContext) {
    struct ScaledInputHarness {
        ui_scale: UiScale,
        edit: TextEditState,
        last_cursor: Rc<Cell<usize>>,
        box_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for ScaledInputHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.ui_scale.apply_to_window(window);
            let mut theme = ComponentTheme::dark_default();
            theme.ui_scale = self.ui_scale.factor();
            let last_cursor = Rc::clone(&self.last_cursor);
            let box_bounds = Rc::clone(&self.box_bounds);

            let input = TextInput::from_state("scaled-input", &self.edit, &theme)
                .size(ControlSize::Md)
                .focused(true)
                .monospace(true)
                .motion(MotionPolicy::instant())
                .on_selection_change(move |_anchor, cursor, _, _| {
                    last_cursor.set(cursor);
                });

            div().size_full().p(ui_rem(12.0)).child(
                FormField::new("Host", &theme)
                    .required(true)
                    .description("Hostname or IP")
                    .child(
                        div()
                            .relative()
                            .w(ui_rem(320.0))
                            .child(input)
                            .child(
                                canvas(
                                    move |bounds, _, _| box_bounds.set(Some(bounds)),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    ),
            )
        }
    }

    let sample = "0123456789abcdefghij0123456789";

    let measure_click_index = |cx: &mut TestAppContext, scale: f32| -> (usize, f32) {
        let last_cursor = Rc::new(Cell::new(0usize));
        let box_bounds = Rc::new(Cell::new(None));
        let win = cx.open_window(size(px(800.0), px(200.0)), {
            let last_cursor = Rc::clone(&last_cursor);
            let box_bounds = Rc::clone(&box_bounds);
            move |_, _| ScaledInputHarness {
                ui_scale: UiScale::new(scale),
                edit: TextEditState::new(sample),
                last_cursor,
                box_bounds,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let b = box_bounds.get().expect("input box bounds should prepaint");
        // Click 100 logical px inside the left edge of the text area (past scaled 9px padding).
        let click_x = b.origin.x + px(9.0 * scale + 100.0);
        let click_y = b.origin.y + b.size.height * 0.5;
        let mut visual_cx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
        visual_cx.simulate_mouse_down(
            point(click_x, click_y),
            gpui_kit::MouseButton::Left,
            Modifiers::default(),
        );
        visual_cx.simulate_mouse_up(
            point(click_x, click_y),
            gpui_kit::MouseButton::Left,
            Modifiers::default(),
        );
        visual_cx.run_until_parked();
        (last_cursor.get(), f32::from(b.size.height))
    };

    let (idx_1x, h_1x) = measure_click_index(cx, 1.0);
    let (idx_2x, h_2x) = measure_click_index(cx, 2.0);
    assert!(
        (h_2x - h_1x * 2.0).abs() <= 2.0,
        "input height must scale 2x (h_1x={h_1x}, h_2x={h_2x})"
    );
    assert!(
        idx_1x > idx_2x + 2,
        "clicking 100px into 2x-scaled text must land on fewer characters than 1x (idx_1x={idx_1x}, idx_2x={idx_2x})"
    );
}

#[gpui_kit::test]
fn acrylic_backdrop_and_focus_ring_overlay_scale_cleanly_at_high_ui_scale(
    cx: &mut TestAppContext,
) {
    struct ScaledAcrylicHarness {
        scale: UiScale,
    }
    impl Render for ScaledAcrylicHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.scale.apply_to_window(window);
            let mut t = ComponentTheme::dark_default();
            t.acrylic_blur = true;
            t.blur_radius = 20.0;
            t.ui_scale = self.scale.factor();
            div().size_full().p(ui_rem(16.0)).child(
                div()
                    .relative()
                    .w(ui_rem(240.0))
                    .h(ui_rem(120.0))
                    .rounded(ui_rem(t.radius_lg))
                    .child(
                        AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, t.modal_bg, &t)
                            .radius(t.radius_lg),
                    )
                    .child(focus_ring_overlay(t.radius_lg, 1.0, &t, t.surface)),
            )
        }
    }

    // 1. focus_ring_overlay uses Rems for both inset and corner radii so it scales with rem_size.
    let theme = ComponentTheme::dark_default();
    let mut ring = focus_ring_overlay(8.0, 1.0, &theme, theme.surface);
    let style = ring.style();
    assert!(matches!(
        style.inset.top,
        Some(Length::Definite(gpui_kit::DefiniteLength::Absolute(
            AbsoluteLength::Rems(_)
        )))
    ));
    assert!(matches!(
        style.corner_radii.top_left,
        Some(AbsoluteLength::Rems(_))
    ));

    // 2. AcrylicBackdrop with .radius(12.0) paints cleanly at 1.5x without panicking or mismatch.
    let win = cx.open_window(size(px(600.0), px(400.0)), |_, _| ScaledAcrylicHarness {
        scale: UiScale::new(1.5),
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}
