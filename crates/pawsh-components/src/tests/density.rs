use crate::*;
use gpui_kit::{
    Bounds, Context, Pixels, Render, TestAppContext, Window, canvas, div, prelude::*, px, size,
};
use pawsh_motion::MotionPolicy;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn density_metrics_tables_are_monotonic_and_with_density_syncs_radii_atomically() {
    let comf = DensityMetrics::COMFORTABLE;
    let comp = DensityMetrics::COMPACT;

    assert_eq!(comf.mode, DensityMode::Comfortable);
    assert_eq!(comp.mode, DensityMode::Compact);
    assert!(!comf.mode.is_compact());
    assert!(comp.mode.is_compact());
    assert_eq!(DensityMode::from_compact(false), DensityMode::Comfortable);
    assert_eq!(DensityMode::from_compact(true), DensityMode::Compact);
    assert_eq!(DensityMetrics::for_mode(DensityMode::Comfortable), comf);
    assert_eq!(DensityMetrics::for_mode(DensityMode::Compact), comp);
    assert_eq!(DensityMetrics::for_compact(false), &comf);
    assert_eq!(DensityMetrics::for_compact(true), &comp);

    // Radii strictly tighten in compact mode while remaining positive.
    assert!(comp.radius_xs > 0.0 && comp.radius_xs < comf.radius_xs);
    assert!(comp.radius_sm > 0.0 && comp.radius_sm < comf.radius_sm);
    assert!(comp.radius_md > 0.0 && comp.radius_md < comf.radius_md);
    assert!(comp.radius_lg > 0.0 && comp.radius_lg < comf.radius_lg);

    // Per-ControlSize metrics monotonically tighten from Comfortable -> Compact and increase Xs -> Lg.
    for size in [
        ControlSize::Xs,
        ControlSize::Sm,
        ControlSize::Md,
        ControlSize::Lg,
    ] {
        let a = comf.control(size);
        let b = comp.control(size);
        assert!(b.height > 0.0 && b.height < a.height);
        assert!(b.padding_x > 0.0 && b.padding_x < a.padding_x);
        assert!(b.chip_padding_x > 0.0 && b.chip_padding_x < a.chip_padding_x);
        assert!(b.segmented_padding_x > 0.0 && b.segmented_padding_x < a.segmented_padding_x);
        assert!(b.input_padding_x > 0.0 && b.input_padding_x < a.input_padding_x);
        assert!(b.radius > 0.0 && b.radius < a.radius);
        assert!(b.clear_box > 0.0 && b.clear_box < a.clear_box);
    }

    // Core layout tokens tighten cleanly.
    assert!(comp.row_pad_x < comf.row_pad_x);
    assert!(comp.row_pad_y < comf.row_pad_y);
    assert!(comp.row_indent_pl < comf.row_indent_pl);
    assert!(comp.row_gap_h < comf.row_gap_h);
    assert!(comp.row_gap_stacked < comf.row_gap_stacked);
    assert!(comp.modal_header_px < comf.modal_header_px);
    assert!(comp.modal_body_px < comf.modal_body_px);
    assert!(comp.modal_body_py < comf.modal_body_py);
    assert!(comp.modal_footer_px < comf.modal_footer_px);
    assert!(comp.modal_footer_py < comf.modal_footer_py);
    assert!(comp.nav_item_h < comf.nav_item_h);
    assert!(comp.list_row_py < comf.list_row_py);
    assert!(comp.settings_header_px < comf.settings_header_px);
    assert!(comp.sidebar_default_w < comf.sidebar_default_w);
    assert!(comp.accessory_bar_h < comf.accessory_bar_h);
    assert!(comp.desktop_toolbar_h < comf.desktop_toolbar_h);

    // Custom padding / gap scaling preserves 0.0, handles non-finite/negative, and clamps to floor.
    assert_eq!(comf.scale_custom_pad(12.0, 4.0), 12.0);
    assert_eq!(comp.scale_custom_pad(12.0, 4.0), 9.0);
    assert_eq!(comp.scale_custom_pad(5.0, 4.0), 4.0);
    assert_eq!(comp.scale_custom_pad(0.0, 4.0), 0.0);
    assert_eq!(comp.scale_custom_pad(f32::NAN, 4.0), 0.0);
    assert_eq!(comp.scale_custom_gap(8.0, 3.0), 6.0);
    assert_eq!(comp.scale_custom_gap(2.0, 3.0), 2.0);

    // ComponentTheme::with_density atomically updates metrics, compact flag, and radii.
    let base = ComponentTheme::dark_default();
    assert_eq!(base.density(), DensityMode::Comfortable);
    assert!(!base.is_compact());
    assert_eq!(base.radius_sm, comf.radius_sm);

    let dense = base.with_density(DensityMode::Compact);
    assert_eq!(dense.density(), DensityMode::Compact);
    assert!(dense.is_compact());
    assert_eq!(dense.metrics, comp);
    assert_eq!(dense.radius_xs, comp.radius_xs);
    assert_eq!(dense.radius_sm, comp.radius_sm);
    assert_eq!(dense.radius_md, comp.radius_md);
    assert_eq!(dense.radius_lg, comp.radius_lg);
    assert_eq!(
        dense.metrics.control(ControlSize::Md).height,
        comp.control(ControlSize::Md).height
    );
    assert_eq!(
        dense.metrics.control(ControlSize::Md).padding_x,
        comp.control(ControlSize::Md).padding_x
    );
    assert_eq!(
        dense.metrics.control(ControlSize::Md).radius,
        comp.control(ControlSize::Md).radius
    );

    let restored = dense.with_density(DensityMode::Comfortable);
    assert_eq!(restored, base);
}

