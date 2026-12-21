//! Standalone, reusable GPUI 0.3 UI component library (`pawsh-components`).
//!
//! Zero application or domain coupling — depends strictly on `gpui` and `pawsh-motion`.
//! Every component consumes explicit [`ComponentTheme`] design tokens and automatically adapts
//! to the active [`pawsh_motion::MotionPolicy`] (via [`pawsh_motion::MotionPolicy::from_cx`] or
//! per-component `.motion(policy)` overrides), degrading cleanly across `Ultra`, `Balanced`,
//! `LowEnd`, `Minimal`, and `Off` / OS reduced-motion profiles.

pub mod acrylic;
pub mod button;
pub mod icon;
pub mod input;
pub mod navigation;
pub mod overlay;
pub mod segmented;
pub mod slider;
pub mod surface;
pub mod toggle;
pub mod tokens;

pub use acrylic::{
    AcrylicBackdrop, AcrylicSurfaceKind, BackdropBlurLayer, WindowBackdropBlurMap,
    acrylic_noise_image, build_blurred_backdrop_image, build_blurred_backdrop_image_padded,
    build_vibrant_backdrop_image_padded,
};
pub use button::{Button, ButtonVariant, Chip, IconButton, SplitButton};
pub use icon::{Icon, IconSource, render_svg_icon, render_svg_icon_hoverable};
pub use input::{
    SearchInput, SecretInput, TextEditOutcome, TextEditState, TextInput, TextSelectionHandler,
    word_range_at,
};
pub use navigation::{
    BreadcrumbBar, IndexClickHandler, NavGroupHeader, NavRailItem, StepDots, StepItem, Stepper,
    TabPill,
};
pub use overlay::{
    CollapsibleSection, DrawerContainer, DrawerDock, ListRow, Modal, Popover, Toast, Tooltip,
    TooltipView,
};
pub use segmented::{
    SegmentChangeHandler, SegmentedControl, SegmentedItem, SegmentedOption, SegmentedPillStyle,
};
pub use slider::{
    GradientSlider, NumericStepper, SLIDER_THUMB_HIT_SLOP_PX, Slider, SliderPickHandler,
    normalized_slider_position, slider_hit_bounds,
};
pub use surface::{
    Badge, Banner, Callout, Card, CardRow, Divider, EmptyState, ProgressBar, SectionHeader,
    SelectableCard, StatusDot, SwatchPill,
};
pub use toggle::{Checkbox, Switch, ToggleRow};
pub use tokens::{
    ClickHandler, ComponentTheme, ControlSize, Elevation, Tone, WhenExt, contrast_fg_for,
    hsla_relative_luminance, overlay_shadow, thumb_shadow,
};

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Hsla, Render, TestAppContext, Window, div, prelude::*, px, rgba, size};
    use pawsh_motion::{MotionPolicy, PopoverEdge, PresencePhase};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    #[test]
    fn component_theme_defaults_and_low_end_shadow_degradation() {
        let dark = ComponentTheme::dark_default();
        let light = ComponentTheme::light_default();
        assert!(!dark.is_light);
        assert!(light.is_light);
        assert!(dark.shadow_alpha > light.shadow_alpha);

        let ultra = MotionPolicy::ultra();
        let low_end = MotionPolicy::low_end();
        let off = MotionPolicy::instant();

        assert_eq!(dark.popover_shadow(&ultra).len(), 3);
        assert_eq!(dark.modal_shadow(&ultra).len(), 3);
        assert_eq!(light.popover_shadow(&ultra).len(), 2);
        assert_eq!(light.modal_shadow(&ultra).len(), 2);
        assert_eq!(dark.popover_shadow(&low_end).len(), 1);
        assert_eq!(dark.modal_shadow(&low_end).len(), 1);
        assert_eq!(dark.popover_shadow(&off).len(), 1);
        assert_eq!(dark.shadow_for(Elevation::Flat, &ultra).len(), 0);
        assert_eq!(dark.shadow_for(Elevation::Control, &ultra).len(), 1);
        assert_eq!(dark.focus_halo_shadow(0.0).len(), 0);
        assert_eq!(dark.focus_halo_shadow(1.0).len(), 1);

        for tone in [
            Tone::Neutral,
            Tone::Accent,
            Tone::Success,
            Tone::Warning,
            Tone::Danger,
        ] {
            let (_bg, fg, _border) = dark.tone_colors(tone);
            assert!(fg.a > 0.5);
            assert!(dark.solid_tone_fg(tone).a > 0.9);
        }
    }

    #[test]
    fn drawer_dock_slide_geometry_tracks_sliding_edge_for_left_and_right() {
        let full_w = 240.0;

        // Left dock: inner shifts left by -(full_w - visible_w) so right edge tracks outer edge.
        assert_eq!(DrawerDock::Left.slide_geometry(full_w, 0.0), (0.0, -240.0));
        assert_eq!(
            DrawerDock::Left.slide_geometry(full_w, 0.5),
            (120.0, -120.0)
        );
        assert_eq!(DrawerDock::Left.slide_geometry(full_w, 1.0), (240.0, 0.0));

        // Right dock: outer container is right-aligned at (viewport - visible_w); inner stays at 0.0
        // so its left border tracks the sliding outer edge without double-shifting right.
        assert_eq!(DrawerDock::Right.slide_geometry(full_w, 0.0), (0.0, 0.0));
        assert_eq!(DrawerDock::Right.slide_geometry(full_w, 0.5), (120.0, 0.0));
        assert_eq!(DrawerDock::Right.slide_geometry(full_w, 1.0), (240.0, 0.0));
    }

    struct DrawerBoundsHarness {
        dock: DrawerDock,
        progress: f32,
        inner_bounds: Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    }

    impl Render for DrawerBoundsHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let captured = Rc::clone(&self.inner_bounds);
            let probe = gpui::canvas(
                move |bounds, _window, _cx| {
                    *captured.borrow_mut() = Some(bounds);
                },
                |_bounds, (), _window, _cx| {},
            )
            .size_full();

            let drawer = DrawerContainer::new(self.dock, 200.0, self.progress, &theme)
                .bordered(false)
                .motion(MotionPolicy::instant())
                .child(probe);

            match self.dock {
                DrawerDock::Left => div()
                    .size_full()
                    .flex()
                    .child(drawer)
                    .child(div().flex_1().h_full()),
                DrawerDock::Right => div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().h_full())
                    .child(drawer),
            }
        }
    }

    #[gpui::test]
    fn drawer_container_paints_inner_flush_with_sliding_edge_for_both_docks(
        cx: &mut TestAppContext,
    ) {
        // Left dock in 600px viewport with 200px drawer:
        // - progress 0.5 -> visible_w = 100, inner origin.x = -100, width = 200 (right edge at 100)
        // - progress 1.0 -> visible_w = 200, inner origin.x = 0, width = 200
        let left_bounds = Rc::new(std::cell::RefCell::new(None));
        let left_win = cx.open_window(size(px(600.0), px(300.0)), {
            let left_bounds = Rc::clone(&left_bounds);
            move |_, _| DrawerBoundsHarness {
                dock: DrawerDock::Left,
                progress: 0.0,
                inner_bounds: left_bounds,
            }
        });
        cx.run_until_parked();
        assert!(
            left_bounds.borrow().is_none(),
            "progress=0.0 must not mount inner"
        );

        left_win
            .update(cx, |v, _, cx| {
                v.progress = 0.5;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let b = left_bounds
            .borrow()
            .expect("left drawer should paint at 0.5");
        assert_eq!(b.origin.x, px(-100.0));
        assert_eq!(b.size.width, px(200.0));

        left_win
            .update(cx, |v, _, cx| {
                v.progress = 1.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let b = left_bounds
            .borrow()
            .expect("left drawer should paint at 1.0");
        assert_eq!(b.origin.x, px(0.0));
        assert_eq!(b.size.width, px(200.0));

        // Right dock in 600px viewport with 200px drawer:
        // - progress 0.5 -> outer starts at x=500 (visible_w=100); inner origin.x = 500, width = 200
        // - progress 1.0 -> outer starts at x=400 (visible_w=200); inner origin.x = 400, width = 200
        let right_bounds = Rc::new(std::cell::RefCell::new(None));
        let right_win = cx.open_window(size(px(600.0), px(300.0)), {
            let right_bounds = Rc::clone(&right_bounds);
            move |_, _| DrawerBoundsHarness {
                dock: DrawerDock::Right,
                progress: 0.0,
                inner_bounds: right_bounds,
            }
        });
        cx.run_until_parked();
        assert!(
            right_bounds.borrow().is_none(),
            "progress=0.0 must not mount inner"
        );

        right_win
            .update(cx, |v, _, cx| {
                v.progress = 0.5;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let b = right_bounds
            .borrow()
            .expect("right drawer should paint at 0.5");
        assert_eq!(b.origin.x, px(500.0));
        assert_eq!(b.size.width, px(200.0));

        right_win
            .update(cx, |v, _, cx| {
                v.progress = 1.0;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let b = right_bounds
            .borrow()
            .expect("right drawer should paint at 1.0");
        assert_eq!(b.origin.x, px(400.0));
        assert_eq!(b.size.width, px(200.0));
    }

    struct ControlsHarnessView {
        theme: ComponentTheme,
        policy: MotionPolicy,
        switch_on: bool,
        checkbox_on: bool,
        segment_idx: usize,
        slider_val: f32,
        step_idx: usize,
        collapsible_open: bool,
        modal_presence: Option<(PresencePhase, f32)>,
        drawer_progress: f32,
    }

    impl Render for ControlsHarnessView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let t = &self.theme;
            let p = self.policy;
            let pick: SliderPickHandler = Rc::new(|_, _, _| {});
            let accent_swatch: Hsla = rgba(0x5B9CF6FF).into();

            let mut root = div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new("General", t).trailing("3 items"))
                .child(Divider::horizontal(t))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Button::new("btn-primary", "Save", t)
                                .variant(ButtonVariant::Primary)
                                .icon("icons/check.svg")
                                .tooltip_with_shortcut("Save settings", "Ctrl+S")
                                .motion(p),
                        )
                        .child(
                            IconButton::new("btn-icon", "icons/settings.svg", t)
                                .rotate_deg(if self.collapsible_open { 90.0 } else { 0.0 })
                                .animate_rotation(true)
                                .motion(p),
                        )
                        .child(
                            SplitButton::new("btn-split", "Connect", "icons/chevron-down.svg", t)
                                .menu_open(self.collapsible_open)
                                .motion(p),
                        )
                        .child(
                            Chip::new("chip-1", "SSH", t)
                                .active(self.switch_on)
                                .bordered(true)
                                .motion(p),
                        ),
                )
                .child(Switch::new("sw-1", self.switch_on, t).motion(p))
                .child(
                    ToggleRow::new("row-1", "Smooth scrolling", self.switch_on, t)
                        .subtitle("Interpolate wheel increments")
                        .badge("NEW")
                        .motion(p),
                )
                .child(
                    Checkbox::new("chk-1", self.checkbox_on, "icons/check.svg", t)
                        .label("Enable telemetry")
                        .motion(p),
                )
                .child(
                    SegmentedControl::new(
                        "seg-1",
                        vec![
                            SegmentedItem::new("Ultra"),
                            SegmentedItem::new("Balanced"),
                            SegmentedItem::new("Low-End"),
                        ],
                        self.segment_idx,
                        t,
                    )
                    .motion(p),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(SegmentedOption::new("seg-opt-a", "A", self.switch_on, t).motion(p))
                        .child(
                            SegmentedOption::new("seg-opt-b", "B", !self.switch_on, t).motion(p),
                        ),
                )
                .child(Slider::new("slider-1", self.slider_val, t, Rc::clone(&pick)).motion(p))
                .child(
                    GradientSlider::from_sampler(
                        "gslider-1",
                        self.slider_val,
                        accent_swatch,
                        |x| gpui::hsla(x, 0.8, 0.55, 1.0),
                        t,
                        pick,
                    )
                    .motion(p),
                )
                .child(
                    NumericStepper::new("num-1", "14px", "icons/minimize.svg", "icons/plus.svg", t)
                        .motion(p),
                )
                .child(
                    TextInput::new("input-1", "hello", t)
                        .focused(self.switch_on)
                        .clear_icon("icons/close.svg")
                        .motion(p),
                )
                .child(
                    SearchInput::new("search-1", "ssh", "icons/search.svg", t)
                        .result_count("2/5")
                        .motion(p),
                )
                .child(
                    SecretInput::new(
                        "secret-1",
                        "s3cr3t",
                        self.switch_on,
                        "icons/eye.svg",
                        "icons/eye-off.svg",
                        t,
                    )
                    .motion(p),
                )
                .child(
                    Card::new(t)
                        .elevation(Elevation::Control)
                        .motion(p)
                        .child(Badge::new("Connected", t).tone(Tone::Success))
                        .child(
                            StatusDot::from_tone(Tone::Success, t)
                                .pulsing("dot-1", true)
                                .motion(p),
                        ),
                )
                .child(
                    SelectableCard::new("scard-1", self.switch_on, t)
                        .check_icon("icons/check.svg")
                        .motion(p)
                        .child(div().child("Dark Theme")),
                )
                .child(
                    SwatchPill::new("swatch-1", accent_swatch, self.switch_on, t)
                        .label("Ocean")
                        .check_icon("icons/check.svg")
                        .motion(p),
                )
                .child(ProgressBar::new("prog-1", self.slider_val, t).motion(p))
                .child(
                    Banner::new("banner-1", "Low-end profile enabled.", t)
                        .title("Performance Mode")
                        .tone(Tone::Accent)
                        .motion(p),
                )
                .child(
                    EmptyState::new("No sessions", t)
                        .description("Click + to start")
                        .motion(p),
                )
                .child(
                    TabPill::new("tab-1", "prod-api", self.switch_on, t)
                        .status_color(t.success)
                        .close_icon("icons/close.svg")
                        .motion(p),
                )
                .child(NavGroupHeader::new("APPEARANCE", t))
                .child(
                    NavRailItem::new("nav-1", "Motion", self.switch_on, t)
                        .badge("Low-End")
                        .motion(p),
                )
                .child(
                    Stepper::new(
                        "stepper-1",
                        vec![
                            StepItem::new("Welcome"),
                            StepItem::new("Theme"),
                            StepItem::new("Finish"),
                        ],
                        self.step_idx,
                        "icons/check.svg",
                        t,
                    )
                    .motion(p),
                )
                .child(StepDots::new("dots-1", 4, self.step_idx, t).motion(p))
                .child(BreadcrumbBar::new(
                    "crumbs-1",
                    vec!["Settings".into(), "Motion".into()],
                    "icons/chevron-right.svg",
                    t,
                ))
                .child(
                    CollapsibleSection::new(
                        "coll-1",
                        "Advanced",
                        self.collapsible_open,
                        "icons/chevron-right.svg",
                        t,
                    )
                    .motion(p)
                    .child(div().child("Hidden details")),
                )
                .child(
                    ListRow::new("lrow-1", "ubuntu@10.0.0.1", t)
                        .subtitle("SSH · 22")
                        .selected(self.switch_on)
                        .motion(p),
                )
                .child(
                    DrawerContainer::new(DrawerDock::Left, 220.0, self.drawer_progress, t)
                        .motion(p)
                        .child(div().child("Sidebar")),
                )
                .child(
                    Popover::new("pop-1", t)
                        .edge(PopoverEdge::Top)
                        .width(200.0)
                        .motion(p)
                        .child(div().child("Popover content")),
                )
                .child(
                    Toast::new("toast-1", "Saved profile", t)
                        .tone(Tone::Success)
                        .progress(0.6)
                        .motion(p),
                )
                .child(
                    Tooltip::new("Copy selection", t)
                        .shortcut("Ctrl+C")
                        .motion(p),
                );

            if let Some((phase, prog)) = self.modal_presence {
                root = root.child(
                    Modal::new("modal-1", t)
                        .title("Confirm")
                        .close_icon("icons/close.svg")
                        .presence(phase, prog)
                        .motion(p)
                        .child(div().child("Are you sure?")),
                );
            }
            root
        }
    }

    #[gpui::test]
    fn full_component_gallery_renders_cleanly_across_ultra_low_end_and_off(
        cx: &mut TestAppContext,
    ) {
        for (policy, theme) in [
            (MotionPolicy::ultra(), ComponentTheme::dark_default()),
            (MotionPolicy::low_end(), ComponentTheme::light_default()),
            (MotionPolicy::instant(), ComponentTheme::dark_default()),
        ] {
            let window = cx.open_window(size(px(800.0), px(900.0)), move |_, _| {
                ControlsHarnessView {
                    theme,
                    policy,
                    switch_on: false,
                    checkbox_on: false,
                    segment_idx: 0,
                    slider_val: 0.25,
                    step_idx: 0,
                    collapsible_open: false,
                    modal_presence: Some((PresencePhase::Entered, 1.0)),
                    drawer_progress: 0.5,
                }
            });
            cx.run_until_parked();

            // Mutate control targets and verify clean re-render + settle under every policy.
            window
                .update(cx, |v, _, cx| {
                    v.switch_on = true;
                    v.checkbox_on = true;
                    v.segment_idx = 2;
                    v.slider_val = 0.85;
                    v.step_idx = 2;
                    v.collapsible_open = true;
                    v.modal_presence = Some((PresencePhase::Exiting, 0.4));
                    v.drawer_progress = 1.0;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();

            if !policy.enabled {
                let raf = window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap();
                assert_eq!(raf, 0, "Off policy must schedule zero animation frames");
            } else if policy.allows_springs() {
                cx.executor().advance_clock(Duration::from_millis(16));
                let raf = window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap();
                assert!(raf > 0, "Ultra policy should animate toggled controls");
            }
        }
    }

    struct SwitchAndSegmentPolicyView {
        policy: MotionPolicy,
        checked: bool,
        segment: usize,
        slider: f32,
        clicked: Rc<Cell<usize>>,
    }

    impl Render for SwitchAndSegmentPolicyView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let clicked = Rc::clone(&self.clicked);
            let pick: SliderPickHandler = Rc::new(|_, _, _| {});
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(Switch::new("sw-policy", self.checked, &theme).motion(self.policy))
                .child(
                    SegmentedControl::new(
                        "seg-policy",
                        vec![
                            SegmentedItem::new("One"),
                            SegmentedItem::new("Two"),
                            SegmentedItem::new("Three"),
                        ],
                        self.segment,
                        &theme,
                    )
                    .motion(self.policy)
                    .on_change(move |idx, _, _| clicked.set(idx)),
                )
                .child(Slider::new("sl-policy", self.slider, &theme, pick).motion(self.policy))
        }
    }

    #[gpui::test]
    fn controls_animate_on_ultra_and_schedule_zero_frames_on_low_end_and_off(
        cx: &mut TestAppContext,
    ) {
        // Ultra: toggling Switch + SegmentedControl + Slider requests spring frames.
        let clicked = Rc::new(Cell::new(0));
        let ultra_win = cx.open_window(size(px(300.0), px(200.0)), {
            let clicked = Rc::clone(&clicked);
            move |_, _| SwitchAndSegmentPolicyView {
                policy: MotionPolicy::ultra(),
                checked: false,
                segment: 0,
                slider: 0.2,
                clicked,
            }
        });
        cx.run_until_parked();
        ultra_win
            .update(cx, |v, _, cx| {
                v.checked = true;
                v.segment = 2;
                v.slider = 0.9;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(16));
        let ultra_frames = ultra_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(ultra_frames > 0, "expected spring frames under Ultra");

        // Low-End: control_transitions == false => 0 animation frames when toggled!
        let low_win = cx.open_window(size(px(300.0), px(200.0)), move |_, _| {
            SwitchAndSegmentPolicyView {
                policy: MotionPolicy::low_end(),
                checked: false,
                segment: 0,
                slider: 0.2,
                clicked: Rc::new(Cell::new(0)),
            }
        });
        cx.run_until_parked();
        low_win
            .update(cx, |v, _, cx| {
                v.checked = true;
                v.segment = 2;
                v.slider = 0.9;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let low_frames = low_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            low_frames, 0,
            "Low-End preset disables control transitions and must schedule 0 frames"
        );
    }

    #[gpui::test]
    fn acrylic_backdrop_renders_overlays_and_panels_cleanly_across_policies(
        cx: &mut TestAppContext,
    ) {
        struct AcrylicOverlayGallery {
            theme: ComponentTheme,
            policy: MotionPolicy,
        }

        impl Render for AcrylicOverlayGallery {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let t = &self.theme;
                let p = self.policy;
                div()
                    .size_full()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        DrawerContainer::new(DrawerDock::Left, 200.0, 1.0, t)
                            .motion(p)
                            .child(div().child("Drawer")),
                    )
                    .child(
                        Card::new(t)
                            .elevation(Elevation::Popover)
                            .motion(p)
                            .child(div().child("Card")),
                    )
                    .child(
                        Popover::new("acrylic-pop-test", t)
                            .edge(PopoverEdge::Top)
                            .width(220.0)
                            .motion(p)
                            .child(div().child("Popover")),
                    )
                    .child(
                        Toast::new("acrylic-toast-test", "Saved", t)
                            .tone(Tone::Success)
                            .close_icon("icons/close.svg")
                            .dismiss_tooltip("Dismiss")
                            .motion(p)
                            .on_dismiss(|_, _| {}),
                    )
                    .child(Tooltip::new("Hint", t).shortcut("Ctrl+K").motion(p))
                    .child(
                        Modal::new("acrylic-modal-test", t)
                            .title("Modal")
                            .close_icon("icons/close.svg")
                            .close_tooltip("Close")
                            .motion(p)
                            .on_dismiss(|_, _| {})
                            .child(div().child("Body")),
                    )
            }
        }

        let blur_img =
            build_blurred_backdrop_image(16, 12, &[42u8; 16 * 12 * 3], 24.0, 6.0).unwrap();

        for (mut theme, policy) in [
            (ComponentTheme::dark_default(), MotionPolicy::ultra()),
            (ComponentTheme::light_default(), MotionPolicy::balanced()),
            (ComponentTheme::dark_default(), MotionPolicy::low_end()),
            (ComponentTheme::dark_default(), MotionPolicy::instant()),
        ] {
            theme.acrylic_blur = true;
            theme.blur_radius = 24.0;
            let img_clone = std::sync::Arc::clone(&blur_img);
            let win = cx.open_window(size(px(800.0), px(600.0)), move |window, cx| {
                let mut map = WindowBackdropBlurMap::default();
                map.set_window_layer(
                    window.window_handle().window_id(),
                    BackdropBlurLayer {
                        image: Some(img_clone),
                        viewport_bounds: gpui::Bounds::new(
                            gpui::point(px(0.0), px(0.0)),
                            size(px(800.0), px(600.0)),
                        ),
                        blur_radius: 24.0,
                    },
                );
                cx.set_global(map);
                AcrylicOverlayGallery { theme, policy }
            });
            cx.run_until_parked();
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        }
    }

    #[test]
    fn solid_tone_fg_meets_wcag_aa_on_bright_dark_theme_pastels() {
        let mut theme = ComponentTheme::dark_default();
        // Bright pastel semantic tones from Pawsh Obsidian / Catppuccin Mocha / Dracula.
        theme.success = rgba(0xA6E3A1FF).into();
        theme.warning = rgba(0xFBBF24FF).into();
        theme.danger = rgba(0xF87171FF).into();

        let ratio = |a: Hsla, b: Hsla| {
            let la = hsla_relative_luminance(a);
            let lb = hsla_relative_luminance(b);
            let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        };

        for (tone, bg) in [
            (Tone::Success, theme.success),
            (Tone::Warning, theme.warning),
            (Tone::Danger, theme.danger),
        ] {
            let fg = theme.solid_tone_fg(tone);
            let r = ratio(fg, bg);
            assert!(
                r >= 4.5,
                "tone {tone:?} solid fg contrast {r:.2} < 4.5 (WCAG AA)"
            );
        }

        // Light theme deep semantic tones get crisp white ink with >= 4.5:1 contrast.
        let light = ComponentTheme::light_default();
        for (tone, bg) in [
            (Tone::Success, light.success),
            (Tone::Warning, light.warning),
            (Tone::Danger, light.danger),
        ] {
            let fg = light.solid_tone_fg(tone);
            let r = ratio(fg, bg);
            assert!(
                r >= 4.5,
                "light tone {tone:?} solid fg contrast {r:.2} < 4.5"
            );
        }
    }

    #[gpui::test]
    fn control_size_outer_heights_match_across_sibling_controls_and_slider_is_flex_col_safe(
        cx: &mut TestAppContext,
    ) {
        use gpui::{Bounds, Pixels, canvas};
        use std::cell::RefCell;

        struct SizeParityView {
            ctrl_size: ControlSize,
            heights: Rc<RefCell<[f32; 6]>>,
            slider_col_bounds: Rc<RefCell<Bounds<Pixels>>>,
            slider_row_bounds: Rc<RefCell<Bounds<Pixels>>>,
        }

        impl Render for SizeParityView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let t = ComponentTheme::dark_default();
                let p = MotionPolicy::instant();
                let sz = self.ctrl_size;
                let probe_wrap = |idx: usize, el: gpui::AnyElement| {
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
                                    .child(
                                        Slider::new("sl-col", 0.5, &t, Rc::clone(&pick)).motion(p),
                                    )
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

    #[gpui::test]
    fn buttons_animate_hover_on_ultra_and_snap_with_zero_frames_on_low_end_and_off(
        cx: &mut TestAppContext,
    ) {
        struct HoverButtonsView {
            policy: MotionPolicy,
        }

        impl Render for HoverButtonsView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
                    .child(
                        div().absolute().left(px(140.0)).top(px(20.0)).child(
                            IconButton::new("hover-ibtn", "icons/settings.svg", &theme)
                                .motion(self.policy),
                        ),
                    )
            }
        }

        // Ultra: hovering Button triggers hover transition frames.
        let ultra_win = cx.open_window(size(px(300.0), px(120.0)), |_, _| HoverButtonsView {
            policy: MotionPolicy::ultra(),
        });
        cx.run_until_parked();
        ultra_win
            .update(cx, |_, window, cx| {
                window.simulate_mouse_move(gpui::point(px(35.0), px(35.0)), cx);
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
                window.simulate_mouse_move(gpui::point(px(35.0), px(35.0)), cx);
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
}
