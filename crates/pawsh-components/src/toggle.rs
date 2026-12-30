//! Animated boolean toggle controls: [`Switch`], [`ToggleRow`], and [`Checkbox`].
//!
//! Uses [`pawsh_motion::with_motion_value`] on [`pawsh_motion::MotionChannel::Control`] so
//! rapid toggles retarget smoothly with velocity-preserving springs on `Ultra`/`Balanced`,
//! degrade to lightweight eased interpolation or instant zero-frame snaps on `LowEnd`/`Off`,
//! and require zero parent animation fields.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, apply_group_row_inset_focus_ring,
    apply_inset_focus_ring, apply_outline_focus_ring, is_activation_key, resolve_focus_ring_color,
};
use crate::icon::{Icon, IconSource};
use crate::surface::GroupRowPosition;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, WhenExt, hover_motion_is_animated, resolve_motion,
    ui_rem,
};
use gpui_kit::base::{A11yDisabledExt as _, Switch as BaseSwitch, SwitchThumb, SwitchTrack};
use gpui_kit::{
    App, BoxShadow, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, RenderOnce, Role, SharedString,
    StatefulInteractiveElement, Styled, Toggled, Window, div, point, px, relative, rgba,
    transparent_black,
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
        let checked = self.checked;
        let disabled = self.disabled;
        let passive = !self.interactive;
        let interactive = self.interactive && !disabled;
        let on_toggle = self.on_toggle;
        let a11y_label = self.a11y.label;
        let has_explicit_focus = self.focus_handle.is_some();
        let (focus_handle, native_focus_visible) = if passive {
            (None, false)
        } else if let Some(fh) = self.focus_handle {
            let focused = fh.is_focused(window);
            (Some(fh), focused)
        } else {
            let fh = window
                .use_keyed_state((self.id.clone(), "switch-focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone();
            let focused = fh.is_focused(window) && window.last_input_was_keyboard();
            (Some(fh), focused)
        };
        let show_focus_ring = interactive && (self.a11y.focus_ring || native_focus_visible);
        let allow_stretch = !disabled && policy.allows_springs();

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
        let off_border = if theme.high_contrast {
            theme.border_overlay
        } else {
            theme.border_subtle
        };
        let on_border = if theme.high_contrast {
            theme.border_overlay
        } else if disabled {
            theme.accent.alpha(if theme.is_light { 0.24 } else { 0.22 })
        } else {
            theme.accent.alpha(0.0)
        };
        let knob_bg: Hsla = if disabled {
            rgba(0xFFFFFFB8).into()
        } else if theme.high_contrast {
            if checked { theme.accent_fg } else { theme.text }
        } else {
            rgba(0xFFFFFFFA).into()
        };
        let hover_off_bg = if theme.is_light {
            Hsla::from(rgba(0x181C2AFF)).alpha(0.28)
        } else {
            theme
                .track_off_bg()
                .alpha((theme.track_off_bg().a + 0.06).min(0.45))
        };
        let knob_shadow = theme.thumb_shadow();
        let anim_policy = if disabled {
            MotionPolicy::instant()
        } else {
            policy
        };
        let target = if checked { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div().flex_shrink_0(),
            target,
            &anim_policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |wrapper, t| {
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

                if passive {
                    let knob = div()
                        .absolute()
                        .top(ui_rem(top_offset))
                        .left(ui_rem(knob_left))
                        .w(ui_rem(knob_w))
                        .h(ui_rem(knob_d))
                        .rounded_full()
                        .bg(knob_bg)
                        .shadow(knob_shadow);
                    let visual_track = div()
                        .relative()
                        .w(ui_rem(track_w))
                        .h(ui_rem(track_h))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(track_bg)
                        .border_1()
                        .border_color(track_border)
                        .child(knob);
                    wrapper.child(visual_track)
                } else {
                    let hover_bg = lerp_hsla(hover_off_bg, theme.accent_hover(), clamped);
                    let control =
                        with_hover_motion("switch-hover", interactive, &policy, move |hover_t| {
                            let cur_bg = lerp_hsla(track_bg, hover_bg, hover_t);
                            let knob = SwitchThumb::new(checked)
                                .disabled(disabled)
                                .absolute()
                                .top(ui_rem(top_offset))
                                .left(ui_rem(knob_left))
                                .w(ui_rem(knob_w))
                                .h(ui_rem(knob_d))
                                .rounded_full()
                                .bg(knob_bg)
                                .shadow(knob_shadow);
                            let track = apply_outline_focus_ring(
                                SwitchTrack::new("switch-track")
                                    .checked(checked)
                                    .disabled(disabled)
                                    .relative()
                                    .w(ui_rem(track_w))
                                    .h(ui_rem(track_h))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(cur_bg)
                                    .border_1()
                                    .border_color(track_border)
                                    .child(knob),
                                show_focus_ring,
                                track_h * 0.5,
                                0.0,
                                &theme,
                                theme.surface,
                            );

                            let mut sw = BaseSwitch::new("switch-control")
                                .checked(checked)
                                .disabled(disabled)
                                .flex_shrink_0()
                                .when_some(focus_handle, |s, fh| s.track_focus(&fh))
                                .when_some(a11y_label, BaseSwitch::accessibility_label)
                                .when(disabled, Styled::cursor_default)
                                .child(track);

                            if interactive {
                                sw = sw
                                    .cursor_pointer()
                                    .when(!has_explicit_focus, |s| {
                                        s.on_mouse_down(MouseButton::Left, |_, window, _| {
                                            window.prevent_default();
                                        })
                                    })
                                    .when_some(on_toggle, |s, handler| {
                                        s.on_change(move |_, _, window, cx| handler(window, cx))
                                    });
                            }

                            sw
                        });

                    wrapper.child(control)
                }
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
    group_position: Option<GroupRowPosition>,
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
            group_position: None,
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

    /// Configures this row's positional slot inside a [`crate::SettingsGroup`] so hover, active,
    /// and focus-ring corners match the container's concentric inner radius.
    ///
    /// When unset (`None`), standalone [`ToggleRow`] instances retain uniform `theme.radius_sm`
    /// corners.
    pub fn group_position(mut self, position: GroupRowPosition) -> Self {
        self.group_position = Some(position);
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

        let a11y_label = self.a11y.label.unwrap_or_else(|| self.title.clone());
        let mut title_row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.5))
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
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded(ui_rem(self.theme.radius_xs))
                    .bg(badge_bg)
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(badge_fg)
                    .child(badge),
            );
        }

        let mut text_col = div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .child(title_row);

        if let Some(sub) = self.subtitle {
            text_col = text_col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(subtitle_color)
                    .child(sub),
            );
        }

        let disabled = self.disabled;
        let checked = self.checked;
        let indent = self.indent;
        let group_position = self.group_position;
        let radius_sm = self.theme.radius_sm;
        let inner_r = GroupRowPosition::inner_radius(theme.radius_md, window.rem_size(), 1.0);
        let animated_hover = hover_motion_is_animated(&policy);
        let on_toggle = self.on_toggle;
        let m = theme.metrics;

        with_hover_motion(self.id, !disabled, &policy, move |hover_t| {
            let bg = lerp_hsla(transparent_black(), hover_bg, hover_t);
            let base_row = div()
                .id("toggle-row-body")
                .role(Role::Switch)
                .aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .aria_label(a11y_label)
                .relative()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(m.row_pad_x))
                .when(indent, |d| d.pl(ui_rem(m.row_indent_pl)))
                .py(ui_rem(m.row_pad_y));

            let mut row = if let Some(pos) = group_position {
                pos.apply_corners(base_row, inner_r)
            } else {
                base_row.rounded(ui_rem(radius_sm))
            }
            .bg(bg)
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(m.row_gap_h))
            .when(disabled, Styled::cursor_default)
            .when(show_focus_ring, |d| {
                if let Some(pos) = group_position {
                    apply_group_row_inset_focus_ring(d, true, pos, inner_r, &theme, theme.surface)
                } else {
                    apply_inset_focus_ring(d, true, radius_sm, &theme, theme.surface)
                }
            })
            .when(indent, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(ui_rem(m.row_pad_x))
                        .top(ui_rem(8.0))
                        .bottom(ui_rem(8.0))
                        .w(ui_rem(2.0))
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
                    .when(!animated_hover, |d| d.hover(move |s| s.bg(hover_bg)))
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

            row.a11y_disabled(disabled)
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
        let checked = self.checked;
        let disabled = self.disabled;
        let check_icon = self.check_icon;
        let label = self.label;
        let has_label = label.is_some();
        let a11y_label = self.a11y.label.or_else(|| label.clone());
        let on_toggle = self.on_toggle;
        let (focus_handle, native_focus_visible) = if let Some(fh) = self.focus_handle {
            let focused = fh.is_focused(window);
            (fh, focused)
        } else {
            let fh = window
                .use_keyed_state((self.id.clone(), "checkbox-focus"), cx, |_, cx| {
                    cx.focus_handle()
                })
                .read(cx)
                .clone();
            let focused = fh.is_focused(window) && window.last_input_was_keyboard();
            (fh, focused)
        };
        let show_focus_ring = !disabled && (self.a11y.focus_ring || native_focus_visible);
        let allow_detent = !disabled && !policy.effective_reduced_motion();
        let allow_shadows = !disabled && policy.allows_animated_shadows();

        let box_radius = if theme.radius_xs > 0.0 {
            (theme.radius_xs + 0.5).min(5.0)
        } else {
            0.0
        };

        let off_bg = if disabled {
            theme
                .control_bg
                .alpha(if theme.is_light { 0.55 } else { 0.45 })
        } else if theme.is_light && !theme.acrylic_blur {
            theme.surface
        } else {
            theme.control_bg
        };
        let on_bg = if disabled {
            theme.accent.alpha(0.38)
        } else {
            theme.accent
        };
        let off_border = if disabled {
            theme.border_subtle
        } else if theme.is_light {
            theme.text_muted.alpha(0.42)
        } else {
            theme.text_muted.alpha(0.48)
        };
        let on_border = on_bg;
        let hover_off_bg = lerp_hsla(
            theme.control_hover,
            theme.accent.alpha(if theme.is_light { 0.10 } else { 0.14 }),
            0.65,
        );
        let hover_off_border = theme.accent.alpha(if theme.is_light { 0.78 } else { 0.85 });
        let hover_on_bg = theme.accent_hover();
        let hover_on_border = hover_on_bg;
        let check_fg = if disabled {
            theme.accent_fg.alpha(0.65)
        } else {
            theme.accent_fg
        };
        let ring_color = resolve_focus_ring_color(&theme, theme.surface);
        let white_ink: Hsla = rgba(0xFFFFFFFF).into();
        let target = if checked { 1.0 } else { 0.0 };

        let wrapper = if has_label {
            div().min_w(ui_rem(0.0)).flex().items_center()
        } else {
            div().flex_shrink_0()
        };

        with_motion_value(
            self.id,
            wrapper,
            target,
            &policy,
            SpringPreset::Bouncy,
            MotionTokens::DEFAULT.fast,
            move |wrapper, t| {
                let clamped = t.clamp(0.0, 1.0);
                let base_fill = lerp_hsla(off_bg, on_bg, clamped);
                let base_border = lerp_hsla(off_border, on_border, clamped);
                let hover_fill = lerp_hsla(hover_off_bg, hover_on_bg, clamped);
                let hover_border = lerp_hsla(hover_off_border, hover_on_border, clamped);
                let pressed_fill = lerp_hsla(theme.control_active, theme.accent_pressed(), clamped);
                let pressed_border = lerp_hsla(theme.accent, theme.accent_pressed(), clamped);
                let check_scale = lerp_f32(0.50, 1.0, t.clamp(0.0, 1.12));

                let control =
                    with_hover_motion("checkbox-hover", !disabled, &policy, move |hover_t| {
                        let cur_fill = lerp_hsla(base_fill, hover_fill, hover_t);
                        let mut cur_border = lerp_hsla(base_border, hover_border, hover_t);
                        if show_focus_ring {
                            cur_border = lerp_hsla(cur_border, ring_color, 1.0 - clamped);
                        }

                        let mut indicator_shadows = Vec::new();
                        if allow_shadows {
                            if clamped < 0.5 {
                                let well_alpha = (1.0 - clamped * 2.0).clamp(0.0, 1.0);
                                if theme.is_light {
                                    indicator_shadows.push(BoxShadow {
                                        color: Hsla::from(rgba(0x181C2AFF))
                                            .alpha(0.08 * well_alpha),
                                        offset: point(px(0.0), px(1.0)),
                                        blur_radius: px(1.5),
                                        spread_radius: px(0.0),
                                        inset: false,
                                    });
                                } else {
                                    indicator_shadows.push(BoxShadow {
                                        color: Hsla::black().alpha(0.28 * well_alpha),
                                        offset: point(px(0.0), px(1.0)),
                                        blur_radius: px(1.5),
                                        spread_radius: px(0.0),
                                        inset: true,
                                    });
                                }
                            }
                            if clamped > 0.08 {
                                indicator_shadows.push(BoxShadow {
                                    color: theme.accent.alpha(
                                        (if theme.is_light { 0.22 } else { 0.26 }) * clamped,
                                    ),
                                    offset: point(px(0.0), px(1.0)),
                                    blur_radius: px(3.0),
                                    spread_radius: px(0.0),
                                    inset: false,
                                });
                            }
                        }

                        let mut box_inner = div()
                            .id("checkbox-box")
                            .size_full()
                            .relative()
                            .rounded(ui_rem(box_radius))
                            .bg(cur_fill)
                            .border_1()
                            .border_color(cur_border)
                            .when(!indicator_shadows.is_empty(), |d| {
                                d.shadow(indicator_shadows)
                            })
                            .flex()
                            .items_center()
                            .justify_center();

                        if !disabled {
                            box_inner = box_inner
                                .active(move |s| s.bg(pressed_fill).border_color(pressed_border));
                        }

                        // Delicate top specular sheen when checked for crisp tactile finish.
                        if !disabled && clamped > 0.25 {
                            let sheen_alpha = (if theme.is_light { 0.30 } else { 0.22 }) * clamped;
                            box_inner = box_inner.child(
                                div()
                                    .absolute()
                                    .top(ui_rem(0.0))
                                    .left(ui_rem(1.5))
                                    .right(ui_rem(1.5))
                                    .h(ui_rem(1.0))
                                    .rounded_full()
                                    .bg(white_ink.alpha(sheen_alpha)),
                            );
                        }

                        if clamped > 0.02 {
                            box_inner = box_inner.child(
                                Icon::new(check_icon, 11.5, check_fg)
                                    .scale(check_scale)
                                    .alpha(clamped),
                            );
                        }

                        let mut indicator = gpui_kit::base::CheckboxIndicator::new()
                            .checked(checked)
                            .disabled(disabled)
                            .relative()
                            .w(ui_rem(16.0))
                            .h(ui_rem(16.0))
                            .flex_shrink_0()
                            .child(box_inner);

                        // Soft border-only outer hover aura (zero interior fill bleed).
                        if !disabled && !show_focus_ring && hover_t > 0.02 {
                            let aura_alpha = (if theme.is_light { 0.16 } else { 0.22 }) * hover_t;
                            indicator = indicator.child(
                                div()
                                    .absolute()
                                    .top(ui_rem(-2.0))
                                    .left(ui_rem(-2.0))
                                    .right(ui_rem(-2.0))
                                    .bottom(ui_rem(-2.0))
                                    .rounded(ui_rem(box_radius + 2.0))
                                    .border_2()
                                    .border_color(theme.accent.alpha(aura_alpha)),
                            );
                        }

                        indicator = apply_outline_focus_ring(
                            indicator,
                            show_focus_ring,
                            box_radius,
                            0.0,
                            &theme,
                            theme.surface,
                        );

                        let label_fg = if disabled {
                            theme.disabled_text()
                        } else {
                            let idle_fg =
                                lerp_hsla(theme.text, theme.text_muted, 0.12 * (1.0 - clamped));
                            lerp_hsla(idle_fg, theme.text, hover_t)
                        };

                        let mut cb = gpui_kit::base::Checkbox::new("checkbox-control")
                            .checked(checked)
                            .disabled(disabled)
                            .track_focus(&focus_handle)
                            .when_some(a11y_label, gpui_kit::base::Checkbox::accessibility_label)
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default();
                            })
                            .flex()
                            .flex_row()
                            .when(has_label, |d| {
                                d.min_w(ui_rem(0.0))
                                    .max_w_full()
                                    .items_center()
                                    .gap(ui_rem(8.0))
                                    .py(ui_rem(1.0))
                            })
                            .when(!has_label, |d| {
                                d.flex_shrink_0().items_center().justify_center()
                            })
                            .child(indicator)
                            .when_some(label, |d, text| {
                                d.child(
                                    div()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(12.0))
                                        .line_height(relative(1.25))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(label_fg)
                                        .child(text),
                                )
                            });

                        if !disabled {
                            cb = cb
                                .cursor_pointer()
                                .active(move |s| {
                                    if allow_detent {
                                        s.relative().top(ui_rem(0.5))
                                    } else {
                                        s
                                    }
                                })
                                .when_some(on_toggle, |d, handler| {
                                    d.on_change(move |_, _, window, cx| handler(window, cx))
                                });
                        }

                        cb
                    });

                wrapper.child(control)
            },
        )
        .channel(MotionChannel::Control)
    }
}
