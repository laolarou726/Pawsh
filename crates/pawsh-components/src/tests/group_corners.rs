use crate::*;
use gpui_kit::{
    Bounds, Context, Corners, Pixels, Quad, Render, ScaledPixels, TestAppContext, Window, canvas,
    div, point, prelude::*, px, size,
};
use pawsh_motion::MotionPolicy;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

fn approx_eq(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn quad_corners_f32(q: &Quad) -> (f32, f32, f32, f32) {
    let c: Corners<ScaledPixels> = q.corner_radii;
    (
        c.top_left.as_f32(),
        c.top_right.as_f32(),
        c.bottom_left.as_f32(),
        c.bottom_right.as_f32(),
    )
}

fn bounds_match(q: &Quad, expected: Bounds<Pixels>, scale_factor: f32) -> bool {
    let tol = 1.5 * scale_factor;
    approx_eq(
        q.bounds.origin.x.as_f32(),
        f32::from(expected.origin.x) * scale_factor,
        tol,
    ) && approx_eq(
        q.bounds.origin.y.as_f32(),
        f32::from(expected.origin.y) * scale_factor,
        tol,
    ) && approx_eq(
        q.bounds.size.width.as_f32(),
        f32::from(expected.size.width) * scale_factor,
        tol,
    ) && approx_eq(
        q.bounds.size.height.as_f32(),
        f32::from(expected.size.height) * scale_factor,
        tol,
    )
}

fn expected_corners_for_position(pos: GroupRowPosition, inner_r: f32) -> (f32, f32, f32, f32) {
    match pos {
        GroupRowPosition::Only => (inner_r, inner_r, inner_r, inner_r),
        GroupRowPosition::First => (inner_r, inner_r, 0.0, 0.0),
        GroupRowPosition::Middle => (0.0, 0.0, 0.0, 0.0),
        GroupRowPosition::Last => (0.0, 0.0, inner_r, inner_r),
    }
}

fn assert_corners_eq(actual: (f32, f32, f32, f32), expected: (f32, f32, f32, f32), context: &str) {
    assert!(
        approx_eq(actual.0, expected.0, 0.1)
            && approx_eq(actual.1, expected.1, 0.1)
            && approx_eq(actual.2, expected.2, 0.1)
            && approx_eq(actual.3, expected.3, 0.1),
        "{context}: expected corners (tl={:.2}, tr={:.2}, bl={:.2}, br={:.2}), got (tl={:.2}, tr={:.2}, bl={:.2}, br={:.2})",
        expected.0,
        expected.1,
        expected.2,
        expected.3,
        actual.0,
        actual.1,
        actual.2,
        actual.3,
    );
}

fn find_fill_quad_for_bounds(
    quads: &[Quad],
    expected: Bounds<Pixels>,
    scale_factor: f32,
) -> Option<Quad> {
    quads
        .iter()
        .rev()
        .find(|q| {
            bounds_match(q, expected, scale_factor)
                && q.border_widths.top.as_f32() <= 0.01
                && q.background.as_solid().is_some_and(|c| c.a > 0.01)
        })
        .copied()
}

fn find_border_quad_for_bounds(
    quads: &[Quad],
    expected: Bounds<Pixels>,
    scale_factor: f32,
    min_border_px: f32,
) -> Option<Quad> {
    quads
        .iter()
        .rev()
        .find(|q| {
            bounds_match(q, expected, scale_factor)
                && q.border_widths.top.as_f32() >= min_border_px * scale_factor
        })
        .copied()
}

fn hover_and_collect_quads(
    cx: &mut TestAppContext,
    win: gpui_kit::AnyWindowHandle,
    target: gpui_kit::Point<Pixels>,
    policy: MotionPolicy,
) -> (Vec<Quad>, f32, Pixels) {
    cx.update_window(win, |_, window, cx| {
        window.simulate_mouse_move(target, cx);
    })
    .expect("simulate mouse move");
    cx.run_until_parked();

    if policy.allows_springs() || policy.enabled {
        // Advance fake clock past `MotionTokens::DEFAULT.hover_enter` so animated hover settles to 1.0.
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(80));
            cx.update_window(win, |_, window, cx| {
                let _ = window.simulate_next_frame(cx);
            })
            .expect("advance hover animation frame");
            cx.run_until_parked();
        }
    }

    cx.update_window(win, |_, window, cx| {
        window.draw(cx).clear(cx);
        (
            window.painted_quads(),
            window.scale_factor(),
            window.rem_size(),
        )
    })
    .expect("draw and inspect painted quads")
}

