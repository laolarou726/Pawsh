//! Animated boolean toggle controls: [`Switch`], [`ToggleRow`], and [`Checkbox`].
//!
//! Uses [`pawsh_motion::with_motion_value`] on [`pawsh_motion::MotionChannel::Control`] so
//! rapid toggles retarget smoothly with velocity-preserving springs on `Ultra`/`Balanced`,
//! degrade to lightweight eased interpolation or instant zero-frame snaps on `LowEnd`/`Off`,
//! and require zero parent animation fields.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, apply_focus_ring, is_activation_key,
};
use crate::icon::{Icon, IconSource};
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, WhenExt, resolve_motion};
use gpui::{
    App, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
    rgba, transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_f32, lerp_hsla,
    with_hover_motion, with_motion_value,
};
use std::rc::Rc;

/// Native pill switch with spring-animated sliding knob, subtle mid-flight liquid stretch
/// (when springs are enabled), and `Hsla` track color blending.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    theme: ComponentTheme,
    size: ControlSize,
    disabled: bool,
    interactive: bool,
    motion: Option<MotionPolicy>,
    on_toggle: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl Switch {
    /// Creates a [`Switch`] in the given `checked` state.
    pub fn new(id: impl Into<ElementId>, checked: bool, theme: &ComponentTheme) -> Self {
        Self {
            id: id.into(),
            checked,
            theme: *theme,
            size: ControlSize::Md,
            disabled: false,
            interactive: true,
            motion: None,
            on_toggle: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Switch),
            focus_handle: None,
        }
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the switch as display-only when wrapped inside a clickable parent such as [`ToggleRow`].
    pub fn passive(mut self) -> Self {
        self.interactive = false;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for Switch {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Switch);
        }
        props.checked = Some(self.checked);
        props.disabled = self.disabled || !self.interactive;
        props
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let disabled = self.disabled;
        let interactive = self.interactive && !disabled;
        let on_toggle = self.on_toggle;
        let focus_handle = self.focus_handle;
        let show_focus_ring = interactive
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let allow_stretch = policy.allows_springs();

        // Track & knob dimensions aligned to ControlSize.
        let (track_w, track_h, knob_d, inset) = match self.size {
            ControlSize::Xs | ControlSize::Sm => (34.0_f32, 19.0_f32, 14.0_f32, 1.5_f32),
            ControlSize::Md => (36.0_f32, 20.0_f32, 15.0_f32, 1.5_f32),
            ControlSize::Lg => (42.0_f32, 24.0_f32, 18.0_f32, 2.0_f32),
        };
        // Account for 1px border on both sides (`track_w - 2.0`).
        let inner_w = track_w - 2.0;
        let inner_h = track_h - 2.0;
        let travel = (inner_w - knob_d - inset * 2.0).max(0.0);
        let top_offset = ((inner_h - knob_d) * 0.5).max(0.0);

        let off_bg = if disabled {
            theme
                .track_off_bg()
                .alpha(if theme.is_light { 0.45 } else { 0.55 })
        } else {
            theme.track_off_bg()
        };
        let on_bg = if disabled {
            lerp_hsla(theme.track_off_bg(), theme.accent, 0.25).alpha(if theme.is_light {
                0.65
            } else {
                0.60
            })
        } else {
            theme.accent
        };
        let off_border = theme.border_subtle;
        let on_border = if disabled {
            theme.accent.alpha(if theme.is_light { 0.24 } else { 0.22 })
        } else {
            theme.accent.alpha(0.0)
        };
        let knob_bg: Hsla = if disabled {
            rgba(0xFFFFFFB8).into()
        } else {
            rgba(0xFFFFFFFA).into()
        };
        let knob_shadow = theme.thumb_shadow();
        let target = if self.checked { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let track_bg = lerp_hsla(off_bg, on_bg, clamped);
                let track_border = lerp_hsla(off_border, on_border, clamped);

                // Subtle mid-flight pill stretch when springs are active (zero layout thrash).
                let mid = (1.0 - (2.0 * clamped - 1.0).abs()).max(0.0);
                let stretch = if allow_stretch { mid * 2.6 } else { 0.0 };
                let knob_w = knob_d + stretch;
                let max_left = (inner_w - knob_w - inset).max(inset);
                let raw_left = inset + t.clamp(-0.06, 1.06) * travel - stretch * 0.5;
                let knob_left = raw_left.clamp(inset * 0.5, max_left);

                let hover_bg = lerp_hsla(theme.control_hover, theme.accent_hover(), clamped);
                let track =
                    with_hover_motion("switch-hover", interactive, &policy, move |hover_t| {
                        let cur_bg = lerp_hsla(track_bg, hover_bg, hover_t);
                        root.id("switch-track")
                            .relative()
                            .w(px(track_w))
                            .h(px(track_h))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(cur_bg)
                            .border_1()
                            .border_color(track_border)
                            .when(show_focus_ring, |d| apply_focus_ring(d, true, &theme))
                            .when(interactive, |d| {
                                let key_toggle = on_toggle.clone();
                                d.cursor_pointer()
                                    .when_some(focus_handle, |el, fh| {
                                        el.track_focus(&fh).on_key_down(
                                            move |ev: &KeyDownEvent, window, cx| {
                                                if is_activation_key(&ev.keystroke) {
                                                    cx.stop_propagation();
                                                    if let Some(ref handler) = key_toggle {
                                                        handler(window, cx);
                                                    }
                                                }
                                            },
                                        )
                                    })
                                    .when_some(on_toggle, |el, handler| {
                                        el.on_click(move |_, window, cx| handler(window, cx))
                                    })
                            })
                            .child(
                                div()
                                    .absolute()
                                    .top(px(top_offset))
                                    .left(px(knob_left))
                                    .w(px(knob_w))
                                    .h(px(knob_d))
                                    .rounded_full()
                                    .bg(knob_bg)
                                    .shadow(knob_shadow),
                            )
                    });

                div().flex_shrink_0().child(track)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Full-width borderless preference toggle row embedding an animated [`Switch`].
#[derive(IntoElement)]
pub struct ToggleRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    badge: Option<SharedString>,
    checked: bool,
    disabled: bool,
    indent: bool,
    size: ControlSize,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_toggle: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl ToggleRow {
    /// Creates a full-width toggle row with `title` and current `checked` state.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        checked: bool,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            badge: None,
            checked,
            disabled: false,
            indent: false,
            size: ControlSize::Sm,
            theme: *theme,
            motion: None,
            on_toggle: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Switch),
            focus_handle: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        let s: SharedString = subtitle.into();
        if !s.is_empty() {
            self.subtitle = Some(s);
        }
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Indents the row with a subtle `2px` vertical rail cue for dependent child settings,
    /// matching [`crate::SettingRow::indent`].
    pub fn indent(mut self, indent: bool) -> Self {
        self.indent = indent;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for ToggleRow {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.title.clone());
        }
        if props.description.is_none() {
            props.description.clone_from(&self.subtitle);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Switch);
        }
        props.checked = Some(self.checked);
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for ToggleRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let focus_handle = self.focus_handle;
        let show_focus_ring = !self.disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let hover_bg = self.theme.control_hover;
        let active_bg = self.theme.control_active;
        let title_color = if self.disabled {
            self.theme.disabled_text()
        } else {
            self.theme.text
        };
        let subtitle_color = if self.disabled {
            self.theme.disabled_text()
        } else {
            self.theme.text_muted
        };

        let switch = Switch::new("row-switch", self.checked, &self.theme)
            .size(self.size)
            .disabled(self.disabled)
            .passive()
            .motion(policy);

        let mut title_row = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(title_color)
                    .child(self.title),
            );

        let (badge_bg, badge_fg) = if self.disabled {
            (self.theme.pill_bg, self.theme.disabled_text())
        } else {
            (self.theme.accent_subtle, self.theme.accent)
        };

        if let Some(badge) = self.badge {
            title_row = title_row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(self.theme.radius_xs))
                    .bg(badge_bg)
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(badge_fg)
                    .child(badge),
            );
        }

        let mut text_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(title_row);

        if let Some(sub) = self.subtitle {
            text_col = text_col.child(
                div()
                    .text_size(px(11.0))
                    .text_color(subtitle_color)
                    .child(sub),
            );
        }

        let disabled = self.disabled;
        let indent = self.indent;
        let radius_sm = self.theme.radius_sm;
        let on_toggle = self.on_toggle;

        with_hover_motion(self.id, !disabled, &policy, move |hover_t| {
            let bg = lerp_hsla(transparent_black(), hover_bg, hover_t);
            let mut row = div()
                .id("toggle-row-body")
                .relative()
                .w_full()
                .min_w(px(0.0))
                .px(px(12.0))
                .when(indent, |d| d.pl(px(26.0)))
                .py(px(9.0))
                .rounded(px(radius_sm))
                .bg(bg)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(14.0))
                .when(show_focus_ring, |d| apply_focus_ring(d, true, &theme))
                .when(indent, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(12.0))
                            .top(px(8.0))
                            .bottom(px(8.0))
                            .w(px(2.0))
                            .rounded_full()
                            .bg(theme.border_divider),
                    )
                })
                .child(text_col)
                .child(switch);

            if !disabled {
                let key_toggle = on_toggle.clone();
                row = row
                    .cursor_pointer()
                    .when_some(focus_handle, |d, fh| {
                        d.track_focus(&fh)
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                if is_activation_key(&ev.keystroke) {
                                    cx.stop_propagation();
                                    if let Some(ref handler) = key_toggle {
                                        handler(window, cx);
                                    }
                                }
                            })
                    })
                    .active(move |s| s.bg(active_bg))
                    .when_some(on_toggle, |d, handler| {
                        d.on_click(move |_, window, cx| handler(window, cx))
                    });
            }

            row
        })
    }
}