#[gpui_kit::test]
fn icon_button_split_button_chip_input_and_tab_pill_match_density_control_heights(
    cx: &mut TestAppContext,
) {
    struct ControlDensityHarness {
        mode: DensityMode,
        ctrl_size: ControlSize,
        heights: Rc<RefCell<[f32; 7]>>,
    }

    impl Render for ControlDensityHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default().with_density(self.mode);
            let p = MotionPolicy::instant();
            let sz = self.ctrl_size;
            let probe = |idx: usize, el: gpui_kit::AnyElement| {
                let heights = Rc::clone(&self.heights);
                div().relative().child(el).child(
                    canvas(
                        move |bounds, _, _| {
                            heights.borrow_mut()[idx] = f32::from(bounds.size.height);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            };

            div()
                .w_full()
                .p(ui_rem(8.0))
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .child(probe(
                    0,
                    Button::new("d-btn", "Save", &theme)
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(probe(
                    1,
                    IconButton::new("d-ibtn", IconSource::new("icons/settings.svg"), &theme)
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(probe(
                    2,
                    SplitButton::new(
                        "d-split",
                        "Run",
                        IconSource::new("icons/chevron-down.svg"),
                        &theme,
                    )
                    .size(sz)
                    .motion(p)
                    .into_any_element(),
                ))
                .child(probe(
                    3,
                    Chip::new("d-chip", "Tag", &theme)
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(probe(
                    4,
                    div()
                        .w(ui_rem(120.0))
                        .child(TextInput::new("d-input", "val", &theme).size(sz).motion(p))
                        .into_any_element(),
                ))
                .child(probe(
                    5,
                    IconButton::new(
                        "d-ibtn-override",
                        IconSource::new("icons/close.svg"),
                        &theme,
                    )
                    .size(sz)
                    .box_size(20.0)
                    .motion(p)
                    .into_any_element(),
                ))
                .child(probe(
                    6,
                    TabPill::new("d-tab", "zsh", true, &theme)
                        .motion(p)
                        .into_any_element(),
                ))
        }
    }

    for mode in [DensityMode::Comfortable, DensityMode::Compact] {
        let metrics = DensityMetrics::for_mode(mode);
        for ctrl_size in [
            ControlSize::Xs,
            ControlSize::Sm,
            ControlSize::Md,
            ControlSize::Lg,
        ] {
            let expected_h = metrics.control(ctrl_size).height;
            let heights = Rc::new(RefCell::new([0.0_f32; 7]));
            let win = cx.open_window(size(px(900.0), px(120.0)), {
                let heights = Rc::clone(&heights);
                move |_, _| ControlDensityHarness {
                    mode,
                    ctrl_size,
                    heights,
                }
            });
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();

            let h = *heights.borrow();
            for (i, name) in ["Button", "IconButton", "SplitButton", "Chip", "TextInput"]
                .iter()
                .enumerate()
            {
                assert!(
                    (h[i] - expected_h).abs() <= 0.5,
                    "[{mode:?} {ctrl_size:?}] {name} height {} != expected {expected_h}",
                    h[i]
                );
            }
            // Explicit `.box_size(20.0)` override must be honored in both densities.
            assert!(
                (h[5] - 20.0).abs() <= 0.5,
                "[{mode:?} {ctrl_size:?}] IconButton explicit box_size override expected 20.0, got {}",
                h[5]
            );
            // TabPill default height tracks ControlSize::Sm under active density (26 Comfortable / 22 Compact).
            let expected_tab_h = metrics.control(ControlSize::Sm).height;
            assert!(
                (h[6] - expected_tab_h).abs() <= 0.5,
                "[{mode:?}] TabPill default height {} != expected {expected_tab_h}",
                h[6]
            );
        }
    }
}

#[gpui_kit::test]
fn modal_settings_rows_and_list_row_compact_cleanly_across_scales(cx: &mut TestAppContext) {
    struct SurfaceDensityHarness {
        mode: DensityMode,
        scale: UiScale,
        group_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
        row_normal_h: Rc<Cell<f32>>,
        row_forced_compact_h: Rc<Cell<f32>>,
        modal_h: Rc<Cell<f32>>,
    }

    impl Render for SurfaceDensityHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.scale.apply_to_window(window);
            let mut theme = ComponentTheme::dark_default().with_density(self.mode);
            theme.ui_scale = self.scale.factor();
            let p = MotionPolicy::instant();

            let group_bounds = Rc::clone(&self.group_bounds);
            let row_normal_h = Rc::clone(&self.row_normal_h);
            let row_forced_compact_h = Rc::clone(&self.row_forced_compact_h);
            let modal_h = Rc::clone(&self.modal_h);

            let group = SettingsGroup::new(&theme)
                .child(
                    SettingRow::new("s-row", "Primary Setting", &theme)
                        .subtitle("Helpful description")
                        .control(
                            Button::new("s-btn", "Edit", &theme)
                                .size(ControlSize::Sm)
                                .motion(p),
                        )
                        .motion(p),
                )
                .child(
                    ToggleRow::new("t-row", "Dependent Toggle", true, &theme)
                        .subtitle("Indented child toggle")
                        .indent(true)
                        .motion(p),
                );

            let modal = Modal::new("d-modal", &theme)
                .title("Preferences Dialog")
                .subtitle("Modal compaction check")
                .close_icon(IconSource::new("icons/close.svg"))
                .width(360.0)
                .scrollable(false)
                .motion(p)
                .footer(Button::new("m-ok", "OK", &theme).motion(p))
                .child(div().h(ui_rem(40.0)).child("Modal body content"));

            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .p(ui_rem(12.0))
                .child(SectionHeader::new("SECTION", &theme))
                .child(
                    div().relative().w(ui_rem(420.0)).child(group).child(
                        canvas(move |b, _, _| group_bounds.set(Some(b)), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    ),
                )
                .child(
                    div()
                        .relative()
                        .w(ui_rem(280.0))
                        .child(
                            ListRow::new("lr-norm", "Normal Row", &theme)
                                .subtitle("Subtitle")
                                .motion(p),
                        )
                        .child(
                            canvas(
                                move |b, _, _| row_normal_h.set(f32::from(b.size.height)),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(ui_rem(280.0))
                        .child(
                            ListRow::new("lr-comp", "Forced Compact Row", &theme)
                                .subtitle("Subtitle")
                                .compact(true)
                                .motion(p),
                        )
                        .child(
                            canvas(
                                move |b, _, _| row_forced_compact_h.set(f32::from(b.size.height)),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(ui_rem(400.0))
                        .h(ui_rem(280.0))
                        .child(modal)
                        .child(
                            canvas(
                                move |b, _, _| modal_h.set(f32::from(b.size.height)),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
        }
    }

    let measure = |cx: &mut TestAppContext, mode: DensityMode, scale: f32| {
        let group_bounds = Rc::new(Cell::new(None));
        let row_normal_h = Rc::new(Cell::new(0.0));
        let row_forced_compact_h = Rc::new(Cell::new(0.0));
        let modal_h = Rc::new(Cell::new(0.0));
        let win = cx.open_window(size(px(900.0), px(900.0)), {
            let group_bounds = Rc::clone(&group_bounds);
            let row_normal_h = Rc::clone(&row_normal_h);
            let row_forced_compact_h = Rc::clone(&row_forced_compact_h);
            let modal_h = Rc::clone(&modal_h);
            move |_, _| SurfaceDensityHarness {
                mode,
                scale: UiScale::new(scale),
                group_bounds,
                row_normal_h,
                row_forced_compact_h,
                modal_h,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        (
            f32::from(group_bounds.get().expect("group bounds").size.height),
            row_normal_h.get(),
            row_forced_compact_h.get(),
            modal_h.get(),
        )
    };

    let (comf_group_h, comf_lr_h, comf_forced_lr_h, comf_modal_h) =
        measure(cx, DensityMode::Comfortable, 1.0);
    let (comp_group_h, comp_lr_h, comp_forced_lr_h, _comp_modal_h) =
        measure(cx, DensityMode::Compact, 1.0);
    let (comp_15_group_h, _, _, _) = measure(cx, DensityMode::Compact, 1.5);

    assert!(
        comp_group_h < comf_group_h - 4.0,
        "Compact SettingsGroup ({comp_group_h}) must be tighter than Comfortable ({comf_group_h})"
    );
    assert!(
        comp_lr_h < comf_lr_h - 2.0,
        "Compact ListRow ({comp_lr_h}) must be tighter than Comfortable ({comf_lr_h})"
    );
    assert!(
        (comf_forced_lr_h - comp_lr_h).abs() <= 0.5,
        "ListRow::compact(true) on Comfortable theme ({comf_forced_lr_h}) must match global Compact ({comp_lr_h})"
    );
    assert!(
        (comp_forced_lr_h - comp_lr_h).abs() <= 0.5,
        "ListRow::compact(true) on Compact theme must stay idempotent"
    );
    assert!(
        comp_15_group_h > comp_group_h * 1.35,
        "Compact density must still scale orthogonally with UiScale 1.5x ({comp_group_h} -> {comp_15_group_h})"
    );
    assert!(comf_modal_h > 0.0);
}