#[test]
fn group_row_position_index_mapping_and_concentric_radius_math() {
    assert_eq!(GroupRowPosition::from_index(0, 0), GroupRowPosition::Only);
    assert_eq!(GroupRowPosition::from_index(0, 1), GroupRowPosition::Only);

    assert_eq!(GroupRowPosition::from_index(0, 2), GroupRowPosition::First);
    assert_eq!(GroupRowPosition::from_index(1, 2), GroupRowPosition::Last);

    assert_eq!(GroupRowPosition::from_index(0, 4), GroupRowPosition::First);
    assert_eq!(GroupRowPosition::from_index(1, 4), GroupRowPosition::Middle);
    assert_eq!(GroupRowPosition::from_index(2, 4), GroupRowPosition::Middle);
    assert_eq!(GroupRowPosition::from_index(3, 4), GroupRowPosition::Last);
    assert_eq!(
        GroupRowPosition::from_index(usize::MAX, 4),
        GroupRowPosition::Last
    );

    // Exact concentric inner radius across UI scales (1.0x, 1.25x, 1.5x)
    assert!(approx_eq(
        f32::from(GroupRowPosition::inner_radius(8.0, px(16.0), 1.0)),
        7.0,
        0.01
    ));
    assert!(approx_eq(
        f32::from(GroupRowPosition::inner_radius(8.0, px(20.0), 1.0)),
        9.0,
        0.01
    ));
    assert!(approx_eq(
        f32::from(GroupRowPosition::inner_radius(8.0, px(24.0), 1.0)),
        11.0,
        0.01
    ));
    assert!(approx_eq(
        f32::from(GroupRowPosition::inner_radius_for_scale(8.0, 1.5, 1.0)),
        11.0,
        0.01
    ));
    // Clamps cleanly at 0px when border exceeds outer radius
    assert!(approx_eq(
        f32::from(GroupRowPosition::inner_radius(0.5, px(16.0), 2.0)),
        0.0,
        0.01
    ));
}

