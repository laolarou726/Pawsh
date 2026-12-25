//! Standalone, reusable GPUI 0.3 UI component library (`pawsh-components`) built on `gpui-kit`
//! and `gpui-component`.
//!
//! Zero application or domain coupling — depends strictly on `gpui-kit` and `pawsh-motion`.
//! Every component consumes explicit [`ComponentTheme`] design tokens and automatically adapts
//! to the active [`pawsh_motion::MotionPolicy`] (via [`pawsh_motion::MotionPolicy::from_cx`] or
//! per-component `.motion(policy)` overrides), degrading cleanly across `Ultra`, `Balanced`,
//! `LowEnd`, `Minimal`, and `Off` / OS reduced-motion profiles.

pub mod a11y;
pub mod acrylic;
pub mod button;
pub mod icon;
pub mod input;
pub mod kit_theme;
pub mod navigation;
pub mod overlay;
pub mod segmented;
pub mod slider;
pub mod surface;
pub mod toggle;
pub mod tokens;

pub use a11y::{
    A11yProps, ComponentA11yRole, FocusRingStyle, FocusableControl, MIN_FOCUS_RING_CONTRAST,
    RovingDirection, RovingKeyHandler, RovingOrientation, apply_focus_ring,
    apply_focus_ring_on_surface, apply_outline_focus_ring, default_clear_label,
    default_close_label, focus_ring_overlay, focus_ring_style, hsla_contrast_ratio,
    is_activation_key, is_escape_key, resolve_focus_ring_color, roving_direction_for_key,
    step_roving_index,
};
pub use acrylic::{
    AcrylicBackdrop, AcrylicSurfaceKind, BackdropBlurLayer, WindowBackdropBlurMap,
    acrylic_noise_image, build_blurred_backdrop_image, build_blurred_backdrop_image_padded,
    build_vibrant_backdrop_image_padded,
};
pub use button::{Button, ButtonVariant, Chip, IconButton, SplitButton};
pub use gpui_kit::component::input::{
    Input as KitInput, InputEvent as KitInputEvent, InputState as KitInputState,
};
pub use gpui_kit::component::slider::{
    Slider as KitSlider, SliderEvent as KitSliderEvent, SliderState as KitSliderState,
};
pub use gpui_kit::component::tab::{Tab as KitTab, TabBar as KitTabBar};
pub use icon::{Icon, IconSource, render_svg_icon, render_svg_icon_hoverable};
pub use input::{
    SearchInput, SecretInput, TextEditOutcome, TextEditState, TextInput, TextSelectionHandler,
    word_range_at,
};
pub use kit_theme::{
    apply_component_theme_to_kit, ensure_kit_theme_initialized, sync_kit_motion,
    sync_kit_theme_from_component_theme,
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
    SelectableCard, SettingRow, SettingsGroup, StatusDot, SwatchPill,
};
pub use toggle::{Checkbox, Switch, ToggleRow};
pub use tokens::{
    BASE_UI_REM_PX, ClickHandler, ComponentTheme, ControlSize, Elevation, Tone, WhenExt,
    contrast_fg_for, hsla_relative_luminance, overlay_shadow, thumb_shadow, ui_rem,
    window_ui_scale,
};

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Context, Hsla, Render, TestAppContext, Window, div, prelude::*, px, rgba, size,
    };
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
        inner_bounds: Rc<std::cell::RefCell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    }

    impl Render for DrawerBoundsHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let captured = Rc::clone(&self.inner_bounds);
            let probe = gpui_kit::canvas(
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

    #[gpui_kit::test]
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
                        |x| gpui_kit::hsla(x, 0.8, 0.55, 1.0),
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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

    #[gpui_kit::test]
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
                        viewport_bounds: gpui_kit::Bounds::new(
                            gpui_kit::point(px(0.0), px(0.0)),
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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

    #[gpui_kit::test]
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
            .subtitle("SSH · 22")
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

        let search = SearchInput::new("s1", "err", "icons/search.svg", &theme)
            .placeholder("Search terminal");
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
    fn chip_button_and_badge_respect_compact_typography_scaling(cx: &mut TestAppContext) {
        use gpui_kit::{Bounds, Pixels, canvas};
        use std::cell::RefCell;

        struct SizingProbeHarness {
            chip_widths: Rc<RefCell<[f32; 4]>>,
            button_widths: Rc<RefCell<[f32; 4]>>,
            badge_bounds: Rc<RefCell<[Bounds<Pixels>; 3]>>,
        }

        impl Render for SizingProbeHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
                                canvas(
                                    move |b, _, _| *c_clamped.borrow_mut() = b,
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
            Bounds, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels,
            PlatformInput, canvas, point,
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
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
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
            MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, canvas,
            point,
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
                                ToggleRow::new(
                                    "audit-row-disabled",
                                    "Locked Feature",
                                    true,
                                    &theme,
                                )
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
                                passive_chip_parent_clicks
                                    .set(passive_chip_parent_clicks.get() + 1);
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
}
