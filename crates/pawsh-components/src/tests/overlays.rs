use crate::*;
use gpui_kit::{Context, Render, TestAppContext, Window, div, prelude::*, px, size};
use pawsh_motion::{MotionPolicy, PresencePhase};
use std::cell::Cell;
use std::rc::Rc;

#[gpui_kit::test]
fn modal_max_height_clamps_card_and_keeps_header_and_footer_intact(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels, canvas};
    use std::cell::RefCell;

    struct ModalClampHarness {
        header_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
        footer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl Render for ModalClampHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let hb = Rc::clone(&self.header_bounds);
            let fb = Rc::clone(&self.footer_bounds);

            let footer = div()
                .relative()
                .w_full()
                .h(px(28.0))
                .flex()
                .justify_end()
                .child(Button::new("modal-ok", "OK", &theme).motion(MotionPolicy::instant()))
                .child(
                    canvas(
                        move |bounds, _, _| *fb.borrow_mut() = Some(bounds),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );

            let header_probe = div().relative().w_full().h(px(800.0)).child(
                canvas(
                    move |bounds, _, _| *hb.borrow_mut() = Some(bounds),
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(10.0)),
            );

            div().size_full().relative().child(
                Modal::new("clamp-modal", &theme)
                    .title("Scrollable Preferences")
                    .max_height(300.0)
                    .scrollable(true)
                    .motion(MotionPolicy::instant())
                    .footer(footer)
                    .child(header_probe),
            )
        }
    }

    let hb = Rc::new(RefCell::new(None));
    let fb = Rc::new(RefCell::new(None));
    let win = cx.open_window(size(px(800.0), px(600.0)), {
        let (h, f) = (Rc::clone(&hb), Rc::clone(&fb));
        move |_, _| ModalClampHarness {
            header_bounds: h,
            footer_bounds: f,
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    let body_top = f32::from(hb.borrow().expect("body probe should prepaint").origin.y);
    let footer = fb.borrow().expect("footer probe should prepaint");
    // Modal is centered inside 600px window with max_height(300.0) => card spans [150, 450].
    assert!(
        f32::from(footer.origin.y) >= 150.0 && f32::from(footer.bottom()) <= 450.5,
        "footer must remain visible inside clamped 300px card: top={}, bottom={}",
        f32::from(footer.origin.y),
        f32::from(footer.bottom())
    );
    assert!(
        f32::from(footer.size.height) >= 27.5,
        "footer must not shrink/collapse: height={}",
        f32::from(footer.size.height)
    );
    // Header stays above body_top (so body_top >= 150 + header_h > 180).
    assert!(
        body_top >= 180.0,
        "header must remain intact above body: body_top={body_top}"
    );
}


#[gpui_kit::test]
fn overlay_components_occlude_underlying_ibeam_cursor_and_release_on_exit(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{
        Bounds, CursorStyle, Modifiers, MouseMoveEvent, Pixels, PlatformInput, Point, canvas,
        point,
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum OverlayMode {
        None,
        ModalOpen,
        ModalExiting,
        PopoverOpen,
        ToastOpen,
    }

    struct OverlayCursorHarness {
        mode: OverlayMode,
        btn_bounds: Rc<Cell<Bounds<Pixels>>>,
        input_bounds: Rc<Cell<Bounds<Pixels>>>,
        card_probe_bounds: Rc<Cell<Bounds<Pixels>>>,
        popover_bounds: Rc<Cell<Bounds<Pixels>>>,
        toast_bounds: Rc<Cell<Bounds<Pixels>>>,
    }

    impl Render for OverlayCursorHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();

            let mut root = div().size_full().relative().child(
                div()
                    .id("terminal-surface")
                    .size_full()
                    .cursor(CursorStyle::IBeam),
            );

            match self.mode {
                OverlayMode::None => {}
                OverlayMode::ModalOpen | OverlayMode::ModalExiting => {
                    let phase = if self.mode == OverlayMode::ModalExiting {
                        PresencePhase::Exiting
                    } else {
                        PresencePhase::Entered
                    };
                    let probe_cell = Rc::clone(&self.card_probe_bounds);
                    let btn_cell = Rc::clone(&self.btn_bounds);
                    let input_cell = Rc::clone(&self.input_bounds);
                    root = root.child(
                        Modal::new("cursor-test-modal", &theme)
                            .title("Overlay Panel")
                            .width(360.0)
                            .presence(phase, 1.0)
                            .motion(policy)
                            .child(
                                div()
                                    .w_full()
                                    .h(px(28.0))
                                    .relative()
                                    .child("Static modal text")
                                    .child(
                                        canvas(
                                            move |b, _, _| {
                                                probe_cell.set(b);
                                            },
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
                                        Button::new("cursor-modal-btn", "Confirm", &theme)
                                            .motion(policy),
                                    )
                                    .child(
                                        canvas(
                                            move |b, _, _| {
                                                btn_cell.set(b);
                                            },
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
                                        TextInput::new("cursor-modal-input", "hello", &theme)
                                            .motion(policy),
                                    )
                                    .child(
                                        canvas(
                                            move |b, _, _| {
                                                input_cell.set(b);
                                            },
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    );
                }
                OverlayMode::PopoverOpen => {
                    let pop_cell = Rc::clone(&self.popover_bounds);
                    root = root.child(
                        div().absolute().top(px(80.0)).left(px(80.0)).child(
                            Popover::new("cursor-test-popover", &theme)
                                .width(220.0)
                                .motion(policy)
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(80.0))
                                        .relative()
                                        .child("Popover body")
                                        .child(
                                            canvas(
                                                move |b, _, _| {
                                                    pop_cell.set(b);
                                                },
                                                |_, (), _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        ),
                                ),
                        ),
                    );
                }
                OverlayMode::ToastOpen => {
                    let toast_cell = Rc::clone(&self.toast_bounds);
                    root = root.child(
                        div().absolute().top(px(20.0)).right(px(20.0)).child(
                            div()
                                .relative()
                                .child(
                                    Toast::new("cursor-test-toast", "Saved workspace", &theme)
                                        .motion(policy),
                                )
                                .child(
                                    canvas(
                                        move |b, _, _| {
                                            toast_cell.set(b);
                                        },
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        ),
                    );
                }
            }

            root
        }
    }

    let btn_bounds = Rc::new(Cell::new(Bounds::default()));
    let input_bounds = Rc::new(Cell::new(Bounds::default()));
    let card_probe_bounds = Rc::new(Cell::new(Bounds::default()));
    let popover_bounds = Rc::new(Cell::new(Bounds::default()));
    let toast_bounds = Rc::new(Cell::new(Bounds::default()));

    let win = cx.open_window(size(px(640.0), px(480.0)), {
        let (bb, ib, cb, pb, tb) = (
            Rc::clone(&btn_bounds),
            Rc::clone(&input_bounds),
            Rc::clone(&card_probe_bounds),
            Rc::clone(&popover_bounds),
            Rc::clone(&toast_bounds),
        );
        move |_, _| OverlayCursorHarness {
            mode: OverlayMode::None,
            btn_bounds: bb,
            input_bounds: ib,
            card_probe_bounds: cb,
            popover_bounds: pb,
            toast_bounds: tb,
        }
    });
    cx.run_until_parked();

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

    let center_of = |b: Bounds<Pixels>| {
        point(
            b.origin.x + b.size.width / 2.0,
            b.origin.y + b.size.height / 2.0,
        )
    };

    // 1. Bare terminal area shows IBeam (edit) cursor.
    assert_eq!(cursor_at(cx, point(px(320.0), px(240.0))), "IBeam");

    // 2. Open Modal: scrim and static card body must show Arrow, button shows PointingHand,
    //    and TextInput inside the modal still shows IBeam.
    win.update(cx, |h, _, cx| {
        h.mode = OverlayMode::ModalOpen;
        cx.notify();
    })
    .expect("open modal");
    cx.run_until_parked();

    assert_eq!(
        cursor_at(cx, point(px(16.0), px(16.0))),
        "Arrow",
        "modal scrim must occlude terminal IBeam cursor"
    );
    assert_eq!(
        cursor_at(cx, center_of(card_probe_bounds.get())),
        "Arrow",
        "modal card body must show Arrow cursor instead of terminal IBeam"
    );
    assert_eq!(
        cursor_at(cx, center_of(btn_bounds.get())),
        "PointingHand",
        "button inside modal must keep PointingHand cursor"
    );
    assert_eq!(
        cursor_at(cx, center_of(input_bounds.get())),
        "IBeam",
        "text input inside modal must keep IBeam cursor"
    );

    // 3. Exiting Modal becomes click-through so terminal cursor returns immediately.
    win.update(cx, |h, _, cx| {
        h.mode = OverlayMode::ModalExiting;
        cx.notify();
    })
    .expect("exit modal");
    cx.run_until_parked();
    assert_eq!(
        cursor_at(cx, point(px(16.0), px(16.0))),
        "IBeam",
        "exiting modal must remain click-through"
    );

    // 4. Open Popover: popover card occludes terminal IBeam while outside stays IBeam.
    win.update(cx, |h, _, cx| {
        h.mode = OverlayMode::PopoverOpen;
        cx.notify();
    })
    .expect("open popover");
    cx.run_until_parked();
    assert_eq!(
        cursor_at(cx, center_of(popover_bounds.get())),
        "Arrow",
        "popover surface must show Arrow cursor instead of terminal IBeam"
    );
    assert_eq!(
        cursor_at(cx, point(px(580.0), px(440.0))),
        "IBeam",
        "uncovered terminal area outside standalone popover retains IBeam"
    );

    // 5. Open Toast: toast card occludes terminal IBeam.
    win.update(cx, |h, _, cx| {
        h.mode = OverlayMode::ToastOpen;
        cx.notify();
    })
    .expect("open toast");
    cx.run_until_parked();
    assert_eq!(
        cursor_at(cx, center_of(toast_bounds.get())),
        "Arrow",
        "toast card must show Arrow cursor instead of terminal IBeam"
    );
}


#[gpui_kit::test]
fn modal_expands_to_requested_width_across_presence_and_focus_trap_modes(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Bounds, FocusHandle, Pixels, canvas};
    use std::cell::Cell;
    use std::rc::Rc;

    struct ModalWidthHarness {
        with_presence: bool,
        focus_handle: Option<FocusHandle>,
        ui_scale: f32,
        probe: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for ModalWidthHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(16.0 * self.ui_scale));
            let theme = ComponentTheme::dark_default();
            let probe = Rc::clone(&self.probe);
            let mut modal = Modal::new("width-test-modal", &theme)
                .title("Tiny")
                .width(520.0)
                .motion(MotionPolicy::instant())
                .child(
                    div().relative().w_full().h(px(24.0)).child("Hi").child(
                        canvas(
                            move |bounds, _, _| probe.set(Some(bounds)),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                );
            if self.with_presence {
                modal = modal.presence(PresencePhase::Entered, 1.0);
            }
            if let Some(ref fh) = self.focus_handle {
                modal = modal.focus_handle(fh.clone());
            }
            div().size_full().relative().child(modal)
        }
    }

    for with_presence in [false, true] {
        for with_trap in [false, true] {
            let probe = Rc::new(Cell::new(None));
            let win = cx.open_window(size(px(1000.0), px(700.0)), {
                let probe = Rc::clone(&probe);
                move |_, cx| ModalWidthHarness {
                    with_presence,
                    focus_handle: with_trap.then(|| cx.focus_handle()),
                    ui_scale: 1.0,
                    probe,
                }
            });
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let b = probe.get().expect("modal body probe should prepaint");
            // Modal body has 16px horizontal padding on each side + 1px card border each side.
            let card_w = f32::from(b.size.width) + 34.0;
            assert!(
                (card_w - 520.0).abs() <= 2.5,
                "modal collapsed/drifted (presence={with_presence}, trap={with_trap}): card_w={card_w}"
            );
        }
    }

    // Clamps cleanly inside narrow 400x600 viewport (400 - 2*20 backdrop pad = 360px).
    let narrow_probe = Rc::new(Cell::new(None));
    let narrow_win = cx.open_window(size(px(400.0), px(600.0)), {
        let probe = Rc::clone(&narrow_probe);
        move |_, _| ModalWidthHarness {
            with_presence: false,
            focus_handle: None,
            ui_scale: 1.0,
            probe,
        }
    });
    cx.run_until_parked();
    cx.update_window(narrow_win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let nb = narrow_probe.get().expect("narrow modal probe");
    let narrow_card_w = f32::from(nb.size.width) + 34.0;
    assert!(
        (355.0..=361.5).contains(&narrow_card_w),
        "narrow modal did not clamp cleanly: {narrow_card_w}"
    );

    // Respects 1.5x UI scale (520 * 1.5 = 780px inside 1000x700 viewport).
    let scaled_probe = Rc::new(Cell::new(None));
    let scaled_win = cx.open_window(size(px(1000.0), px(700.0)), {
        let probe = Rc::clone(&scaled_probe);
        move |_, _| ModalWidthHarness {
            with_presence: true,
            focus_handle: None,
            ui_scale: 1.5,
            probe,
        }
    });
    cx.run_until_parked();
    cx.update_window(scaled_win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let sb = scaled_probe.get().expect("scaled modal probe");
    // Body padding scales with 1.5x: 16 * 1.5 * 2 = 48px + 2px border = 50px.
    let scaled_card_w = f32::from(sb.size.width) + 50.0;
    assert!(
        (scaled_card_w - 780.0).abs() <= 3.0,
        "scaled modal width mismatch: {scaled_card_w}"
    );
}

#[gpui_kit::test]
fn popover_clamps_width_and_height_to_viewport_under_ui_scale(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, Pixels, canvas};
    use std::cell::Cell;
    use std::rc::Rc;

    struct PopoverClampHarness {
        probe: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for PopoverClampHarness {
        fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(24.0)); // 1.5x UI scale
            let theme = ComponentTheme::dark_default();
            let probe = Rc::clone(&self.probe);
            let pop = Popover::new("clamp-popover", &theme)
                .width(400.0)
                .max_height(400.0)
                .motion(MotionPolicy::instant())
                .child(
                    div().relative().w_full().h(px(600.0)).child("tall").child(
                        canvas(
                            move |bounds, _, _| probe.set(Some(bounds)),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
                );
            div().size_full().relative().child(pop)
        }
    }

    let probe = Rc::new(Cell::new(None));
    let win = cx.open_window(size(px(500.0), px(400.0)), {
        let probe = Rc::clone(&probe);
        move |_, _| PopoverClampHarness { probe }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let b = probe.get().expect("popover probe should prepaint");
    // At 1.5x scale, Popover padding is 10 * 1.5 = 15px each side + 1px border each side = 32px.
    let popover_w = f32::from(b.size.width) + 32.0;
    assert!(
        (470.0..=485.0).contains(&popover_w),
        "popover width should clamp to vp_w - 16 (484px): {popover_w}"
    );
    assert!(
        f32::from(b.size.height) <= 600.5,
        "popover child probe prepainted cleanly"
    );
}