/// Animated checkbox with smooth background/border blend and GPU-scaled checkmark pop-in.
#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    check_icon: IconSource,
    label: Option<SharedString>,
    disabled: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_toggle: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl Checkbox {
    /// Creates a [`Checkbox`] rendering `check_icon` when checked.
    pub fn new(
        id: impl Into<ElementId>,
        checked: bool,
        check_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            checked,
            check_icon: check_icon.into(),
            label: None,
            disabled: false,
            theme: *theme,
            motion: None,
            on_toggle: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Checkbox),
            focus_handle: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for Checkbox {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label.clone_from(&self.label);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Checkbox);
        }
        props.checked = Some(self.checked);
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let disabled = self.disabled;
        let check_icon = self.check_icon;
        let label = self.label;
        let on_toggle = self.on_toggle;
        let focus_handle = self.focus_handle;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let allow_detent = !disabled && !policy.effective_reduced_motion();

        let off_bg = transparent_black();
        let on_bg = if disabled {
            theme.accent.alpha(0.40)
        } else {
            theme.accent
        };
        let off_border = if disabled {
            theme.border_subtle
        } else {
            theme.border_overlay
        };
        let on_border = on_bg;
        let check_fg = theme.accent_fg;
        let label_fg = if disabled {
            theme.disabled_text()
        } else {
            theme.text
        };
        let target = if self.checked { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Bouncy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let fill = lerp_hsla(off_bg, on_bg, clamped);
                let border = lerp_hsla(off_border, on_border, clamped);
                let check_scale = lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12));

                let hover_box_border = theme.accent;
                let hover_box_bg = lerp_hsla(theme.control_hover, theme.accent_hover(), clamped);

                let row = with_hover_motion("checkbox-hover", !disabled, &policy, move |hover_t| {
                    let cur_fill = lerp_hsla(fill, hover_box_bg, hover_t);
                    let cur_border = lerp_hsla(border, hover_box_border, hover_t);
                    let mut box_el = div()
                        .w(px(16.0))
                        .h(px(16.0))
                        .flex_shrink_0()
                        .rounded(px(theme.radius_xs))
                        .bg(cur_fill)
                        .border_1()
                        .border_color(cur_border)
                        .flex()
                        .items_center()
                        .justify_center();

                    if clamped > 0.02 {
                        box_el = box_el.child(
                            Icon::new(check_icon, 11.0, check_fg)
                                .scale(check_scale)
                                .alpha(clamped),
                        );
                    }

                    let mut row = root
                        .id("checkbox-root")
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(theme.radius_xs))
                        .when(show_focus_ring, |d| apply_focus_ring(d, true, &theme))
                        .child(box_el)
                        .when_some(label, |d, text| {
                            d.child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(label_fg)
                                    .child(text),
                            )
                        });

                    if !disabled {
                        let key_toggle = on_toggle.clone();
                        row = row
                            .cursor_pointer()
                            .when_some(focus_handle, |d, fh| {
                                d.track_focus(&fh).on_key_down(
                                    move |ev: &KeyDownEvent, window, cx| {
                                        if is_activation_key(&ev.keystroke) {
                                            cx.stop_propagation();
                                            if let Some(ref handler) = key_toggle {
                                                handler(window, cx);
                                            }
                                        }
                                    },
                                )
                            })
                            .active(move |s| {
                                if allow_detent {
                                    s.relative().top(px(0.5))
                                } else {
                                    s
                                }
                            })
                            .when_some(on_toggle, |d, handler| {
                                d.on_click(move |_, window, cx| handler(window, cx))
                            });
                    }
                    row
                });

                div().min_w(px(0.0)).child(row)
            },
        )
        .channel(MotionChannel::Control)
    }
}