#[gpui_kit::test]
fn settings_nav_row_hover_corners_match_group_position_across_modes_and_scales(
    cx: &mut TestAppContext,
) {
    struct NavRowsView {
        theme: ComponentTheme,
        policy: MotionPolicy,
        ui_scale: f32,
        row_count: usize,
        focused_idx: Option<usize>,
        group_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        row_bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
        clicks: Rc<Cell<usize>>,
    }

    impl Render for NavRowsView {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            UiScale::new(self.ui_scale).apply_to_window(window);
            let mut group = SettingsGroup::new(&self.theme).motion(self.policy);
            for idx in 0..self.row_count {
                let pos = GroupRowPosition::from_index(idx, self.row_count);
                let clicks = Rc::clone(&self.clicks);
                let mut row =
                    SettingsNavRow::new(("nav-row", idx), format!("Section {idx}"), &self.theme)
                        .position(pos)
                        .icon("icons/terminal.svg")
                        .description(format!("Description for section {idx}"))
                        .badge(format!("{idx}"), Tone::Accent)
                        .focus_ring(self.focused_idx == Some(idx))
                        .motion(self.policy)
                        .on_click(move |_, _| clicks.set(clicks.get() + 1));
                if idx % 2 == 1 {
                    row = row.icon_tint(self.theme.success);
                }

                let bounds_ref = Rc::clone(&self.row_bounds);
                group = group.child(
                    div().relative().w_full().child(row).child(
                        canvas(
                            move |b, _, _| {
                                let mut slots = bounds_ref.borrow_mut();
                                if idx < slots.len() {
                                    slots[idx] = Some(b);
                                }
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                );
            }

            let gb = Rc::clone(&self.group_bounds);
            div().size_full().p(px(16.0)).bg(self.theme.bg).child(
                div().relative().w(px(420.0)).child(group).child(
                    canvas(move |b, _, _| *gb.borrow_mut() = Some(b), |_, (), _, _| {})
                        .absolute()
                        .inset_0(),
                ),
            )
        }
    }

    for policy in [MotionPolicy::ultra(), MotionPolicy::low_end()] {
        for density in [DensityMode::Comfortable, DensityMode::Compact] {
            for ui_scale in [1.0_f32, 1.25_f32, 1.5_f32] {
                let mut theme = ComponentTheme::dark_default().with_density(density);
                theme.ui_scale = ui_scale;

                for row_count in [1_usize, 3_usize] {
                    let group_bounds = Rc::new(RefCell::new(None));
                    let row_bounds = Rc::new(RefCell::new(vec![None; row_count]));
                    let clicks = Rc::new(Cell::new(0));
                    let win = cx.open_window(size(px(520.0), px(480.0)), {
                        let gb = Rc::clone(&group_bounds);
                        let rb = Rc::clone(&row_bounds);
                        let cl = Rc::clone(&clicks);
                        move |_, _| NavRowsView {
                            theme,
                            policy,
                            ui_scale,
                            row_count,
                            focused_idx: None,
                            group_bounds: gb,
                            row_bounds: rb,
                            clicks: cl,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                    })
                    .expect("initial draw");

                    let gb = group_bounds
                        .borrow()
                        .expect("SettingsGroup bounds captured");

                    for idx in 0..row_count {
                        let pos = GroupRowPosition::from_index(idx, row_count);
                        let rb = row_bounds.borrow()[idx].expect("row bounds captured");
                        let (quads, scale_factor, rem_size) =
                            hover_and_collect_quads(cx, win.into(), rb.center(), policy);

                        let outer_r =
                            f32::from(ui_rem(theme.radius_md).to_pixels(rem_size)) * scale_factor;
                        let inner_r = f32::from(GroupRowPosition::inner_radius(
                            theme.radius_md,
                            rem_size,
                            1.0,
                        )) * scale_factor;

                        let group_quad = find_border_quad_for_bounds(&quads, gb, scale_factor, 0.5)
                            .expect("outer SettingsGroup border quad must be painted");
                        assert_corners_eq(
                            quad_corners_f32(&group_quad),
                            (outer_r, outer_r, outer_r, outer_r),
                            &format!(
                                "SettingsGroup outer border ({:?} {density:?} scale={ui_scale} count={row_count})",
                                policy.preset
                            ),
                        );

                        let row_quad = find_fill_quad_for_bounds(&quads, rb, scale_factor)
                            .unwrap_or_else(|| {
                                panic!(
                                    "hovered SettingsNavRow[{idx}/{row_count}] ({pos:?}, {:?}, {density:?}, scale={ui_scale}) must paint a hover fill quad",
                                    policy.preset
                                )
                            });
                        let expected = expected_corners_for_position(pos, inner_r);
                        assert_corners_eq(
                            quad_corners_f32(&row_quad),
                            expected,
                            &format!(
                                "SettingsNavRow[{idx}/{row_count}] ({pos:?}, {:?}, {density:?}, scale={ui_scale})",
                                policy.preset
                            ),
                        );
                    }

                    // Also verify inset focus ring corners match GroupRowPosition for each slot.
                    for idx in 0..row_count {
                        let pos = GroupRowPosition::from_index(idx, row_count);
                        win.update(cx, |view, _, cx| {
                            view.focused_idx = Some(idx);
                            cx.notify();
                        })
                        .expect("set focused_idx");
                        cx.run_until_parked();
                        let (quads, scale_factor, rem_size) = cx
                            .update_window(win.into(), |_, window, cx| {
                                window.draw(cx).clear(cx);
                                (
                                    window.painted_quads(),
                                    window.scale_factor(),
                                    window.rem_size(),
                                )
                            })
                            .expect("draw focused row");

                        let rb = row_bounds.borrow()[idx].expect("focused row bounds");
                        let inner_r = f32::from(GroupRowPosition::inner_radius(
                            theme.radius_md,
                            rem_size,
                            1.0,
                        )) * scale_factor;
                        if pos == GroupRowPosition::Middle {
                            // GPUI 0.3's `plain_border` fast path splits a 0px-radius border-only
                            // quad into 4 solid border-color strips with `corner_radii == 0`.
                            let ring_color =
                                resolve_outline_focus_ring_color(&theme, theme.surface);
                            let plain_strips: Vec<_> = quads
                                .iter()
                                .filter(|q| {
                                    bounds_match(q, rb, scale_factor)
                                        && q.background.as_solid() == Some(ring_color)
                                })
                                .collect();
                            assert!(
                                !plain_strips.is_empty(),
                                "focused Middle SettingsNavRow[{idx}/{row_count}] must paint square plain_border focus ring strips"
                            );
                            for strip in plain_strips {
                                assert_corners_eq(
                                    quad_corners_f32(strip),
                                    (0.0, 0.0, 0.0, 0.0),
                                    &format!(
                                        "SettingsNavRow Middle focus ring strip [{idx}/{row_count}] ({density:?}, scale={ui_scale})"
                                    ),
                                );
                            }
                        } else {
                            let ring_quad = find_border_quad_for_bounds(&quads, rb, scale_factor, 1.5)
                                .unwrap_or_else(|| {
                                    panic!("focused SettingsNavRow[{idx}/{row_count}] ({pos:?}) must paint inset focus ring")
                                });
                            assert_corners_eq(
                                quad_corners_f32(&ring_quad),
                                expected_corners_for_position(pos, inner_r),
                                &format!(
                                    "SettingsNavRow focus ring [{idx}/{row_count}] ({pos:?}, {density:?}, scale={ui_scale})"
                                ),
                            );
                        }
                    }
                }
            }
        }
    }
}

#[gpui_kit::test]
fn toggle_row_group_position_corners_and_standalone_fallback(cx: &mut TestAppContext) {
    struct ToggleGroupView {
        theme: ComponentTheme,
        policy: MotionPolicy,
        ui_scale: f32,
        row_count: usize,
        grouped: bool,
        row_bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    }

    impl Render for ToggleGroupView {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            UiScale::new(self.ui_scale).apply_to_window(window);
            let mut group = SettingsGroup::new(&self.theme).motion(self.policy);
            for idx in 0..self.row_count {
                let mut row = ToggleRow::new(
                    ("toggle-corner-row", idx),
                    format!("Option {idx}"),
                    idx % 2 == 0,
                    &self.theme,
                )
                .subtitle(format!("Subtitle {idx}"))
                .motion(self.policy);
                if self.grouped {
                    row = row.group_position(GroupRowPosition::from_index(idx, self.row_count));
                }

                let rb = Rc::clone(&self.row_bounds);
                group = group.child(
                    div().relative().w_full().child(row).child(
                        canvas(
                            move |b, _, _| {
                                let mut slots = rb.borrow_mut();
                                if idx < slots.len() {
                                    slots[idx] = Some(b);
                                }
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                );
            }

            div()
                .size_full()
                .p(px(16.0))
                .bg(self.theme.bg)
                .child(div().w(px(420.0)).child(group))
        }
    }

    for policy in [MotionPolicy::ultra(), MotionPolicy::low_end()] {
        for density in [DensityMode::Comfortable, DensityMode::Compact] {
            for ui_scale in [1.0_f32, 1.25_f32, 1.5_f32] {
                let mut theme = ComponentTheme::light_default().with_density(density);
                theme.ui_scale = ui_scale;

                for row_count in [1_usize, 3_usize] {
                    let row_bounds = Rc::new(RefCell::new(vec![None; row_count]));
                    let win = cx.open_window(size(px(520.0), px(420.0)), {
                        let rb = Rc::clone(&row_bounds);
                        move |_, _| ToggleGroupView {
                            theme,
                            policy,
                            ui_scale,
                            row_count,
                            grouped: true,
                            row_bounds: rb,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                    })
                    .expect("initial toggle draw");

                    for idx in 0..row_count {
                        let pos = GroupRowPosition::from_index(idx, row_count);
                        let rb = row_bounds.borrow()[idx].expect("toggle row bounds");
                        let (quads, scale_factor, rem_size) =
                            hover_and_collect_quads(cx, win.into(), rb.center(), policy);
                        let inner_r = f32::from(GroupRowPosition::inner_radius(
                            theme.radius_md,
                            rem_size,
                            1.0,
                        )) * scale_factor;
                        let row_quad = find_fill_quad_for_bounds(&quads, rb, scale_factor)
                            .unwrap_or_else(|| {
                                panic!(
                                    "hovered grouped ToggleRow[{idx}/{row_count}] ({pos:?}, {:?}, {density:?}, scale={ui_scale}) must paint a hover fill quad",
                                    policy.preset
                                )
                            });
                        assert_corners_eq(
                            quad_corners_f32(&row_quad),
                            expected_corners_for_position(pos, inner_r),
                            &format!(
                                "ToggleRow grouped [{idx}/{row_count}] ({pos:?}, {:?}, {density:?}, scale={ui_scale})",
                                policy.preset
                            ),
                        );
                    }
                }
            }
        }
    }

    // Verify backward compatibility when `.group_position(...)` is omitted (`None`):
    // standalone ToggleRow retains uniform `theme.radius_sm` corners.
    let theme = ComponentTheme::dark_default();
    let row_bounds = Rc::new(RefCell::new(vec![None; 1]));
    let win = cx.open_window(size(px(480.0), px(200.0)), {
        let rb = Rc::clone(&row_bounds);
        move |_, _| ToggleGroupView {
            theme,
            policy: MotionPolicy::low_end(),
            ui_scale: 1.0,
            row_count: 1,
            grouped: false,
            row_bounds: rb,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .expect("initial standalone toggle draw");

    let rb = row_bounds.borrow()[0].expect("standalone toggle row bounds");
    let (quads, scale_factor, rem_size) =
        hover_and_collect_quads(cx, win.into(), rb.center(), MotionPolicy::low_end());
    let expected_sm = f32::from(ui_rem(theme.radius_sm).to_pixels(rem_size)) * scale_factor;
    let row_quad = find_fill_quad_for_bounds(&quads, rb, scale_factor)
        .expect("standalone ToggleRow must paint hover fill quad under LowEnd");
    assert_corners_eq(
        quad_corners_f32(&row_quad),
        (expected_sm, expected_sm, expected_sm, expected_sm),
        "standalone ToggleRow (group_position = None)",
    );
}

#[gpui_kit::test]
fn split_button_outer_halves_apply_concentric_left_and_right_corners(cx: &mut TestAppContext) {
    struct SplitHarness {
        theme: ComponentTheme,
        policy: MotionPolicy,
        variant: ButtonVariant,
        ctrl_size: ControlSize,
        ui_scale: f32,
        split_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl Render for SplitHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            UiScale::new(self.ui_scale).apply_to_window(window);
            let sb = Rc::clone(&self.split_bounds);
            div()
                .size_full()
                .p(px(20.0))
                .bg(self.theme.bg)
                .flex()
                .items_start()
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_shrink_0()
                        .child(
                            SplitButton::new(
                                "split-corner-test",
                                "New Tab",
                                "icons/chevron-down.svg",
                                &self.theme,
                            )
                            .variant(self.variant)
                            .size(self.ctrl_size)
                            .motion(self.policy),
                        )
                        .child(
                            canvas(move |b, _, _| *sb.borrow_mut() = Some(b), |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                )
        }
    }

    for policy in [MotionPolicy::ultra(), MotionPolicy::low_end()] {
        for density in [DensityMode::Comfortable, DensityMode::Compact] {
            for ui_scale in [1.0_f32, 1.25_f32, 1.5_f32] {
                for variant in [ButtonVariant::Secondary, ButtonVariant::Primary] {
                    let mut theme = ComponentTheme::dark_default().with_density(density);
                    theme.ui_scale = ui_scale;
                    let ctrl_size = ControlSize::Md;
                    let split_bounds = Rc::new(RefCell::new(None));
                    let win = cx.open_window(size(px(360.0), px(140.0)), {
                        let sb = Rc::clone(&split_bounds);
                        move |_, _| SplitHarness {
                            theme,
                            policy,
                            variant,
                            ctrl_size,
                            ui_scale,
                            split_bounds: sb,
                        }
                    });
                    cx.run_until_parked();
                    cx.update_window(win.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                    })
                    .expect("initial split draw");

                    let sb = split_bounds.borrow().expect("SplitButton bounds");
                    let has_border = matches!(variant, ButtonVariant::Secondary);
                    let border_px = if has_border { 1.0_f32 } else { 0.0_f32 };
                    let ctrl = theme.metrics.control(ctrl_size);

                    // Hover primary half (left side)
                    let primary_pt = point(sb.origin.x + px(14.0), sb.center().y);
                    let (quads_l, sf, rem_size) =
                        hover_and_collect_quads(cx, win.into(), primary_pt, policy);
                    let inner_r = f32::from(GroupRowPosition::inner_radius(
                        ctrl.radius,
                        rem_size,
                        border_px,
                    )) * sf;
                    let expected_left_x = (f32::from(sb.origin.x) + border_px) * sf;
                    let expected_right_x = (f32::from(sb.right()) - border_px) * sf;
                    let expected_top_y = (f32::from(sb.origin.y) + border_px) * sf;
                    let expected_h = (f32::from(sb.size.height) - 2.0 * border_px) * sf;

                    let primary_quad = quads_l
                        .iter()
                        .rev()
                        .find(|q| {
                            q.border_widths.top.as_f32() <= 0.01
                                && q.background.as_solid().is_some_and(|c| c.a > 0.01)
                                && approx_eq(q.bounds.origin.x.as_f32(), expected_left_x, 1.5 * sf)
                                && approx_eq(q.bounds.origin.y.as_f32(), expected_top_y, 1.5 * sf)
                                && approx_eq(q.bounds.size.height.as_f32(), expected_h, 2.0 * sf)
                                && q.bounds.size.width.as_f32()
                                    < (f32::from(sb.size.width) - 8.0) * sf
                        })
                        .copied()
                        .unwrap_or_else(|| {
                            panic!(
                                "SplitButton primary fill quad missing ({variant:?}, {:?}, {density:?}, scale={ui_scale})",
                                policy.preset
                            )
                        });
                    assert_corners_eq(
                        quad_corners_f32(&primary_quad),
                        (inner_r, 0.0, inner_r, 0.0),
                        &format!(
                            "SplitButton primary ({variant:?}, {:?}, {density:?}, scale={ui_scale})",
                            policy.preset
                        ),
                    );

                    // Hover menu half (right side)
                    let menu_pt = point(sb.right() - px(8.0), sb.center().y);
                    let (quads_r, sf, rem_size) =
                        hover_and_collect_quads(cx, win.into(), menu_pt, policy);
                    let inner_r = f32::from(GroupRowPosition::inner_radius(
                        ctrl.radius,
                        rem_size,
                        border_px,
                    )) * sf;
                    let menu_quad = quads_r
                        .iter()
                        .rev()
                        .find(|q| {
                            let right_x =
                                q.bounds.origin.x.as_f32() + q.bounds.size.width.as_f32();
                            q.border_widths.top.as_f32() <= 0.01
                                && q.background.as_solid().is_some_and(|c| c.a > 0.01)
                                && approx_eq(right_x, expected_right_x, 1.5 * sf)
                                && approx_eq(q.bounds.origin.y.as_f32(), expected_top_y, 1.5 * sf)
                                && approx_eq(q.bounds.size.height.as_f32(), expected_h, 2.0 * sf)
                                && q.bounds.size.width.as_f32()
                                    < (f32::from(sb.size.width) - 8.0) * sf
                        })
                        .copied()
                        .unwrap_or_else(|| {
                            panic!(
                                "SplitButton menu fill quad missing ({variant:?}, {:?}, {density:?}, scale={ui_scale})",
                                policy.preset
                            )
                        });
                    assert_corners_eq(
                        quad_corners_f32(&menu_quad),
                        (0.0, inner_r, 0.0, inner_r),
                        &format!(
                            "SplitButton menu ({variant:?}, {:?}, {density:?}, scale={ui_scale})",
                            policy.preset
                        ),
                    );
                }
            }
        }
    }
}
