use crate::*;
use gpui_kit::{Context, Render, TestAppContext, Window, div, prelude::*, px, size};
use pawsh_motion::MotionPolicy;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

#[gpui_kit::test]
fn control_size_outer_heights_match_across_sibling_controls_and_slider_is_flex_col_safe(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Bounds, Pixels, canvas};
    use std::cell::RefCell;

    struct SizeParityView {
        ctrl_size: ControlSize,
        heights: Rc<RefCell<[f32; 6]>>,
        slider_col_bounds: Rc<RefCell<Bounds<Pixels>>>,
        slider_row_bounds: Rc<RefCell<Bounds<Pixels>>>,
    }

    impl Render for SizeParityView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let t = ComponentTheme::dark_default();
            let p = MotionPolicy::instant();
            let sz = self.ctrl_size;
            let probe_wrap = |idx: usize, el: gpui_kit::AnyElement| {
                let h = Rc::clone(&self.heights);
                div().relative().child(el).child(
                    canvas(
                        move |bounds, _, _| {
                            h.borrow_mut()[idx] = f32::from(bounds.size.height);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            };

            let row = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(probe_wrap(
                    0,
                    Button::new("sp-btn", "Save", &t)
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(probe_wrap(
                    1,
                    IconButton::new("sp-ibtn", "icons/settings.svg", &t)
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(probe_wrap(
                    2,
                    Chip::new("sp-chip", "Chip", &t)
                        .size(sz)
                        .bordered(true)
                        .motion(p)
                        .into_any_element(),
                ))
                .child(
                    div().w(px(120.0)).child(probe_wrap(
                        3,
                        TextInput::new("sp-in", "hex", &t)
                            .size(sz)
                            .motion(p)
                            .into_any_element(),
                    )),
                )
                .child(
                    div().w(px(140.0)).child(probe_wrap(
                        4,
                        SegmentedControl::new(
                            "sp-seg",
                            vec![SegmentedItem::new("RGB"), SegmentedItem::new("HSL")],
                            0,
                            &t,
                        )
                        .size(sz)
                        .motion(p)
                        .into_any_element(),
                    )),
                )
                .child(probe_wrap(
                    5,
                    NumericStepper::new(
                        "sp-step",
                        "14px",
                        "icons/minimize.svg",
                        "icons/plus.svg",
                        &t,
                    )
                    .size(sz)
                    .motion(p)
                    .into_any_element(),
                ));

            let pick: SliderPickHandler = Rc::new(|_, _, _| {});
            let col_probe = Rc::clone(&self.slider_col_bounds);
            let row_probe = Rc::clone(&self.slider_row_bounds);

            div()
                .size_full()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(row)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(120.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .child(Slider::new("sl-col", 0.5, &t, Rc::clone(&pick)).motion(p))
                                .child(
                                    canvas(
                                        move |b, _, _| *col_probe.borrow_mut() = b,
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().w(px(60.0)).h(px(20.0)))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .items_center()
                                .child(Slider::new("sl-row", 0.5, &t, pick).motion(p))
                                .child(
                                    canvas(
                                        move |b, _, _| *row_probe.borrow_mut() = b,
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        ),
                )
        }
    }

    for sz in [
        ControlSize::Xs,
        ControlSize::Sm,
        ControlSize::Md,
        ControlSize::Lg,
    ] {
        let heights = Rc::new(RefCell::new([0.0_f32; 6]));
        let col_b = Rc::new(RefCell::new(Bounds::default()));
        let row_b = Rc::new(RefCell::new(Bounds::default()));
        let win = cx.open_window(size(px(900.0), px(400.0)), {
            let (h, c, r) = (Rc::clone(&heights), Rc::clone(&col_b), Rc::clone(&row_b));
            move |_, _| SizeParityView {
                ctrl_size: sz,
                heights: h,
                slider_col_bounds: c,
                slider_row_bounds: r,
            }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let expected = sz.height_px();
        let got = *heights.borrow();
        for (idx, h) in got.into_iter().enumerate() {
            assert!(
                (h - expected).abs() < 0.5,
                "ControlSize::{sz:?} control[{idx}] height {h} != expected {expected} (all={got:?})"
            );
        }

        let cb = *col_b.borrow();
        let rb = *row_b.borrow();
        assert!(
            (f32::from(cb.size.height) - 22.0).abs() < 0.5 && f32::from(cb.size.width) > 200.0,
            "Slider inside flex_col must stay 22px tall and full width, got {:?}",
            cb.size
        );
        assert!(
            (f32::from(rb.size.height) - 22.0).abs() < 0.5 && f32::from(rb.size.width) > 200.0,
            "Slider inside flex_row must stay 22px tall and fill remaining width, got {:?}",
            rb.size
        );
    }
}

#[gpui_kit::test]
fn buttons_animate_hover_on_ultra_and_snap_with_zero_frames_on_low_end_and_off(
    cx: &mut TestAppContext,
) {
    struct HoverButtonsView {
        policy: MotionPolicy,
    }

    impl Render for HoverButtonsView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            div()
                .size_full()
                .relative()
                .child(
                    div().absolute().left(px(20.0)).top(px(20.0)).child(
                        Button::new("hover-btn", "Save", &theme)
                            .variant(ButtonVariant::Secondary)
                            .motion(self.policy),
                    ),
                )
                .child(div().absolute().left(px(140.0)).top(px(20.0)).child(
                    IconButton::new("hover-ibtn", "icons/settings.svg", &theme).motion(self.policy),
                ))
        }
    }

    // Ultra: hovering Button triggers hover transition frames.
    let ultra_win = cx.open_window(size(px(300.0), px(120.0)), |_, _| HoverButtonsView {
        policy: MotionPolicy::ultra(),
    });
    cx.run_until_parked();
    ultra_win
        .update(cx, |_, window, cx| {
            window.simulate_mouse_move(gpui_kit::point(px(35.0), px(35.0)), cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(32));
    let ultra_frames = ultra_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert!(
        ultra_frames > 0,
        "expected hover animation frames on Button under Ultra"
    );

    // LowEnd and Off: hovering schedules zero animation frames.
    for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
        let win = cx.open_window(size(px(300.0), px(120.0)), move |_, _| HoverButtonsView {
            policy,
        });
        cx.run_until_parked();
        win.update(cx, |_, window, cx| {
            window.simulate_mouse_move(gpui_kit::point(px(35.0), px(35.0)), cx);
        })
        .unwrap();
        cx.run_until_parked();
        let raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            raf, 0,
            "expected zero hover frames under {:?} policy",
            policy.preset
        );
    }
}

#[test]
fn additive_a11y_builder_apis_and_focusable_control_metadata() {
    let theme = ComponentTheme::dark_default();

    let btn = Button::new("b1", "Connect", &theme)
        .a11y_label("Connect to production host")
        .a11y_role(ComponentA11yRole::Button)
        .a11y_selected(true)
        .focus_ring(true);
    let props = btn.a11y_props();
    assert_eq!(props.label.as_deref(), Some("Connect to production host"));
    assert_eq!(props.role, Some(ComponentA11yRole::Button));
    assert_eq!(props.selected, Some(true));
    assert!(props.focus_ring);
    assert!(btn.is_focusable());
    assert_eq!(btn.tab_index(), 0);

    let disabled_btn = Button::new("b2", "Locked", &theme).disabled(true);
    assert!(!disabled_btn.is_focusable());
    assert_eq!(disabled_btn.tab_index(), -1);

    let modal = Modal::new("m1", &theme)
        .title("Confirm Paste")
        .subtitle("12 lines")
        .focus_ring(true);
    let modal_props = modal.a11y_props();
    assert_eq!(modal_props.label.as_deref(), Some("Confirm Paste"));
    assert_eq!(modal_props.role, Some(ComponentA11yRole::Dialog));
    assert!(modal_props.modal);
    assert!(modal_props.focus_ring);

    let tab = TabPill::new("t1", "prod-api", true, &theme)
        .a11y_label("Production API tab")
        .a11y_selected(true);
    let tab_props = tab.a11y_props();
    assert_eq!(tab_props.role, Some(ComponentA11yRole::Tab));
    assert_eq!(tab_props.selected, Some(true));
    assert_eq!(tab.tab_index(), 0);

    let inactive_tab = TabPill::new("t2", "staging", false, &theme);
    assert_eq!(inactive_tab.tab_index(), -1);

    let row = ListRow::new("r1", "ubuntu@10.0.0.1", &theme)
        .subtitle("SSH 路 22")
        .a11y_selected(true);
    let row_props = row.a11y_props();
    assert_eq!(row_props.role, Some(ComponentA11yRole::ListItem));
    assert_eq!(row_props.selected, Some(true));

    let input = TextInput::new("i1", "echo hi", &theme)
        .placeholder("Command")
        .a11y_label("Command filter")
        .focus_ring(true);
    let input_props = input.a11y_props();
    assert_eq!(input_props.role, Some(ComponentA11yRole::TextField));
    assert_eq!(input_props.label.as_deref(), Some("Command filter"));
    assert!(input_props.focus_ring);

    let search =
        SearchInput::new("s1", "err", "icons/search.svg", &theme).placeholder("Search terminal");
    assert_eq!(
        search.a11y_props().role,
        Some(ComponentA11yRole::SearchField)
    );

    let secret = SecretInput::new(
        "p1",
        "hunter2",
        false,
        "icons/eye.svg",
        "icons/eye-off.svg",
        &theme,
    )
    .a11y_label("SSH passphrase");
    assert_eq!(
        secret.a11y_props().role,
        Some(ComponentA11yRole::PasswordField)
    );

    let chk = Checkbox::new("c1", true, "icons/check.svg", &theme).label("Remember host");
    assert_eq!(chk.a11y_props().checked, Some(true));
    assert_eq!(chk.a11y_props().role, Some(ComponentA11yRole::Checkbox));
}

#[gpui_kit::test]
fn components_handle_keyboard_activation_escape_and_roving_arrows(cx: &mut TestAppContext) {
    use gpui_kit::{FocusHandle, KeyDownEvent, Keystroke, Modifiers, PlatformInput};

    struct KeyboardA11yHarness {
        btn_focus: FocusHandle,
        modal_focus: FocusHandle,
        seg_focus: FocusHandle,
        tab_focus: FocusHandle,
        list_focus: FocusHandle,
        btn_clicks: Rc<Cell<usize>>,
        modal_dismisses: Rc<Cell<usize>>,
        seg_index: Rc<Cell<usize>>,
        tab_roving: Rc<Cell<Option<RovingDirection>>>,
        list_roving: Rc<Cell<Option<RovingDirection>>>,
    }

    impl Render for KeyboardA11yHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let p = MotionPolicy::instant();
            let btn_clicks = Rc::clone(&self.btn_clicks);
            let modal_dismisses = Rc::clone(&self.modal_dismisses);
            let seg_index = Rc::clone(&self.seg_index);
            let tab_roving = Rc::clone(&self.tab_roving);
            let list_roving = Rc::clone(&self.list_roving);

            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    Button::new("kb-btn", "Run", &theme)
                        .motion(p)
                        .focus_handle(self.btn_focus.clone())
                        .on_click(move |_, _| btn_clicks.set(btn_clicks.get() + 1)),
                )
                .child(
                    SegmentedControl::new(
                        "kb-seg",
                        vec![
                            SegmentedItem::new("One"),
                            SegmentedItem::new("Two").disabled(true),
                            SegmentedItem::new("Three"),
                        ],
                        self.seg_index.get(),
                        &theme,
                    )
                    .motion(p)
                    .focus_handle(self.seg_focus.clone())
                    .on_change(move |idx, _, _| seg_index.set(idx)),
                )
                .child(
                    TabPill::new("kb-tab", "Tab 1", true, &theme)
                        .motion(p)
                        .focus_handle(self.tab_focus.clone())
                        .on_roving_key(move |dir, _, _| tab_roving.set(Some(dir))),
                )
                .child(
                    ListRow::new("kb-row", "Host A", &theme)
                        .motion(p)
                        .focus_handle(self.list_focus.clone())
                        .on_roving_key(move |dir, _, _| list_roving.set(Some(dir))),
                )
                .child(
                    Modal::new("kb-modal", &theme)
                        .title("Dialog")
                        .motion(p)
                        .focus_handle(self.modal_focus.clone())
                        .on_dismiss(move |_, _| modal_dismisses.set(modal_dismisses.get() + 1))
                        .child(div().child("Body")),
                )
        }
    }

    let btn_clicks = Rc::new(Cell::new(0));
    let modal_dismisses = Rc::new(Cell::new(0));
    let seg_index = Rc::new(Cell::new(0));
    let tab_roving = Rc::new(Cell::new(None));
    let list_roving = Rc::new(Cell::new(None));

    let win = cx.open_window(size(px(640.0), px(480.0)), {
        let (bc, md, si, tr, lr) = (
            Rc::clone(&btn_clicks),
            Rc::clone(&modal_dismisses),
            Rc::clone(&seg_index),
            Rc::clone(&tab_roving),
            Rc::clone(&list_roving),
        );
        move |_, cx| KeyboardA11yHarness {
            btn_focus: cx.focus_handle(),
            modal_focus: cx.focus_handle(),
            seg_focus: cx.focus_handle(),
            tab_focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            btn_clicks: bc,
            modal_dismisses: md,
            seg_index: si,
            tab_roving: tr,
            list_roving: lr,
        }
    });
    cx.run_until_parked();

    let press = |cx: &mut TestAppContext, key: &str| {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: Keystroke {
                        modifiers: Modifiers::default(),
                        key: key.to_string(),
                        key_char: None,
                    },
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    };

    let focus_and_draw =
        |cx: &mut TestAppContext, get_handle: fn(&KeyboardA11yHarness) -> FocusHandle| {
            let handle = win.read_with(cx, |v, _| get_handle(v)).unwrap();
            cx.update_window(win.into(), |_, window, cx| {
                window.focus(&handle, cx);
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };

    // Button: Enter and Space both activate on_click
    focus_and_draw(cx, |v| v.btn_focus.clone());
    press(cx, "enter");
    press(cx, "space");
    assert_eq!(btn_clicks.get(), 2);

    // SegmentedControl: Right arrow skips disabled index 1 and lands on 2
    focus_and_draw(cx, |v| v.seg_focus.clone());
    press(cx, "right");
    assert_eq!(seg_index.get(), 2);

    // TabPill: Right arrow triggers horizontal roving callback
    focus_and_draw(cx, |v| v.tab_focus.clone());
    press(cx, "right");
    assert_eq!(tab_roving.get(), Some(RovingDirection::Next));

    // ListRow: Down arrow triggers vertical roving callback
    focus_and_draw(cx, |v| v.list_focus.clone());
    press(cx, "down");
    assert_eq!(list_roving.get(), Some(RovingDirection::Next));

    // Modal: Escape triggers on_dismiss
    focus_and_draw(cx, |v| v.modal_focus.clone());
    press(cx, "escape");
    assert_eq!(modal_dismisses.get(), 1);
}

#[gpui_kit::test]
fn setting_row_with_compact_segmented_control_preserves_label_width(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels, canvas};
    use std::cell::RefCell;

    struct RowHarness {
        row_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        ctrl_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl Render for RowHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let rb = Rc::clone(&self.row_bounds);
            let cb = Rc::clone(&self.ctrl_bounds);

            let seg = div()
                .relative()
                .flex_shrink_0()
                .child(
                    SegmentedControl::new(
                        "seg-compact-row",
                        vec![
                            SegmentedItem::new("Low"),
                            SegmentedItem::new("Med"),
                            SegmentedItem::new("High"),
                        ],
                        1,
                        &theme,
                    )
                    .compact()
                    .size(ControlSize::Sm)
                    .motion(policy),
                )
                .child(
                    canvas(
                        move |bounds, _, _| *cb.borrow_mut() = Some(bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

            let row = div()
                .relative()
                .w_full()
                .child(
                    SettingRow::new("sr-1", "Font ligatures", &theme)
                        .subtitle("Controls shaping behavior")
                        .control(seg)
                        .motion(policy),
                )
                .child(
                    canvas(
                        move |bounds, _, _| *rb.borrow_mut() = Some(bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

            div()
                .w(px(520.0))
                .p(px(16.0))
                .child(SettingsGroup::new(&theme).motion(policy).child(row))
        }
    }

    let row_bounds = Rc::new(RefCell::new(None));
    let ctrl_bounds = Rc::new(RefCell::new(None));
    let win = cx.open_window(size(px(600.0), px(300.0)), {
        let (rb, cb) = (Rc::clone(&row_bounds), Rc::clone(&ctrl_bounds));
        move |_, _| RowHarness {
            row_bounds: rb,
            ctrl_bounds: cb,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let rb = row_bounds.borrow().expect("SettingRow should prepaint");
    let cb = ctrl_bounds.borrow().expect("control should prepaint");
    let label_col_w = f32::from(rb.size.width) - f32::from(cb.size.width) - 24.0 - 14.0;
    assert!(
        label_col_w > 150.0,
        "label column must stay > 150px wide, got {label_col_w} (row={}, ctrl={})",
        f32::from(rb.size.width),
        f32::from(cb.size.width)
    );
    assert!(
        f32::from(rb.size.height) < 60.0,
        "SettingRow height must stay < 60px (no vertical squishing), got {}",
        f32::from(rb.size.height)
    );
}

#[gpui_kit::test]
fn compact_segmented_control_aligns_pill_to_variable_width_segments(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels};
    use std::cell::RefCell;

    struct SegHarness {
        active: usize,
        pill_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl Render for SegHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            div().p(px(16.0)).flex().items_center().child(
                SegmentedControl::new(
                    "seg-var-width",
                    vec![
                        SegmentedItem::new("A"),
                        SegmentedItem::new("Very Long Label Option"),
                        SegmentedItem::new("B"),
                    ],
                    self.active,
                    &theme,
                )
                .full_width(false)
                .motion(MotionPolicy::instant())
                .with_pill_bounds_probe(Rc::clone(&self.pill_bounds)),
            )
        }
    }

    let probe = Rc::new(RefCell::new(None));
    let win = cx.open_window(size(px(640.0), px(120.0)), {
        let probe = Rc::clone(&probe);
        move |_, _| SegHarness {
            active: 0,
            pill_bounds: probe,
        }
    });

    let mut measured = Vec::new();
    for idx in 0..3 {
        win.update(cx, |v, _, cx| {
            v.active = idx;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let b = probe.borrow().expect("pill bounds should be measured");
        measured.push(b);
    }

    // Origins strictly advance across segments 0 -> 1 -> 2.
    assert!(
        f32::from(measured[1].origin.x) > f32::from(measured[0].origin.x),
        "pill x must advance from 0 to 1: {:?} vs {:?}",
        measured[0],
        measured[1]
    );
    assert!(
        f32::from(measured[2].origin.x) > f32::from(measured[1].origin.x),
        "pill x must advance from 1 to 2: {:?} vs {:?}",
        measured[1],
        measured[2]
    );
    // Contiguous flush edges: seg[i].right() == seg[i+1].left().
    assert!(
        (f32::from(measured[0].right()) - f32::from(measured[1].origin.x)).abs() < 1.0,
        "pill 0 right must touch pill 1 left: {} vs {}",
        f32::from(measured[0].right()),
        f32::from(measured[1].origin.x)
    );
    assert!(
        (f32::from(measured[1].right()) - f32::from(measured[2].origin.x)).abs() < 1.0,
        "pill 1 right must touch pill 2 left: {} vs {}",
        f32::from(measured[1].right()),
        f32::from(measured[2].origin.x)
    );
    // Variable width: middle segment ("Very Long Label Option") is noticeably wider than "A" and "B".
    assert!(
        f32::from(measured[1].size.width) > f32::from(measured[0].size.width) + 30.0,
        "middle pill must hug long label width: {} vs {}",
        f32::from(measured[1].size.width),
        f32::from(measured[0].size.width)
    );
    assert!(
        (f32::from(measured[0].size.width) - f32::from(measured[2].size.width)).abs() < 4.0,
        "short outer pills should have similar widths: {} vs {}",
        f32::from(measured[0].size.width),
        f32::from(measured[2].size.width)
    );
}

#[gpui_kit::test]
fn chip_button_and_badge_respect_compact_typography_scaling(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels, canvas};
    use std::cell::RefCell;

    struct SizingProbeHarness {
        chip_widths: Rc<RefCell<[f32; 4]>>,
        button_widths: Rc<RefCell<[f32; 4]>>,
        badge_bounds: Rc<RefCell<[Bounds<Pixels>; 3]>>,
    }

    impl Render for SizingProbeHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let t = ComponentTheme::dark_default();
            let p = MotionPolicy::instant();
            let sizes = [
                ControlSize::Xs,
                ControlSize::Sm,
                ControlSize::Md,
                ControlSize::Lg,
            ];

            let mut chip_row = div().flex().items_center().gap(px(8.0));
            let mut button_row = div().flex().items_center().gap(px(8.0));
            for (idx, sz) in sizes.into_iter().enumerate() {
                let cw = Rc::clone(&self.chip_widths);
                chip_row = chip_row.child(
                    div()
                        .relative()
                        .child(
                            Chip::new(("chip-scale", idx), "Containers", &t)
                                .size(sz)
                                .icon("icons/server.svg")
                                .bordered(true)
                                .motion(p),
                        )
                        .child(
                            canvas(
                                move |b, _, _| cw.borrow_mut()[idx] = f32::from(b.size.width),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                );

                let bw = Rc::clone(&self.button_widths);
                button_row = button_row.child(
                    div()
                        .relative()
                        .child(
                            Button::new(("btn-scale", idx), "Containers", &t)
                                .size(sz)
                                .icon("icons/server.svg")
                                .motion(p),
                        )
                        .child(
                            canvas(
                                move |b, _, _| bw.borrow_mut()[idx] = f32::from(b.size.width),
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                );
            }

            let mut badge_row = div().flex().items_center().gap(px(8.0));
            for (idx, sz) in [ControlSize::Xs, ControlSize::Sm, ControlSize::Md]
                .into_iter()
                .enumerate()
            {
                let bb = Rc::clone(&self.badge_bounds);
                badge_row = badge_row.child(
                    div()
                        .relative()
                        .child(Badge::new("Telnet", &t).size(sz))
                        .child(
                            canvas(move |b, _, _| bb.borrow_mut()[idx] = b, |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                );
            }

            div()
                .size_full()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(chip_row)
                .child(button_row)
                .child(badge_row)
        }
    }

    let chip_widths = Rc::new(RefCell::new([0.0; 4]));
    let button_widths = Rc::new(RefCell::new([0.0; 4]));
    let badge_bounds = Rc::new(RefCell::new([Bounds::default(); 3]));

    let win = cx.open_window(size(px(900.0), px(300.0)), {
        let (cw, bw, bb) = (
            Rc::clone(&chip_widths),
            Rc::clone(&button_widths),
            Rc::clone(&badge_bounds),
        );
        move |_, _| SizingProbeHarness {
            chip_widths: cw,
            button_widths: bw,
            badge_bounds: bb,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let cw = *chip_widths.borrow();
    let bw = *button_widths.borrow();
    let bb = *badge_bounds.borrow();

    for idx in 0..3 {
        assert!(
            cw[idx] > 0.0 && cw[idx] < cw[idx + 1],
            "Chip width must increase strictly with ControlSize (Xs < Sm < Md < Lg): {cw:?}"
        );
        assert!(
            bw[idx] > 0.0 && bw[idx] < bw[idx + 1],
            "Button width must increase strictly with ControlSize (Xs < Sm < Md < Lg): {bw:?}"
        );
    }

    let badge_xs_h = f32::from(bb[0].size.height);
    let badge_sm_h = f32::from(bb[1].size.height);
    let badge_md_h = f32::from(bb[2].size.height);
    assert!(
        badge_xs_h <= 17.0 && badge_xs_h < badge_sm_h && badge_sm_h < badge_md_h,
        "Badge heights must stay compact and monotonic across Xs/Sm/Md: {badge_xs_h}, {badge_sm_h}, {badge_md_h}"
    );
}

#[gpui_kit::test]
fn breadcrumb_checkbox_and_empty_state_keep_compact_typography_and_clamping(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Bounds, Pixels, SharedString, canvas};
    use std::cell::RefCell;

    struct KitWrappersHarness {
        crumb_clamped: Rc<RefCell<Bounds<Pixels>>>,
        crumb_unclamped: Rc<RefCell<Bounds<Pixels>>>,
        checkbox_bounds: Rc<RefCell<Bounds<Pixels>>>,
        empty_bounds: Rc<RefCell<Bounds<Pixels>>>,
    }

    impl Render for KitWrappersHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let t = ComponentTheme::dark_default();
            let p = MotionPolicy::instant();
            let long_seg = SharedString::new_static(
                "very-long-remote-directory-segment-name-for-sftp-breadcrumb",
            );
            let c_clamped = Rc::clone(&self.crumb_clamped);
            let c_unclamped = Rc::clone(&self.crumb_unclamped);
            let chk_b = Rc::clone(&self.checkbox_bounds);
            let emp_b = Rc::clone(&self.empty_bounds);

            div()
                .size_full()
                .p(px(12.0))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.0))
                .child(
                    div()
                        .relative()
                        .child(
                            BreadcrumbBar::new(
                                "bc-clamped",
                                vec![SharedString::new_static("root"), long_seg.clone()],
                                "icons/chevron-right.svg",
                                &t,
                            )
                            .segment_max_width(90.0)
                            .motion(p),
                        )
                        .child(
                            canvas(move |b, _, _| *c_clamped.borrow_mut() = b, |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            BreadcrumbBar::new(
                                "bc-unclamped",
                                vec![SharedString::new_static("root"), long_seg],
                                "icons/chevron-right.svg",
                                &t,
                            )
                            .motion(p),
                        )
                        .child(
                            canvas(
                                move |b, _, _| *c_unclamped.borrow_mut() = b,
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .child(
                            Checkbox::new("chk-compact", true, "icons/check.svg", &t)
                                .label("Remember choice")
                                .motion(p),
                        )
                        .child(
                            canvas(move |b, _, _| *chk_b.borrow_mut() = b, |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(px(260.0))
                        .child(
                            EmptyState::new("No hosts yet", &t)
                                .description("Add an SSH host to get started.")
                                .motion(p),
                        )
                        .child(
                            canvas(move |b, _, _| *emp_b.borrow_mut() = b, |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        ),
                )
        }
    }

    let crumb_clamped = Rc::new(RefCell::new(Bounds::default()));
    let crumb_unclamped = Rc::new(RefCell::new(Bounds::default()));
    let checkbox_bounds = Rc::new(RefCell::new(Bounds::default()));
    let empty_bounds = Rc::new(RefCell::new(Bounds::default()));

    let win = cx.open_window(size(px(900.0), px(400.0)), {
        let (cc, cu, cb, eb) = (
            Rc::clone(&crumb_clamped),
            Rc::clone(&crumb_unclamped),
            Rc::clone(&checkbox_bounds),
            Rc::clone(&empty_bounds),
        );
        move |_, _| KitWrappersHarness {
            crumb_clamped: cc,
            crumb_unclamped: cu,
            checkbox_bounds: cb,
            empty_bounds: eb,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let clamped_w = f32::from(crumb_clamped.borrow().size.width);
    let unclamped_w = f32::from(crumb_unclamped.borrow().size.width);
    assert!(
        clamped_w > 0.0 && clamped_w < unclamped_w - 40.0,
        "BreadcrumbBar::segment_max_width must actually clamp long segments: clamped={clamped_w}, unclamped={unclamped_w}"
    );

    let chk_h = f32::from(checkbox_bounds.borrow().size.height);
    assert!(
        chk_h > 0.0 && chk_h <= 22.0,
        "Checkbox single-line row height must stay compact (~15-18px): {chk_h}"
    );

    let emp_h = f32::from(empty_bounds.borrow().size.height);
    assert!(
        emp_h > 0.0 && emp_h <= 115.0,
        "EmptyState without icon/action must stay compact: {emp_h}"
    );
}

#[gpui_kit::test]
fn checkbox_stays_compact_hugs_content_and_toggles_via_pointer_and_keyboard(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{
        Bounds, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, PlatformInput,
        canvas, point,
    };
    use std::cell::RefCell;

    struct CheckboxInteractionHarness {
        checked: bool,
        toggles: Rc<Cell<usize>>,
        disabled_toggles: Rc<Cell<usize>>,
        focus_handle: FocusHandle,
        labeled_bounds: Rc<RefCell<Bounds<Pixels>>>,
        icon_only_bounds: Rc<RefCell<Bounds<Pixels>>>,
    }

    impl Render for CheckboxInteractionHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let toggles = Rc::clone(&self.toggles);
            let disabled_toggles = Rc::clone(&self.disabled_toggles);
            let labeled_bounds = Rc::clone(&self.labeled_bounds);
            let icon_only_bounds = Rc::clone(&self.icon_only_bounds);

            div()
                .w(px(440.0))
                .h(px(200.0))
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div().flex().items_center().child(
                        div()
                            .relative()
                            .child(
                                Checkbox::new(
                                    "chk-interactive",
                                    self.checked,
                                    "icons/check.svg",
                                    &theme,
                                )
                                .label("Always exit immediately")
                                .focus_ring(true)
                                .focus_handle(self.focus_handle.clone())
                                .motion(policy)
                                .on_toggle(move |_, _| {
                                    toggles.set(toggles.get() + 1);
                                }),
                            )
                            .child(
                                canvas(
                                    move |b, _, _| *labeled_bounds.borrow_mut() = b,
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    ),
                )
                .child(
                    div().flex().items_center().child(
                        div()
                            .relative()
                            .child(
                                Checkbox::new("chk-icon-only", true, "icons/check.svg", &theme)
                                    .disabled(true)
                                    .motion(policy)
                                    .on_toggle(move |_, _| {
                                        disabled_toggles.set(disabled_toggles.get() + 1);
                                    }),
                            )
                            .child(
                                canvas(
                                    move |b, _, _| *icon_only_bounds.borrow_mut() = b,
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    ),
                )
        }
    }

    let toggles = Rc::new(Cell::new(0));
    let disabled_toggles = Rc::new(Cell::new(0));
    let labeled_bounds = Rc::new(RefCell::new(Bounds::default()));
    let icon_only_bounds = Rc::new(RefCell::new(Bounds::default()));

    let win = cx.open_window(size(px(500.0), px(260.0)), {
        let t = Rc::clone(&toggles);
        let dt = Rc::clone(&disabled_toggles);
        let lb = Rc::clone(&labeled_bounds);
        let ib = Rc::clone(&icon_only_bounds);
        move |_, cx| CheckboxInteractionHarness {
            checked: false,
            toggles: t,
            disabled_toggles: dt,
            focus_handle: cx.focus_handle(),
            labeled_bounds: lb,
            icon_only_bounds: ib,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let lb = *labeled_bounds.borrow();
    let lb_w = f32::from(lb.size.width);
    let lb_h = f32::from(lb.size.height);
    assert!(
        (16.0..=22.0).contains(&lb_h),
        "labeled Checkbox height should stay compact (16..=22px): {lb_h}"
    );
    assert!(
        lb_w > 40.0 && lb_w < 300.0,
        "labeled Checkbox should hug its content width instead of stretching across the modal: {lb_w}"
    );

    let ib = *icon_only_bounds.borrow();
    let ib_w = f32::from(ib.size.width);
    let ib_h = f32::from(ib.size.height);
    assert!(
        (ib_w - 16.0).abs() <= 1.0 && (ib_h - 16.0).abs() <= 1.0,
        "label-less Checkbox should measure 16x16px: {ib_w}x{ib_h}"
    );

    // Keyboard Space and Enter toggle when the caller-supplied FocusHandle is focused.
    cx.update_window(win.into(), |view, window, cx| {
        let fh = view
            .downcast::<CheckboxInteractionHarness>()
            .unwrap()
            .read(cx)
            .focus_handle
            .clone();
        window.focus(&fh, cx);
    })
    .unwrap();
    for key in ["space", "enter"] {
        let keystroke = Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: None,
        };
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })
        .unwrap();
    }
    assert_eq!(
        toggles.get(),
        2,
        "Space and Enter should activate focused Checkbox"
    );

    // Pointer click on indicator box and on label text both toggle; disabled checkbox ignores clicks.
    let click_at = |cx: &mut TestAppContext, pos: gpui_kit::Point<Pixels>| {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent};
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
        .unwrap();
    };

    let box_pt = point(lb.origin.x + px(8.0), lb.origin.y + lb.size.height / 2.0);
    let label_pt = point(lb.origin.x + px(48.0), lb.origin.y + lb.size.height / 2.0);
    let disabled_pt = point(ib.origin.x + px(8.0), ib.origin.y + px(8.0));

    click_at(cx, box_pt);
    click_at(cx, label_pt);
    click_at(cx, disabled_pt);

    assert_eq!(
        toggles.get(),
        4,
        "clicking checkbox indicator and label should each trigger on_toggle"
    );
    assert_eq!(
        disabled_toggles.get(),
        0,
        "disabled checkbox must ignore clicks"
    );
}

#[gpui_kit::test]
fn mouse_clicking_switch_button_and_chip_preserves_parent_focus(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, FocusHandle, Modifiers, Pixels, canvas, point};
    use std::cell::Cell;

    struct FocusPreservationHarness {
        root_focus: FocusHandle,
        switch_checked: bool,
        clicks: Rc<Cell<usize>>,
        switch_bounds: Rc<Cell<Bounds<Pixels>>>,
        btn_bounds: Rc<Cell<Bounds<Pixels>>>,
        chip_bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl Render for FocusPreservationHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let sw_b = Rc::clone(&self.switch_bounds);
            let btn_b = Rc::clone(&self.btn_bounds);
            let chip_b = Rc::clone(&self.chip_bounds);
            let clicks_sw = Rc::clone(&self.clicks);
            let clicks_btn = Rc::clone(&self.clicks);
            let clicks_chip = Rc::clone(&self.clicks);
            let entity = cx.entity();

            let track_bounds = |slot: Rc<Cell<Bounds<Pixels>>>| {
                canvas(move |bounds, _, _| slot.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0()
            };

            div()
                .id("focus-root")
                .track_focus(&self.root_focus)
                .size_full()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .relative()
                        .w(px(60.0))
                        .h(px(24.0))
                        .child(track_bounds(sw_b))
                        .child(
                            Switch::new("test-plugin-switch", self.switch_checked, &theme)
                                .size(ControlSize::Sm)
                                .motion(policy)
                                .on_toggle(move |_, cx| {
                                    clicks_sw.set(clicks_sw.get() + 1);
                                    entity.update(cx, |this, cx| {
                                        this.switch_checked = !this.switch_checked;
                                        cx.notify();
                                    });
                                }),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(px(120.0))
                        .h(px(30.0))
                        .child(track_bounds(btn_b))
                        .child(
                            Button::new("test-action-btn", "Save", &theme)
                                .size(ControlSize::Sm)
                                .motion(policy)
                                .on_click(move |_, _| {
                                    clicks_btn.set(clicks_btn.get() + 1);
                                }),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(px(120.0))
                        .h(px(30.0))
                        .child(track_bounds(chip_b))
                        .child(
                            Chip::new("test-provider-chip", "OpenAI", &theme)
                                .size(ControlSize::Sm)
                                .motion(policy)
                                .on_click(move |_, _| {
                                    clicks_chip.set(clicks_chip.get() + 1);
                                }),
                        ),
                )
        }
    }

    let clicks = Rc::new(Cell::new(0));
    let switch_bounds = Rc::new(Cell::new(Bounds::default()));
    let btn_bounds = Rc::new(Cell::new(Bounds::default()));
    let chip_bounds = Rc::new(Cell::new(Bounds::default()));

    let (view, cx) = cx.add_window_view({
        let clicks = Rc::clone(&clicks);
        let switch_bounds = Rc::clone(&switch_bounds);
        let btn_bounds = Rc::clone(&btn_bounds);
        let chip_bounds = Rc::clone(&chip_bounds);
        move |window, cx| {
            let root_focus = cx.focus_handle();
            root_focus.focus(window, cx);
            FocusPreservationHarness {
                root_focus,
                switch_checked: false,
                clicks,
                switch_bounds,
                btn_bounds,
                chip_bounds,
            }
        }
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let root_focus = view.read_with(cx, |v, _| v.root_focus.clone());
    cx.update(|window, _| assert!(root_focus.is_focused(window)));

    for (name, slot) in [
        ("switch", &switch_bounds),
        ("button", &btn_bounds),
        ("chip", &chip_bounds),
    ] {
        let b = slot.get();
        let center = point(
            b.origin.x + b.size.width * 0.5,
            b.origin.y + b.size.height * 0.5,
        );
        cx.simulate_click(center, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, _| {
            assert!(
                root_focus.is_focused(window),
                "clicking {name} with the mouse must not steal focus from parent root"
            );
        });
    }
    assert_eq!(
        clicks.get(),
        3,
        "all three controls must still activate on click"
    );
}

#[gpui_kit::test]
fn toggle_row_switch_and_passive_chip_click_and_cursor_behavior(cx: &mut TestAppContext) {
    use gpui_kit::{
        Bounds, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
        MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, canvas, point,
    };
    use std::cell::Cell;

    struct ToggleAuditHarness {
        root_focus: FocusHandle,
        sw_focus: FocusHandle,
        row_checked: bool,
        standalone_checked: bool,
        row_toggles: Rc<Cell<usize>>,
        disabled_row_toggles: Rc<Cell<usize>>,
        passive_sw_parent_clicks: Rc<Cell<usize>>,
        standalone_toggles: Rc<Cell<usize>>,
        disabled_sw_toggles: Rc<Cell<usize>>,
        passive_chip_parent_clicks: Rc<Cell<usize>>,
        row_bounds: Rc<Cell<Bounds<Pixels>>>,
        disabled_row_bounds: Rc<Cell<Bounds<Pixels>>>,
        passive_sw_bounds: Rc<Cell<Bounds<Pixels>>>,
        standalone_sw_bounds: Rc<Cell<Bounds<Pixels>>>,
        disabled_sw_bounds: Rc<Cell<Bounds<Pixels>>>,
        passive_chip_bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl Render for ToggleAuditHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let entity = cx.entity();
            let entity_sw = cx.entity();

            let track = |slot: Rc<Cell<Bounds<Pixels>>>| {
                canvas(move |bounds, _, _| slot.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0()
            };

            let row_toggles = Rc::clone(&self.row_toggles);
            let disabled_row_toggles = Rc::clone(&self.disabled_row_toggles);
            let passive_sw_parent_clicks = Rc::clone(&self.passive_sw_parent_clicks);
            let standalone_toggles = Rc::clone(&self.standalone_toggles);
            let disabled_sw_toggles = Rc::clone(&self.disabled_sw_toggles);
            let passive_chip_parent_clicks = Rc::clone(&self.passive_chip_parent_clicks);

            div()
                .id("audit-root")
                .track_focus(&self.root_focus)
                .size_full()
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .relative()
                        .w(px(320.0))
                        .child(track(Rc::clone(&self.row_bounds)))
                        .child(
                            ToggleRow::new(
                                "audit-row-on",
                                "Enable Feature",
                                self.row_checked,
                                &theme,
                            )
                            .size(ControlSize::Sm)
                            .motion(policy)
                            .on_toggle(move |_, cx| {
                                row_toggles.set(row_toggles.get() + 1);
                                entity.update(cx, |this, cx| {
                                    this.row_checked = !this.row_checked;
                                    cx.notify();
                                });
                            }),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .w(px(320.0))
                        .child(track(Rc::clone(&self.disabled_row_bounds)))
                        .child(
                            ToggleRow::new("audit-row-disabled", "Locked Feature", true, &theme)
                                .size(ControlSize::Sm)
                                .disabled(true)
                                .motion(policy)
                                .on_toggle(move |_, _| {
                                    disabled_row_toggles.set(disabled_row_toggles.get() + 1);
                                }),
                        ),
                )
                .child(
                    div()
                        .id("passive-sw-parent")
                        .w(px(320.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .on_click(move |_, _, _| {
                            passive_sw_parent_clicks.set(passive_sw_parent_clicks.get() + 1);
                        })
                        .child("OOBE Plugin Row")
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(track(Rc::clone(&self.passive_sw_bounds)))
                                .child(
                                    Switch::new("audit-passive-sw", false, &theme)
                                        .size(ControlSize::Sm)
                                        .passive()
                                        .motion(policy),
                                ),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w(px(34.0))
                        .child(track(Rc::clone(&self.standalone_sw_bounds)))
                        .child(
                            Switch::new("audit-standalone-sw", self.standalone_checked, &theme)
                                .size(ControlSize::Sm)
                                .focus_handle(self.sw_focus.clone())
                                .motion(policy)
                                .on_toggle(move |_, cx| {
                                    standalone_toggles.set(standalone_toggles.get() + 1);
                                    entity_sw.update(cx, |this, cx| {
                                        this.standalone_checked = !this.standalone_checked;
                                        cx.notify();
                                    });
                                }),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w(px(34.0))
                        .child(track(Rc::clone(&self.disabled_sw_bounds)))
                        .child(
                            Switch::new("audit-disabled-sw", true, &theme)
                                .size(ControlSize::Sm)
                                .disabled(true)
                                .motion(policy)
                                .on_toggle(move |_, _| {
                                    disabled_sw_toggles.set(disabled_sw_toggles.get() + 1);
                                }),
                        ),
                )
                .child(
                    div()
                        .id("passive-chip-parent")
                        .w(px(220.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .on_click(move |_, _, _| {
                            passive_chip_parent_clicks.set(passive_chip_parent_clicks.get() + 1);
                        })
                        .child("Card")
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(track(Rc::clone(&self.passive_chip_bounds)))
                                .child(
                                    Chip::new("audit-passive-chip", "Installed", &theme)
                                        .size(ControlSize::Sm)
                                        .active(true)
                                        .motion(policy),
                                ),
                        ),
                )
        }
    }

    let row_toggles = Rc::new(Cell::new(0));
    let disabled_row_toggles = Rc::new(Cell::new(0));
    let passive_sw_parent_clicks = Rc::new(Cell::new(0));
    let standalone_toggles = Rc::new(Cell::new(0));
    let disabled_sw_toggles = Rc::new(Cell::new(0));
    let passive_chip_parent_clicks = Rc::new(Cell::new(0));
    let row_bounds = Rc::new(Cell::new(Bounds::default()));
    let disabled_row_bounds = Rc::new(Cell::new(Bounds::default()));
    let passive_sw_bounds = Rc::new(Cell::new(Bounds::default()));
    let standalone_sw_bounds = Rc::new(Cell::new(Bounds::default()));
    let disabled_sw_bounds = Rc::new(Cell::new(Bounds::default()));
    let passive_chip_bounds = Rc::new(Cell::new(Bounds::default()));

    let win = cx.open_window(size(px(640.0), px(480.0)), {
        let row_toggles = Rc::clone(&row_toggles);
        let disabled_row_toggles = Rc::clone(&disabled_row_toggles);
        let passive_sw_parent_clicks = Rc::clone(&passive_sw_parent_clicks);
        let standalone_toggles = Rc::clone(&standalone_toggles);
        let disabled_sw_toggles = Rc::clone(&disabled_sw_toggles);
        let passive_chip_parent_clicks = Rc::clone(&passive_chip_parent_clicks);
        let row_bounds = Rc::clone(&row_bounds);
        let disabled_row_bounds = Rc::clone(&disabled_row_bounds);
        let passive_sw_bounds = Rc::clone(&passive_sw_bounds);
        let standalone_sw_bounds = Rc::clone(&standalone_sw_bounds);
        let disabled_sw_bounds = Rc::clone(&disabled_sw_bounds);
        let passive_chip_bounds = Rc::clone(&passive_chip_bounds);
        move |window, cx| {
            let root_focus = cx.focus_handle();
            let sw_focus = cx.focus_handle();
            root_focus.focus(window, cx);
            ToggleAuditHarness {
                root_focus,
                sw_focus,
                row_checked: false,
                standalone_checked: false,
                row_toggles,
                disabled_row_toggles,
                passive_sw_parent_clicks,
                standalone_toggles,
                disabled_sw_toggles,
                passive_chip_parent_clicks,
                row_bounds,
                disabled_row_bounds,
                passive_sw_bounds,
                standalone_sw_bounds,
                disabled_sw_bounds,
                passive_chip_bounds,
            }
        }
    });
    cx.run_until_parked();

    let (root_focus, sw_focus) = win
        .read_with(cx, |v, _| (v.root_focus.clone(), v.sw_focus.clone()))
        .expect("read focus handles");

    let cursor_at = |cx: &mut TestAppContext, pos: Point<Pixels>| -> String {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: pos,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
        .expect("dispatch mouse move");
        cx.run_until_parked();
        cx.update(|cx| {
            let state = cx.debug_state();
            state["windows"][0]["cursor_style"]
                .as_str()
                .unwrap_or("Arrow")
                .to_string()
        })
    };
    let click_at = |cx: &mut TestAppContext, pos: Point<Pixels>| {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
        .expect("dispatch click");
        cx.run_until_parked();
    };
    let center_of = |b: Bounds<Pixels>| {
        point(
            b.origin.x + b.size.width * 0.5,
            b.origin.y + b.size.height * 0.5,
        )
    };
    let switch_pill_of_row = |b: Bounds<Pixels>| {
        point(
            b.origin.x + b.size.width - px(18.0),
            b.origin.y + b.size.height * 0.5,
        )
    };

    // 1. Enabled ToggleRow: hover over embedded switch pill shows PointingHand, click toggles & keeps parent focus.
    let row_pt = switch_pill_of_row(row_bounds.get());
    assert_eq!(
        cursor_at(cx, row_pt),
        "PointingHand",
        "enabled ToggleRow switch pill must show PointingHand"
    );
    click_at(cx, row_pt);
    assert_eq!(row_toggles.get(), 1);
    assert!(win.read_with(cx, |v, _| v.row_checked).expect("read row"));
    cx.update_window(win.into(), |_, window, _| {
        assert!(
            root_focus.is_focused(window),
            "clicking ToggleRow switch pill must preserve parent focus"
        );
    })
    .expect("check root focus");

    // 2. Disabled ToggleRow: Arrow cursor (never OperationNotAllowed), click is inert.
    let dis_row_pt = switch_pill_of_row(disabled_row_bounds.get());
    assert_eq!(
        cursor_at(cx, dis_row_pt),
        "Arrow",
        "disabled ToggleRow switch pill must show Arrow, not OperationNotAllowed"
    );
    click_at(cx, dis_row_pt);
    assert_eq!(disabled_row_toggles.get(), 0);

    // 3. Passive Switch inside clickable parent (OOBE pattern): PointingHand, click bubbles to parent.
    let passive_sw_pt = center_of(passive_sw_bounds.get());
    assert_eq!(
        cursor_at(cx, passive_sw_pt),
        "PointingHand",
        "passive Switch inside clickable row must inherit PointingHand"
    );
    click_at(cx, passive_sw_pt);
    assert_eq!(passive_sw_parent_clicks.get(), 1);

    // 4. Standalone enabled Switch with explicit focus_handle: PointingHand, click + Space/Enter toggle.
    let sw_pt = center_of(standalone_sw_bounds.get());
    assert_eq!(
        cursor_at(cx, sw_pt),
        "PointingHand",
        "enabled standalone Switch must show PointingHand"
    );
    click_at(cx, sw_pt);
    assert_eq!(standalone_toggles.get(), 1);

    cx.update_window(win.into(), |_, window, cx| {
        sw_focus.focus(window, cx);
        assert!(sw_focus.is_focused(window));
    })
    .expect("focus standalone switch");
    cx.run_until_parked();
    for key in ["space", "enter"] {
        let keystroke = Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: None,
        };
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })
        .expect("dispatch key");
        cx.run_until_parked();
    }
    assert_eq!(
        standalone_toggles.get(),
        3,
        "Space and Enter must activate standalone Switch with explicit focus_handle"
    );

    // 5. Standalone disabled Switch: Arrow cursor (never OperationNotAllowed), click is inert.
    let dis_sw_pt = center_of(disabled_sw_bounds.get());
    assert_eq!(
        cursor_at(cx, dis_sw_pt),
        "Arrow",
        "disabled standalone Switch must show Arrow, not OperationNotAllowed"
    );
    click_at(cx, dis_sw_pt);
    assert_eq!(disabled_sw_toggles.get(), 0);

    // 6. Passive Chip inside clickable parent: PointingHand, click bubbles to parent.
    let passive_chip_pt = center_of(passive_chip_bounds.get());
    assert_eq!(
        cursor_at(cx, passive_chip_pt),
        "PointingHand",
        "passive Chip inside clickable row must inherit PointingHand"
    );
    click_at(cx, passive_chip_pt);
    assert_eq!(passive_chip_parent_clicks.get(), 1);
}

#[test]
fn tab_and_segmented_hover_and_selected_colors_meet_wcag_and_never_invert() {
    use gpui_kit::rgba;

    // Verify scale_hsla_alpha scales existing alpha multiplicatively rather than overwriting it.
    let translucent = ComponentTheme::dark_default().control_hover;
    let scaled = scale_hsla_alpha(translucent, 0.5);
    assert!(
        (scaled.a - translucent.a * 0.5).abs() < 1e-4,
        "scale_hsla_alpha must multiply existing alpha ({} * 0.5), got {}",
        translucent.a,
        scaled.a
    );

    let mut light_bright_accent = ComponentTheme::light_default();
    light_bright_accent.accent = rgba(0x38BDF8FF).into();
    light_bright_accent.accent_subtle = light_bright_accent.accent.alpha(0.16);

    let mut dark_deep_accent = ComponentTheme::dark_default();
    dark_deep_accent.accent = rgba(0x1D4ED8FF).into();
    dark_deep_accent.accent_subtle = dark_deep_accent.accent.alpha(0.18);

    let cases: [(&str, ComponentTheme); 6] = [
        ("dark_default", ComponentTheme::dark_default()),
        ("light_default", ComponentTheme::light_default()),
        (
            "high_contrast_dark_default",
            ComponentTheme::high_contrast_dark_default(),
        ),
        (
            "high_contrast_light_default",
            ComponentTheme::high_contrast_light_default(),
        ),
        ("light_bright_accent", light_bright_accent),
        ("dark_deep_accent", dark_deep_accent),
    ];

    for (name, theme) in cases {
        let min_ratio = if theme.high_contrast { 7.0 } else { 4.5 };
        let backdrops = [
            ("surface", theme.surface.alpha(1.0)),
            ("bg", theme.bg.alpha(1.0)),
        ];

        for pill_style in [SegmentedPillStyle::Elevated, SegmentedPillStyle::Accent] {
            let colors = resolve_segmented_colors(&theme, pill_style, false);

            // Guard directly against the `.alpha(0.85)` inverted/opaque hover fill regression.
            if !theme.high_contrast {
                assert!(
                    colors.unselected_hover_bg.a <= 0.25,
                    "[{name} {pill_style:?}] unselected hover bg alpha {} is too opaque (inverted fg-on-fg risk)",
                    colors.unselected_hover_bg.a
                );
            }

            for (bd_name, backdrop) in backdrops {
                let track_bg = composite_hsla_over(colors.track_bg, backdrop);
                let hover_bg = composite_hsla_over(colors.unselected_hover_bg, track_bg);
                let pressed_bg = composite_hsla_over(colors.unselected_pressed_bg, track_bg);
                let pill_bg = composite_hsla_over(colors.pill_bg, track_bg);

                // Hover background must stay on the theme's light/dark side (never bright white in
                // dark mode or dark charcoal in light mode).
                let hover_lum = hsla_relative_luminance(hover_bg);
                if theme.is_light {
                    assert!(
                        hover_lum > 0.50,
                        "[{name} {pill_style:?} {bd_name}] light hover bg luminance {hover_lum:.3} inverted dark"
                    );
                } else {
                    assert!(
                        hover_lum < 0.30,
                        "[{name} {pill_style:?} {bd_name}] dark hover bg luminance {hover_lum:.3} inverted bright"
                    );
                }

                let hover_ratio = hsla_contrast_ratio(
                    composite_hsla_over(colors.unselected_hover_fg, hover_bg),
                    hover_bg,
                );
                assert!(
                    hover_ratio >= min_ratio,
                    "[{name} {pill_style:?} {bd_name}] unselected hover contrast {hover_ratio:.2} < {min_ratio}"
                );

                let pressed_ratio = hsla_contrast_ratio(
                    composite_hsla_over(colors.unselected_hover_fg, pressed_bg),
                    pressed_bg,
                );
                assert!(
                    pressed_ratio >= min_ratio,
                    "[{name} {pill_style:?} {bd_name}] unselected pressed contrast {pressed_ratio:.2} < {min_ratio}"
                );

                let selected_ratio =
                    hsla_contrast_ratio(composite_hsla_over(colors.selected_fg, pill_bg), pill_bg);
                assert!(
                    selected_ratio >= min_ratio,
                    "[{name} {pill_style:?} {bd_name}] selected contrast {selected_ratio:.2} < {min_ratio}"
                );

                let selected_hover_bg = composite_hsla_over(colors.selected_hover_bg, pill_bg);
                let selected_hover_ratio = hsla_contrast_ratio(
                    composite_hsla_over(colors.selected_hover_fg, selected_hover_bg),
                    selected_hover_bg,
                );
                assert!(
                    selected_hover_ratio >= min_ratio,
                    "[{name} {pill_style:?} {bd_name}] selected hover contrast {selected_hover_ratio:.2} < {min_ratio}"
                );

                if theme.high_contrast {
                    let unsel_ratio = hsla_contrast_ratio(
                        composite_hsla_over(colors.unselected_fg, track_bg),
                        track_bg,
                    );
                    assert!(
                        unsel_ratio >= 7.0,
                        "[{name} {pill_style:?} {bd_name}] HC unselected contrast {unsel_ratio:.2} < 7.0"
                    );
                }
            }
        }

        // SegmentedOption contrast verification
        let opt = resolve_segmented_option_colors(&theme, false);
        if !theme.high_contrast {
            assert!(opt.unselected_hover_bg.a <= 0.25);
        }
        for (bd_name, backdrop) in backdrops {
            let hover_bg = composite_hsla_over(opt.unselected_hover_bg, backdrop);
            let sel_bg = composite_hsla_over(opt.selected_bg, backdrop);
            let hover_ratio = hsla_contrast_ratio(
                composite_hsla_over(opt.unselected_hover_fg, hover_bg),
                hover_bg,
            );
            let sel_ratio =
                hsla_contrast_ratio(composite_hsla_over(opt.selected_fg, sel_bg), sel_bg);
            assert!(
                hover_ratio >= min_ratio,
                "[{name} {bd_name}] SegmentedOption hover contrast {hover_ratio:.2} < {min_ratio}"
            );
            assert!(
                sel_ratio >= min_ratio,
                "[{name} {bd_name}] SegmentedOption selected contrast {sel_ratio:.2} < {min_ratio}"
            );
            if theme.high_contrast {
                let unsel_ratio =
                    hsla_contrast_ratio(composite_hsla_over(opt.unselected_fg, backdrop), backdrop);
                assert!(
                    unsel_ratio >= 7.0,
                    "[{name} {bd_name}] HC SegmentedOption unselected contrast {unsel_ratio:.2} < 7.0"
                );
            }
        }

        // TabPill contrast verification
        let tab = resolve_tab_pill_colors(&theme);
        if !theme.high_contrast {
            assert!(tab.unselected_hover_bg.a <= 0.25);
        }
        for (bd_name, backdrop) in backdrops {
            let hover_bg = composite_hsla_over(tab.unselected_hover_bg, backdrop);
            let pressed_bg = composite_hsla_over(tab.unselected_pressed_bg, backdrop);
            let sel_bg = composite_hsla_over(tab.selected_bg, backdrop);
            let hover_ratio = hsla_contrast_ratio(
                composite_hsla_over(tab.unselected_hover_fg, hover_bg),
                hover_bg,
            );
            let pressed_ratio = hsla_contrast_ratio(
                composite_hsla_over(tab.unselected_hover_fg, pressed_bg),
                pressed_bg,
            );
            let sel_ratio =
                hsla_contrast_ratio(composite_hsla_over(tab.selected_fg, sel_bg), sel_bg);
            assert!(
                hover_ratio >= min_ratio,
                "[{name} {bd_name}] TabPill hover contrast {hover_ratio:.2} < {min_ratio}"
            );
            assert!(
                pressed_ratio >= min_ratio,
                "[{name} {bd_name}] TabPill pressed contrast {pressed_ratio:.2} < {min_ratio}"
            );
            assert!(
                sel_ratio >= min_ratio,
                "[{name} {bd_name}] TabPill selected contrast {sel_ratio:.2} < {min_ratio}"
            );
            if theme.high_contrast {
                let unsel_ratio =
                    hsla_contrast_ratio(composite_hsla_over(tab.unselected_fg, backdrop), backdrop);
                assert!(
                    unsel_ratio >= 7.0,
                    "[{name} {bd_name}] HC TabPill unselected contrast {unsel_ratio:.2} < 7.0"
                );
            }
        }

        // NavRailItem contrast verification
        let nav = resolve_nav_rail_colors(&theme, false);
        if !theme.high_contrast {
            assert!(nav.unselected_hover_bg.a <= 0.25);
        }
        for (bd_name, backdrop) in backdrops {
            let hover_bg = composite_hsla_over(nav.unselected_hover_bg, backdrop);
            let sel_bg = composite_hsla_over(nav.selected_bg, backdrop);
            let sel_hover_bg = composite_hsla_over(nav.selected_hover_bg, backdrop);
            assert!(
                hsla_contrast_ratio(
                    composite_hsla_over(nav.unselected_hover_fg, hover_bg),
                    hover_bg
                ) >= min_ratio,
                "[{name} {bd_name}] NavRailItem hover contrast < {min_ratio}"
            );
            assert!(
                hsla_contrast_ratio(composite_hsla_over(nav.selected_fg, sel_bg), sel_bg)
                    >= min_ratio,
                "[{name} {bd_name}] NavRailItem selected contrast < {min_ratio}"
            );
            assert!(
                hsla_contrast_ratio(
                    composite_hsla_over(nav.selected_fg, sel_hover_bg),
                    sel_hover_bg
                ) >= min_ratio,
                "[{name} {bd_name}] NavRailItem selected hover contrast < {min_ratio}"
            );
        }
    }
}

#[gpui_kit::test]
fn segmented_and_tab_hover_animates_on_ultra_and_snaps_with_zero_frames_on_low_end_and_off(
    cx: &mut TestAppContext,
) {
    struct HoverSegTabView {
        theme: ComponentTheme,
        policy: MotionPolicy,
    }

    impl Render for HoverSegTabView {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(self.theme.scale().rem_size());
            let t = &self.theme;
            let p = self.policy;
            div()
                .size_full()
                .bg(t.surface)
                .relative()
                .child(
                    div()
                        .absolute()
                        .left(px(16.0))
                        .top(px(16.0))
                        .w(px(300.0))
                        .child(
                            SegmentedControl::new(
                                "hover-seg-accent",
                                vec![
                                    SegmentedItem::new("Overview"),
                                    SegmentedItem::new("Terminal"),
                                    SegmentedItem::new("Remote"),
                                ],
                                2,
                                t,
                            )
                            .size(ControlSize::Sm)
                            .pill_style(SegmentedPillStyle::Accent)
                            .motion(p),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(16.0))
                        .top(px(64.0))
                        .w(px(200.0))
                        .flex()
                        .gap(px(4.0))
                        .child(
                            SegmentedOption::new("hover-opt-a", "A", false, t)
                                .size(ControlSize::Sm)
                                .motion(p),
                        )
                        .child(
                            SegmentedOption::new("hover-opt-b", "B", true, t)
                                .size(ControlSize::Sm)
                                .motion(p),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(16.0))
                        .top(px(110.0))
                        .flex()
                        .gap(px(6.0))
                        .child(TabPill::new("hover-tab-0", "zsh", false, t).motion(p))
                        .child(TabPill::new("hover-tab-1", "prod", true, t).motion(p)),
                )
        }
    }

    // Ultra: hovering the middle unselected segment ("Terminal") triggers hover transition frames.
    let ultra_win = cx.open_window(size(px(380.0), px(180.0)), |_, _| HoverSegTabView {
        theme: ComponentTheme::dark_default(),
        policy: MotionPolicy::ultra(),
    });
    cx.run_until_parked();
    ultra_win
        .update(cx, |_, window, cx| {
            window.simulate_mouse_move(gpui_kit::point(px(166.0), px(28.0)), cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(32));
    let ultra_frames = ultra_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert!(
        ultra_frames > 0,
        "expected hover animation frames on unselected SegmentedControl item under Ultra"
    );

    // LowEnd and Off across Dark, Light, High-Contrast, Compact, and 1.5x scale:
    // hovering schedules zero animation frames while using zero-frame `.hover(...)` styling.
    let variants = [
        ComponentTheme::dark_default(),
        ComponentTheme::light_default().with_density(DensityMode::Compact),
        ComponentTheme::high_contrast_dark_default(),
        {
            let mut hc_light =
                ComponentTheme::high_contrast_light_default().with_density(DensityMode::Compact);
            hc_light.ui_scale = 1.5;
            hc_light
        },
    ];
    for theme in variants {
        for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
            let win = cx.open_window(size(px(460.0), px(220.0)), move |_, _| HoverSegTabView {
                theme,
                policy,
            });
            cx.run_until_parked();
            win.update(cx, |_, window, cx| {
                window.simulate_mouse_move(gpui_kit::point(px(166.0), px(30.0)), cx);
            })
            .unwrap();
            cx.run_until_parked();
            let raf = win
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            assert_eq!(
                raf, 0,
                "expected zero hover frames under {:?} policy (light={}, hc={}, compact={}, scale={})",
                policy.preset, theme.is_light, theme.high_contrast, theme.compact, theme.ui_scale
            );
        }
    }
}

#[gpui_kit::test]
fn list_row_trailing_buttons_stop_mouse_down_and_click_propagation(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels, canvas, point};

    struct RowButtonHarness {
        row_clicks: Rc<Cell<usize>>,
        edit_clicks: Rc<Cell<usize>>,
        btn_clicks: Rc<Cell<usize>>,
        row_bounds: Rc<Cell<Bounds<Pixels>>>,
        edit_bounds: Rc<Cell<Bounds<Pixels>>>,
        btn_bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl Render for RowButtonHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let row_clicks = Rc::clone(&self.row_clicks);
            let edit_clicks = Rc::clone(&self.edit_clicks);
            let btn_clicks = Rc::clone(&self.btn_clicks);
            let row_bounds = Rc::clone(&self.row_bounds);
            let edit_bounds = Rc::clone(&self.edit_bounds);
            let btn_bounds = Rc::clone(&self.btn_bounds);

            let track = |cell: Rc<Cell<Bounds<Pixels>>>| {
                canvas(move |b, _, _| cell.set(b), |_, (), _, _| {})
                    .absolute()
                    .inset_0()
            };

            div().w(px(480.0)).h(px(160.0)).p(px(12.0)).child(
                div()
                    .relative()
                    .w(px(420.0))
                    .child(track(row_bounds))
                    .child(
                        ListRow::new("prop-row", "RDP Server", &theme)
                            .subtitle("rdp://10.0.0.1:3389")
                            .motion(policy)
                            .on_click(move |_, _| {
                                row_clicks.set(row_clicks.get() + 1);
                            })
                            .trailing(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div().relative().child(track(edit_bounds)).child(
                                            IconButton::new("prop-edit", "icons/edit.svg", &theme)
                                                .variant(ButtonVariant::Ghost)
                                                .box_size(22.0)
                                                .icon_size(13.0)
                                                .motion(policy)
                                                .on_click(move |_, _| {
                                                    edit_clicks.set(edit_clicks.get() + 1);
                                                }),
                                        ),
                                    )
                                    .child(
                                        div().relative().child(track(btn_bounds)).child(
                                            Button::new("prop-btn", "Del", &theme)
                                                .variant(ButtonVariant::Ghost)
                                                .size(ControlSize::Xs)
                                                .motion(policy)
                                                .on_click(move |_, _| {
                                                    btn_clicks.set(btn_clicks.get() + 1);
                                                }),
                                        ),
                                    ),
                            ),
                    ),
            )
        }
    }

    let row_clicks = Rc::new(Cell::new(0));
    let edit_clicks = Rc::new(Cell::new(0));
    let btn_clicks = Rc::new(Cell::new(0));
    let row_bounds = Rc::new(Cell::new(Bounds::default()));
    let edit_bounds = Rc::new(Cell::new(Bounds::default()));
    let btn_bounds = Rc::new(Cell::new(Bounds::default()));

    let win = cx.open_window(size(px(480.0), px(160.0)), {
        let row_clicks = Rc::clone(&row_clicks);
        let edit_clicks = Rc::clone(&edit_clicks);
        let btn_clicks = Rc::clone(&btn_clicks);
        let row_bounds = Rc::clone(&row_bounds);
        let edit_bounds = Rc::clone(&edit_bounds);
        let btn_bounds = Rc::clone(&btn_bounds);
        move |_, _| RowButtonHarness {
            row_clicks,
            edit_clicks,
            btn_clicks,
            row_bounds,
            edit_bounds,
            btn_bounds,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let click_at = |win: gpui_kit::WindowHandle<RowButtonHarness>,
                    cx: &mut TestAppContext,
                    pos: gpui_kit::Point<Pixels>| {
        use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
        .unwrap();
        cx.run_until_parked();
    };

    // 1. Clicking IconButton must only fire IconButton, not ListRow.
    let eb = edit_bounds.get();
    assert!(f32::from(eb.size.width) > 0.0 && f32::from(eb.size.height) > 0.0);
    click_at(win, cx, eb.center());
    assert_eq!(edit_clicks.get(), 1);
    assert_eq!(btn_clicks.get(), 0);
    assert_eq!(row_clicks.get(), 0);

    // 2. Clicking Button must only fire Button, not ListRow.
    let bb = btn_bounds.get();
    assert!(f32::from(bb.size.width) > 0.0 && f32::from(bb.size.height) > 0.0);
    click_at(win, cx, bb.center());
    assert_eq!(edit_clicks.get(), 1);
    assert_eq!(btn_clicks.get(), 1);
    assert_eq!(row_clicks.get(), 0);

    // 3. Clicking the ListRow body fires only ListRow.
    let rb = row_bounds.get();
    click_at(win, cx, point(rb.origin.x + px(24.0), rb.center().y));
    assert_eq!(edit_clicks.get(), 1);
    assert_eq!(btn_clicks.get(), 1);
    assert_eq!(row_clicks.get(), 1);
}

#[gpui_kit::test]
fn focused_buttons_keep_identical_outer_height_across_variants_and_densities(
    cx: &mut TestAppContext,
) {
    use gpui_kit::canvas;
    use std::cell::RefCell;

    struct FocusParityView {
        mode: DensityMode,
        heights: Rc<RefCell<[f32; 8]>>,
    }

    impl Render for FocusParityView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let t = ComponentTheme::dark_default().with_density(self.mode);
            let p = MotionPolicy::instant();
            let probe = |idx: usize, el: gpui_kit::AnyElement| {
                let h = Rc::clone(&self.heights);
                div().relative().child(el).child(
                    canvas(
                        move |bounds, _, _| {
                            h.borrow_mut()[idx] = f32::from(bounds.size.height);
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            };

            let variants = [
                ButtonVariant::Ghost,
                ButtonVariant::Secondary,
                ButtonVariant::Primary,
                ButtonVariant::Danger,
            ];
            let mut row = div().w_full().flex().items_center().gap(px(8.0));
            for (i, var) in variants.into_iter().enumerate() {
                row = row
                    .child(probe(
                        i * 2,
                        Button::new(("fp-unfocused", i), "Action", &t)
                            .variant(var)
                            .size(ControlSize::Sm)
                            .motion(p)
                            .into_any_element(),
                    ))
                    .child(probe(
                        i * 2 + 1,
                        Button::new(("fp-focused", i), "Action", &t)
                            .variant(var)
                            .size(ControlSize::Sm)
                            .focus_ring(true)
                            .motion(p)
                            .into_any_element(),
                    ));
            }
            div().size_full().p(px(16.0)).child(row)
        }
    }

    for mode in [DensityMode::Comfortable, DensityMode::Compact] {
        let heights = Rc::new(RefCell::new([0.0_f32; 8]));
        let win = cx.open_window(size(px(900.0), px(180.0)), {
            let h = Rc::clone(&heights);
            move |_, _| FocusParityView { mode, heights: h }
        });
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let expected = mode.metrics().control(ControlSize::Sm).height;
        let got = *heights.borrow();
        for (idx, h) in got.into_iter().enumerate() {
            assert!(
                (h - expected).abs() < 0.5,
                "DensityMode::{mode:?} button[{idx}] height {h} != expected {expected} (all={got:?})"
            );
        }
    }
}
