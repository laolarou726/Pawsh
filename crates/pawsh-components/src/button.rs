//! Interactive button, icon-button, split-button, and selectable chip components.
//!
//! All controls support explicit `&ComponentTheme` tokens, automatic [`MotionPolicy`] resolution
//! (with `.motion(policy)` override), tactile hover & press detent feedback (`.active()`),
//! optional GPUI tooltips, and smooth retargetable selection/rotation transitions.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, apply_outline_focus_ring_with_gap,
    focus_ring_overlay_with_gap, is_activation_key,
};
use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::overlay::TooltipView;
use crate::scale::{UiScale, ui_rem};
use crate::surface::GroupRowPosition;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, Tone, WhenExt, hover_motion_is_animated,
    resolve_motion,
};
use gpui_kit::base::FocusableExt as _;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::{
    App, AppContext, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, div, relative, transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_hsla, with_hover_motion,
    with_motion_value,
};
use std::rc::Rc;

/// Visual emphasis variant for [`Button`], [`IconButton`], and [`SplitButton`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    /// Solid accent primary CTA (`theme.accent` fill + WCAG AA `theme.accent_fg` ink).
    Primary,
    /// Quiet bordered secondary button (`theme.control_bg` + subtle border).
    #[default]
    Secondary,
    /// Tinted accent subtle button (`theme.accent_subtle` fill + `theme.accent` ink).
    Subtle,
    /// Borderless transparent ghost button revealing background on hover.
    Ghost,
    /// Solid semantic danger button for destructive confirmation actions.
    Danger,
    /// Tinted outline danger button for secondary destructive actions.
    DangerOutline,
}

#[derive(Clone, Copy)]
struct ButtonPalette {
    bg: Hsla,
    hover_bg: Hsla,
    active_bg: Hsla,
    border: Hsla,
    hover_border: Hsla,
    fg: Hsla,
    hover_fg: Hsla,
    has_border: bool,
}

fn resolve_button_palette(
    variant: ButtonVariant,
    selected: bool,
    disabled: bool,
    theme: &ComponentTheme,
) -> ButtonPalette {
    if disabled {
        let has_border = matches!(
            variant,
            ButtonVariant::Secondary | ButtonVariant::DangerOutline
        );
        let bg = match variant {
            ButtonVariant::Ghost => transparent_black(),
            _ => theme.control_bg,
        };
        return ButtonPalette {
            bg,
            hover_bg: bg,
            active_bg: bg,
            border: theme.border_subtle,
            hover_border: theme.border_subtle,
            fg: theme.disabled_text(),
            hover_fg: theme.disabled_text(),
            has_border,
        };
    }

    if selected && matches!(variant, ButtonVariant::Secondary | ButtonVariant::Ghost) {
        let border = theme.accent.alpha(if theme.is_light { 0.44 } else { 0.48 });
        return ButtonPalette {
            bg: theme.accent_subtle,
            hover_bg: theme.accent_subtle_hover(),
            active_bg: theme.accent_subtle_pressed(),
            border,
            hover_border: theme.accent.alpha(if theme.is_light { 0.58 } else { 0.62 }),
            fg: theme.accent,
            hover_fg: theme.accent,
            has_border: true,
        };
    }

    match variant {
        ButtonVariant::Primary => ButtonPalette {
            bg: theme.accent,
            hover_bg: theme.accent_hover(),
            active_bg: theme.accent_pressed(),
            border: if theme.high_contrast {
                theme.border_overlay
            } else {
                transparent_black()
            },
            hover_border: if theme.high_contrast {
                theme.border_overlay
            } else {
                transparent_black()
            },
            fg: theme.accent_fg,
            hover_fg: theme.accent_fg,
            has_border: theme.high_contrast,
        },
        ButtonVariant::Secondary => ButtonPalette {
            bg: theme.control_bg,
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: if theme.high_contrast {
                theme.border_overlay
            } else {
                theme.border_subtle
            },
            hover_border: if theme.high_contrast {
                theme.accent
            } else {
                theme.border_overlay
            },
            fg: theme.text,
            hover_fg: theme.text,
            has_border: true,
        },
        ButtonVariant::Subtle => ButtonPalette {
            bg: theme.accent_subtle,
            hover_bg: theme.accent_subtle_hover(),
            active_bg: theme.accent_subtle_pressed(),
            border: theme.accent.alpha(if theme.high_contrast {
                0.95
            } else if theme.is_light {
                0.22
            } else {
                0.24
            }),
            hover_border: theme.accent.alpha(if theme.high_contrast {
                1.0
            } else if theme.is_light {
                0.36
            } else {
                0.40
            }),
            fg: theme.accent,
            hover_fg: theme.accent,
            has_border: true,
        },
        ButtonVariant::Ghost => ButtonPalette {
            bg: transparent_black(),
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: transparent_black(),
            hover_border: if theme.high_contrast {
                theme.border_subtle
            } else {
                transparent_black()
            },
            fg: if theme.high_contrast {
                theme.text
            } else {
                theme.text_muted
            },
            hover_fg: theme.text,
            has_border: theme.high_contrast,
        },
        ButtonVariant::Danger => {
            let fg = theme.solid_tone_fg(Tone::Danger);
            let hover_delta = if theme.is_light { -0.05 } else { 0.05 };
            let press_delta = if theme.is_light { -0.10 } else { -0.06 };
            ButtonPalette {
                bg: theme.danger,
                hover_bg: Hsla {
                    l: (theme.danger.l + hover_delta).clamp(0.05, 0.95),
                    ..theme.danger
                },
                active_bg: Hsla {
                    l: (theme.danger.l + press_delta).clamp(0.04, 0.92),
                    ..theme.danger
                },
                border: if theme.high_contrast {
                    theme.border_overlay
                } else {
                    transparent_black()
                },
                hover_border: if theme.high_contrast {
                    theme.border_overlay
                } else {
                    transparent_black()
                },
                fg,
                hover_fg: fg,
                has_border: theme.high_contrast,
            }
        }
        ButtonVariant::DangerOutline => {
            let (bg, fg, border) = theme.tone_colors(Tone::Danger);
            ButtonPalette {
                bg,
                hover_bg: theme.danger.alpha(if theme.is_light { 0.18 } else { 0.22 }),
                active_bg: theme.danger.alpha(if theme.is_light { 0.24 } else { 0.28 }),
                border,
                hover_border: theme.danger.alpha(if theme.high_contrast {
                    1.0
                } else if theme.is_light {
                    0.65
                } else {
                    0.70
                }),
                fg,
                hover_fg: fg,
                has_border: true,
            }
        }
    }
}

/// Reusable action button with semantic variants, leading/trailing icons, tactile hover/press
/// feedback, optional tooltip, and zero-layout-shift press detent.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    theme: ComponentTheme,
    variant: ButtonVariant,
    size: ControlSize,
    icon: Option<IconSource>,
    trailing_icon: Option<IconSource>,
    full_width: bool,
    disabled: bool,
    selected: bool,
    tooltip: Option<(SharedString, Option<SharedString>)>,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl Button {
    /// Creates a new [`Button`] with [`ButtonVariant::Secondary`] and [`ControlSize::Md`].
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme: *theme,
            variant: ButtonVariant::Secondary,
            size: ControlSize::Md,
            icon: None,
            trailing_icon: None,
            full_width: false,
            disabled: false,
            selected: false,
            tooltip: None,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Button),
            focus_handle: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn trailing_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.trailing_icon = Some(icon.into());
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some((text.into(), None));
        self
    }

    pub fn tooltip_with_shortcut(
        mut self,
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> Self {
        self.tooltip = Some((text.into(), Some(shortcut.into())));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_description(mut self, description: impl Into<SharedString>) -> Self {
        self.a11y.description = Some(description.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn a11y_selected(mut self, selected: bool) -> Self {
        self.a11y.selected = Some(selected);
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

impl FocusableControl for Button {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.label.clone());
        }
        if props.description.is_none()
            && let Some((ref tip, ref shortcut)) = self.tooltip
        {
            props.description = Some(tip.clone());
            if props.shortcut.is_none() {
                props.shortcut.clone_from(shortcut);
            }
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Button);
        }
        if props.selected.is_none() && self.selected {
            props.selected = Some(true);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let palette =
            resolve_button_palette(self.variant, self.selected, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let icon_px = self.size.icon_size_px();
        let gap_px = match self.size {
            ControlSize::Xs => 4.0,
            ControlSize::Sm => 5.0,
            ControlSize::Md | ControlSize::Lg => 6.0,
        };
        let font_weight = match self.variant {
            ButtonVariant::Primary | ButtonVariant::Danger => FontWeight::SEMIBOLD,
            _ if self.selected => FontWeight::SEMIBOLD,
            _ => FontWeight::MEDIUM,
        };

        let disabled = self.disabled;
        let label = self.label;
        let icon = self.icon;
        let trailing_icon = self.trailing_icon;
        let full_width = self.full_width;
        let size = self.size;
        let tooltip = self.tooltip;
        let theme = self.theme;
        let motion_override = self.motion;
        let on_click = self.on_click;
        let focus_handle = self.focus_handle;
        let selected = self.selected;
        let a11y_label = self.a11y.label.unwrap_or_else(|| label.clone());
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));

        let kit_size = match size {
            ControlSize::Xs => gpui_kit::component::Size::XSmall,
            ControlSize::Sm => gpui_kit::component::Size::Small,
            ControlSize::Md => gpui_kit::component::Size::Medium,
            ControlSize::Lg => gpui_kit::component::Size::Large,
        };
        let ui_scale = UiScale::from_window(window);
        let base_custom = gpui_kit::component::button::ButtonCustomVariant::new(cx);

        with_hover_motion(self.id, !disabled, &policy, move |hover_t| {
            let bg = lerp_hsla(palette.bg, palette.hover_bg, hover_t);
            let fg = lerp_hsla(palette.fg, palette.hover_fg, hover_t);
            let border = lerp_hsla(palette.border, palette.hover_border, hover_t);
            let variant_style = base_custom
                .color(if palette.has_border {
                    border
                } else {
                    transparent_black()
                })
                .foreground(fg)
                .hover(bg)
                .hover_foreground(fg)
                .active(palette.active_bg);

            let font_px = size.font_size_px();
            let content = div()
                .min_w(ui_rem(0.0))
                .when(full_width, |d| d.w_full().overflow_hidden())
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(ui_rem(gap_px))
                .text_size(ui_rem(font_px))
                .line_height(relative(1.15))
                .font_weight(font_weight)
                .text_color(fg)
                .when_some(icon, |d, ic| d.child(render_svg_icon(ic, icon_px, fg)))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .when(full_width, Styled::truncate)
                        .text_size(ui_rem(font_px))
                        .line_height(relative(1.15))
                        .font_weight(font_weight)
                        .text_color(fg)
                        .child(label),
                )
                .when_some(trailing_icon, |d, ic| {
                    d.child(render_svg_icon(ic, icon_px, fg))
                });

            let ctrl = theme.metrics.control(size);
            let mut btn = gpui_kit::component::button::Button::new("btn-body")
                .with_variant(gpui_kit::component::button::ButtonVariant::Custom(
                    variant_style,
                ))
                .with_size(kit_size)
                .accessibility_label(a11y_label)
                .h(ui_rem(ctrl.height))
                .px(ui_rem(ctrl.padding_x))
                .rounded(ui_scale.to_px(ctrl.radius))
                .bg(bg)
                .text_color(fg)
                .text_size(ui_rem(font_px))
                .font_weight(font_weight)
                .disabled(disabled)
                .focus_ring(false)
                .when(full_width, |b| {
                    b.w_full().min_w(ui_rem(0.0)).overflow_hidden()
                })
                .when(!full_width, Styled::flex_shrink_0)
                .when(palette.has_border, |b| b.border_1().border_color(border))
                .when(selected, |b| b.aria_selected(true))
                .when(!disabled, Styled::cursor_pointer)
                .child(content);

            if !disabled {
                let active_bg = palette.active_bg;
                let key_click = on_click.clone();
                let prevent_focus_steal = focus_handle.is_none();
                btn = btn
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        if prevent_focus_steal {
                            window.prevent_default();
                        }
                        cx.stop_propagation();
                    })
                    .when_some(focus_handle, |b, fh| {
                        b.track_focus(&fh)
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                if is_activation_key(&ev.keystroke) {
                                    cx.stop_propagation();
                                    if let Some(ref handler) = key_click {
                                        handler(window, cx);
                                    }
                                }
                            })
                    })
                    .active(move |s| {
                        let styled = s.bg(active_bg);
                        if allow_detent {
                            styled.relative().top(ui_rem(0.5))
                        } else {
                            styled
                        }
                    })
                    .when_some(on_click, |b, handler| {
                        b.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            handler(window, cx);
                        })
                    });
            }

            if let Some((tip_text, tip_shortcut)) = tooltip {
                div()
                    .id("btn-tip-wrap")
                    .relative()
                    .when(full_width, |d| d.w_full().min_w(ui_rem(0.0)))
                    .when(!full_width, Styled::flex_shrink_0)
                    .when(show_focus_ring, |d| {
                        apply_outline_focus_ring_with_gap(
                            d,
                            true,
                            ctrl.radius,
                            0.0,
                            1.0,
                            &theme,
                            theme.surface,
                        )
                    })
                    .tooltip(move |_window, cx| {
                        let p = resolve_motion(motion_override, cx);
                        cx.new(|_| {
                            TooltipView::new(tip_text.clone(), tip_shortcut.clone(), &theme, p)
                        })
                        .into()
                    })
                    .child(btn)
                    .into_any_element()
            } else if show_focus_ring {
                div()
                    .relative()
                    .when(full_width, |d| d.w_full().min_w(ui_rem(0.0)))
                    .when(!full_width, Styled::flex_shrink_0)
                    .child(btn)
                    .child(focus_ring_overlay_with_gap(
                        ctrl.radius,
                        0.0,
                        1.0,
                        &theme,
                        theme.surface,
                    ))
                    .into_any_element()
            } else {
                btn.into_any_element()
            }
        })
    }
}

/// Compact square SVG icon button with optional GPU rotation animation, active/selected highlight,
/// press detent, and GPUI tooltip support.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: IconSource,
    theme: ComponentTheme,
    variant: ButtonVariant,
    size: ControlSize,
    box_size_override: Option<f32>,
    icon_size_override: Option<f32>,
    radius_override: Option<f32>,
    active: bool,
    disabled: bool,
    danger_hover: bool,
    rotate_deg: f32,
    animate_rotation: bool,
    tooltip: Option<(SharedString, Option<SharedString>)>,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl IconButton {
    /// Creates a compact ghost icon button sized from `ControlSize::Sm` under `theme.metrics`
    /// (`26×26px` Comfortable / `22×22px` Compact) with a `14px` SVG icon.
    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            theme: *theme,
            variant: ButtonVariant::Ghost,
            size: ControlSize::Sm,
            box_size_override: None,
            icon_size_override: None,
            radius_override: None,
            active: false,
            disabled: false,
            danger_hover: false,
            rotate_deg: 0.0,
            animate_rotation: false,
            tooltip: None,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::IconButton),
            focus_handle: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Sizes the icon button from `size` using `theme.metrics.control(size)` so it aligns cleanly
    /// with sibling [`Button`] / [`TextInput`] controls across both Comfortable and Compact modes.
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self.box_size_override = None;
        self.icon_size_override = None;
        self.radius_override = None;
        self
    }

    pub fn box_size(mut self, box_size: f32) -> Self {
        self.box_size_override = Some(box_size);
        self
    }

    pub fn icon_size(mut self, icon_size: f32) -> Self {
        self.icon_size_override = Some(icon_size);
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius_override = Some(radius);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Tints hover/press feedback with semantic `danger` fill and ink (ideal for close/delete icons).
    pub fn danger_hover(mut self, danger: bool) -> Self {
        self.danger_hover = danger;
        self
    }

    /// Sets static or animated clockwise GPU rotation in degrees.
    pub fn rotate_deg(mut self, degrees: f32) -> Self {
        self.rotate_deg = degrees;
        self
    }

    /// Enables smooth spring/eased rotation transitions when [`Self::rotate_deg`] changes.
    pub fn animate_rotation(mut self, animate: bool) -> Self {
        self.animate_rotation = animate;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some((text.into(), None));
        self
    }

    pub fn tooltip_with_shortcut(
        mut self,
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> Self {
        self.tooltip = Some((text.into(), Some(shortcut.into())));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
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

    pub fn a11y_selected(mut self, selected: bool) -> Self {
        self.a11y.selected = Some(selected);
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

impl FocusableControl for IconButton {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none()
            && let Some((ref tip, ref shortcut)) = self.tooltip
        {
            props.label = Some(tip.clone());
            if props.shortcut.is_none() {
                props.shortcut.clone_from(shortcut);
            }
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::IconButton);
        }
        if props.selected.is_none() && self.active {
            props.selected = Some(true);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let palette = resolve_button_palette(self.variant, self.active, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let icon = self.icon;
        let ctrl = self.theme.metrics.control(self.size);
        let box_size = self.box_size_override.unwrap_or(ctrl.height);
        let icon_size = self
            .icon_size_override
            .unwrap_or_else(|| self.size.icon_size_px());
        let radius = self.radius_override.unwrap_or(ctrl.radius);

        let hover_bg = if self.danger_hover {
            self.theme
                .danger
                .alpha(if self.theme.is_light { 0.14 } else { 0.18 })
        } else {
            palette.hover_bg
        };
        let hover_fg = if self.danger_hover {
            self.theme.danger
        } else {
            palette.hover_fg
        };
        let active_bg = if self.danger_hover {
            self.theme
                .danger
                .alpha(if self.theme.is_light { 0.22 } else { 0.26 })
        } else {
            palette.active_bg
        };
        let fg = palette.fg;
        let disabled = self.disabled;
        let animate_rotation = self.animate_rotation;
        let rotate_deg = self.rotate_deg;
        let tooltip = self.tooltip;
        let theme = self.theme;
        let on_click = self.on_click;
        let focus_handle = self.focus_handle;
        let a11y_label = self
            .a11y
            .label
            .or_else(|| tooltip.as_ref().map(|(tip, _)| tip.clone()));
        let active = self.active;
        let motion_override = self.motion;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));

        let ui_scale = UiScale::from_window(window);
        let base_custom = gpui_kit::component::button::ButtonCustomVariant::new(cx);

        with_hover_motion(self.id, !disabled, &policy, move |hover_t| {
            let bg = lerp_hsla(palette.bg, hover_bg, hover_t);
            let cur_fg = lerp_hsla(fg, hover_fg, hover_t);
            let border = lerp_hsla(palette.border, palette.hover_border, hover_t);
            let variant_style = base_custom
                .color(if palette.has_border {
                    border
                } else {
                    transparent_black()
                })
                .foreground(cur_fg)
                .hover(bg)
                .hover_foreground(cur_fg)
                .active(active_bg);

            let mut btn = gpui_kit::component::button::Button::new("ibtn-body")
                .with_variant(gpui_kit::component::button::ButtonVariant::Custom(
                    variant_style,
                ))
                .w(ui_rem(box_size))
                .h(ui_rem(box_size))
                .p_0()
                .flex_shrink_0()
                .rounded(ui_scale.to_px(radius))
                .bg(bg)
                .text_color(cur_fg)
                .disabled(disabled)
                .focus_ring(false)
                .when(palette.has_border, |d| d.border_1().border_color(border))
                .when(!disabled, Styled::cursor_pointer)
                .when_some(
                    a11y_label,
                    gpui_kit::component::button::Button::accessibility_label,
                )
                .when(active, |d| d.aria_selected(true));

            if animate_rotation {
                btn = btn.child(
                    with_motion_value(
                        "icon-btn-rot",
                        div().flex().items_center().justify_center(),
                        rotate_deg,
                        &policy,
                        SpringPreset::Snappy,
                        MotionTokens::DEFAULT.fast,
                        move |wrap, deg| {
                            wrap.child(Icon::new(icon, icon_size, cur_fg).rotate_deg(deg))
                        },
                    )
                    .channel(MotionChannel::Control),
                );
            } else {
                btn = btn.child(Icon::new(icon, icon_size, cur_fg).rotate_deg(rotate_deg));
            }

            if !disabled {
                let key_click = on_click.clone();
                let prevent_focus_steal = focus_handle.is_none();
                btn = btn
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        if prevent_focus_steal {
                            window.prevent_default();
                        }
                        cx.stop_propagation();
                    })
                    .when_some(focus_handle, |d, fh| {
                        d.track_focus(&fh)
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                if is_activation_key(&ev.keystroke) {
                                    cx.stop_propagation();
                                    if let Some(ref handler) = key_click {
                                        handler(window, cx);
                                    }
                                }
                            })
                    })
                    .active(move |s| {
                        let styled = s.bg(active_bg);
                        if allow_detent {
                            styled.relative().top(ui_rem(0.5))
                        } else {
                            styled
                        }
                    })
                    .when_some(on_click, |d, handler| {
                        d.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            handler(window, cx);
                        })
                    });
            }

            if let Some((tip_text, tip_shortcut)) = tooltip {
                div()
                    .id("ibtn-tip-wrap")
                    .relative()
                    .flex_shrink_0()
                    .when(show_focus_ring, |d| {
                        apply_outline_focus_ring_with_gap(
                            d,
                            true,
                            radius,
                            0.0,
                            1.0,
                            &theme,
                            theme.surface,
                        )
                    })
                    .tooltip(move |_window, cx| {
                        let p = resolve_motion(motion_override, cx);
                        cx.new(|_| {
                            TooltipView::new(tip_text.clone(), tip_shortcut.clone(), &theme, p)
                        })
                        .into()
                    })
                    .child(btn)
                    .into_any_element()
            } else if show_focus_ring {
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(btn)
                    .child(focus_ring_overlay_with_gap(
                        radius,
                        0.0,
                        1.0,
                        &theme,
                        theme.surface,
                    ))
                    .into_any_element()
            } else {
                btn.into_any_element()
            }
        })
    }
}

/// Primary action button paired with an attached dropdown chevron trigger featuring smooth
/// GPU chevron rotation (`0° ↔ 180°`) when `menu_open` toggles.
#[derive(IntoElement)]
pub struct SplitButton {
    id: ElementId,
    label: SharedString,
    chevron_icon: IconSource,
    theme: ComponentTheme,
    variant: ButtonVariant,
    size: ControlSize,
    icon: Option<IconSource>,
    menu_open: bool,
    disabled: bool,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    on_menu_click: Option<ClickHandler>,
}

impl SplitButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        chevron_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            chevron_icon: chevron_icon.into(),
            theme: *theme,
            variant: ButtonVariant::Secondary,
            size: ControlSize::Md,
            icon: None,
            menu_open: false,
            disabled: false,
            motion: None,
            on_click: None,
            on_menu_click: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn menu_open(mut self, open: bool) -> Self {
        self.menu_open = open;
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

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn on_menu_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_menu_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SplitButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let animated_hover = hover_motion_is_animated(&policy);
        let palette = resolve_button_palette(self.variant, false, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let ctrl = self.theme.metrics.control(self.size);
        let height = ctrl.height;
        let icon_px = self.size.icon_size_px();
        let border_px = if palette.has_border { 1.0 } else { 0.0 };
        let inner_r = GroupRowPosition::inner_radius(ctrl.radius, window.rem_size(), border_px);
        let divider_color = match self.variant {
            ButtonVariant::Primary | ButtonVariant::Danger => palette.fg.alpha(0.24),
            _ => self.theme.border_divider,
        };

        let disabled = self.disabled;
        let padding_x = ctrl.padding_x;
        let font_size = self.size.font_size_px();
        let kit_size = match self.size {
            ControlSize::Xs => gpui_kit::component::Size::XSmall,
            ControlSize::Sm => gpui_kit::component::Size::Small,
            ControlSize::Md => gpui_kit::component::Size::Medium,
            ControlSize::Lg => gpui_kit::component::Size::Large,
        };
        let icon = self.icon;
        let label = self.label;
        let on_click = self.on_click;
        let on_menu_click = self.on_menu_click;
        let menu_open = self.menu_open;
        let chevron = self.chevron_icon;
        let chevron_target = if menu_open { 180.0 } else { 0.0 };
        let menu_rest_bg = if menu_open && !disabled {
            palette.hover_bg
        } else {
            palette.bg
        };

        let base_custom = gpui_kit::component::button::ButtonCustomVariant::new(cx);

        let primary =
            with_hover_motion("split-primary-hover", !disabled, &policy, move |hover_t| {
                let bg = lerp_hsla(palette.bg, palette.hover_bg, hover_t);
                let fg = lerp_hsla(palette.fg, palette.hover_fg, hover_t);
                let hover_fill = if animated_hover { bg } else { palette.hover_bg };
                let hover_ink = if animated_hover { fg } else { palette.hover_fg };
                let variant_style = base_custom
                    .color(transparent_black())
                    .foreground(fg)
                    .hover(hover_fill)
                    .hover_foreground(hover_ink)
                    .active(palette.active_bg);
                let content = div()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(ui_rem(5.0))
                    .text_size(ui_rem(font_size))
                    .line_height(relative(1.15))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .when_some(icon, |d, ic| d.child(render_svg_icon(ic, icon_px, fg)))
                    .child(
                        div()
                            .min_w(ui_rem(0.0))
                            .whitespace_nowrap()
                            .text_size(ui_rem(font_size))
                            .line_height(relative(1.15))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(label),
                    );
                let mut el = gpui_kit::component::button::Button::new("split-primary")
                    .with_variant(gpui_kit::component::button::ButtonVariant::Custom(
                        variant_style,
                    ))
                    .with_size(kit_size)
                    .h_full()
                    .px(ui_rem(padding_x))
                    .rounded_none()
                    .rounded_l(inner_r)
                    .bg(bg)
                    .text_size(ui_rem(font_size))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .disabled(disabled)
                    .focus_ring(false)
                    .when(!disabled, Styled::cursor_pointer)
                    .child(content);
                if !disabled {
                    let active_bg = palette.active_bg;
                    el = el
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .active(move |s| {
                            let styled = s.bg(active_bg);
                            if allow_detent {
                                styled.relative().top(ui_rem(0.5))
                            } else {
                                styled
                            }
                        })
                        .when_some(on_click, |d, handler| {
                            d.on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                handler(window, cx);
                            })
                        });
                }
                el
            });

        let menu_btn = with_hover_motion("split-menu-hover", !disabled, &policy, move |hover_t| {
            let bg = lerp_hsla(menu_rest_bg, palette.hover_bg, hover_t);
            let fg = lerp_hsla(palette.fg, palette.hover_fg, hover_t);
            let hover_fill = if animated_hover { bg } else { palette.hover_bg };
            let hover_ink = if animated_hover { fg } else { palette.hover_fg };
            let variant_style = base_custom
                .color(transparent_black())
                .foreground(fg)
                .hover(hover_fill)
                .hover_foreground(hover_ink)
                .active(palette.active_bg);
            let mut el = gpui_kit::component::button::Button::new("split-menu")
                .with_variant(gpui_kit::component::button::ButtonVariant::Custom(
                    variant_style,
                ))
                .with_size(kit_size)
                .h_full()
                .px(ui_rem(7.0))
                .rounded_none()
                .rounded_r(inner_r)
                .bg(bg)
                .text_color(fg)
                .disabled(disabled)
                .focus_ring(false)
                .when(!disabled, Styled::cursor_pointer)
                .child(
                    with_motion_value(
                        "split-chevron",
                        div().flex().items_center().justify_center(),
                        chevron_target,
                        &policy,
                        SpringPreset::Snappy,
                        MotionTokens::DEFAULT.fast,
                        move |wrap, deg| {
                            wrap.child(Icon::new(chevron, icon_px - 1.0, fg).rotate_deg(deg))
                        },
                    )
                    .channel(MotionChannel::Control),
                );
            if !disabled {
                let active_bg = palette.active_bg;
                el = el
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .active(move |s| {
                        let styled = s.bg(active_bg);
                        if allow_detent {
                            styled.relative().top(ui_rem(0.5))
                        } else {
                            styled
                        }
                    })
                    .when_some(on_menu_click, |d, handler| {
                        d.on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            handler(window, cx);
                        })
                    });
            }
            el
        });

        div()
            .id(self.id)
            .h(ui_rem(height))
            .flex_shrink_0()
            .rounded(ui_rem(ctrl.radius))
            .overflow_hidden()
            .flex()
            .items_center()
            .when(palette.has_border, |d| {
                d.border_1().border_color(palette.border)
            })
            .child(primary)
            .child(
                div()
                    .h_full()
                    .w(ui_rem(1.0))
                    .bg(palette.bg)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(ui_rem(1.0))
                            .h(ui_rem(height * 0.56))
                            .bg(divider_color),
                    ),
            )
            .child(menu_btn)
    }
}

/// Selectable filter / preset / tag pill chip with smooth retargetable active-state color
/// blending via [`with_motion_value`].
#[derive(IntoElement)]
pub struct Chip {
    id: ElementId,
    label: SharedString,
    theme: ComponentTheme,
    active: bool,
    disabled: bool,
    bordered: bool,
    tone: Tone,
    icon: Option<IconSource>,
    size: ControlSize,
    max_width: Option<f32>,
    tooltip: Option<(SharedString, Option<SharedString>)>,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl Chip {
    /// Creates a quiet selectable pill chip defaulting to [`Tone::Accent`] and [`ControlSize::Sm`].
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme: *theme,
            active: false,
            disabled: false,
            bordered: false,
            tone: Tone::Accent,
            icon: None,
            size: ControlSize::Sm,
            max_width: None,
            tooltip: None,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Button),
            focus_handle: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    /// Constrains chip width and cleanly ellipsizes long labels.
    pub fn max_width(mut self, width_px: f32) -> Self {
        self.max_width = Some(width_px);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some((text.into(), None));
        self
    }

    pub fn tooltip_with_shortcut(
        mut self,
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> Self {
        self.tooltip = Some((text.into(), Some(shortcut.into())));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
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

    pub fn a11y_selected(mut self, selected: bool) -> Self {
        self.a11y.selected = Some(selected);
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

impl FocusableControl for Chip {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.label.clone());
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Button);
        }
        if props.selected.is_none() {
            props.selected = Some(self.active);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for Chip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let ui_scale = UiScale::from_window(window);
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active = self.active;
        let disabled = self.disabled;
        let bordered = self.bordered || theme.high_contrast;
        let label = self.label;
        let icon = self.icon;
        let max_width = self.max_width;
        let tooltip = self.tooltip;
        let on_click = self.on_click;
        let focus_handle = self.focus_handle;
        let motion_override = self.motion;
        let interactive = !disabled && on_click.is_some();
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let allow_detent = interactive && !policy.effective_reduced_motion();

        let (active_bg, active_fg, active_border) = theme.tone_colors(self.tone);
        let inactive_bg = theme.control_bg;
        let inactive_fg = theme.text_muted;
        let inactive_border = theme.border_subtle;
        let active_hover_bg = active_fg.alpha(if theme.is_light { 0.19 } else { 0.22 });
        let pressed_bg = if active {
            active_fg.alpha(if theme.is_light { 0.25 } else { 0.28 })
        } else {
            theme.control_active
        };

        let ctrl = theme.metrics.control(self.size);
        let height_px = ctrl.height;
        let kit_size = match self.size {
            ControlSize::Xs => gpui_kit::component::Size::XSmall,
            ControlSize::Sm => gpui_kit::component::Size::Small,
            ControlSize::Md => gpui_kit::component::Size::Medium,
            ControlSize::Lg => gpui_kit::component::Size::Large,
        };
        let (font_px, icon_px, gap_px) = match self.size {
            ControlSize::Xs => (10.5, 11.0, 4.0),
            ControlSize::Sm => (11.5, 13.0, 4.5),
            ControlSize::Md => (12.0, 14.0, 5.0),
            ControlSize::Lg => (12.5, 15.0, 5.5),
        };
        let px_pad = ctrl.chip_padding_x;
        let radius_px = ctrl.radius;
        let has_max_w = max_width.is_some();
        let active_hover_border = active_fg.alpha(if theme.is_light { 0.56 } else { 0.60 });

        let target = if active && !disabled { 1.0 } else { 0.0 };
        let base_custom = gpui_kit::component::button::ButtonCustomVariant::new(cx);

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.micro,
            move |root, t| {
                let t = t.clamp(0.0, 1.0);
                let bg = lerp_hsla(inactive_bg, active_bg, t);
                let fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(inactive_fg, active_fg, t)
                };
                let border = lerp_hsla(inactive_border, active_border, t);
                let target_hover_bg = lerp_hsla(theme.control_hover, active_hover_bg, t);
                let target_hover_fg = lerp_hsla(theme.text, active_fg, t);
                let target_hover_border = lerp_hsla(theme.border_overlay, active_hover_border, t);
                let label_weight = if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                };

                let chip_el =
                    with_hover_motion("chip-hover", interactive, &policy, move |hover_t| {
                        let final_bg = lerp_hsla(bg, target_hover_bg, hover_t);
                        let final_fg = if disabled {
                            fg
                        } else {
                            lerp_hsla(fg, target_hover_fg, hover_t)
                        };
                        let final_border = lerp_hsla(border, target_hover_border, hover_t);
                        let variant_style = base_custom
                            .color(if bordered {
                                final_border
                            } else {
                                transparent_black()
                            })
                            .foreground(final_fg)
                            .hover(final_bg)
                            .hover_foreground(final_fg)
                            .active(pressed_bg);

                        let content = div()
                            .min_w(ui_rem(0.0))
                            .when(has_max_w, Styled::overflow_hidden)
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap(ui_rem(gap_px))
                            .text_size(ui_rem(font_px))
                            .line_height(relative(1.1))
                            .font_weight(label_weight)
                            .text_color(final_fg)
                            .when_some(icon, |d, ic| {
                                d.child(render_svg_icon(ic, icon_px, final_fg))
                            })
                            .child(
                                div()
                                    .min_w(ui_rem(0.0))
                                    .whitespace_nowrap()
                                    .when(has_max_w, Styled::truncate)
                                    .text_size(ui_rem(font_px))
                                    .line_height(relative(1.1))
                                    .font_weight(label_weight)
                                    .text_color(final_fg)
                                    .child(label),
                            );

                        let el = if !interactive && !disabled {
                            let passive_el = div()
                                .id("chip-body")
                                .h(ui_rem(height_px))
                                .flex_shrink_0()
                                .px(ui_rem(px_pad))
                                .rounded(ui_rem(radius_px))
                                .bg(final_bg)
                                .text_color(final_fg)
                                .text_size(ui_rem(font_px))
                                .font_weight(label_weight)
                                .flex()
                                .items_center()
                                .justify_center()
                                .when_some(max_width, |d, w| d.max_w(ui_rem(w)).overflow_hidden())
                                .when(bordered, |d| d.border_1().border_color(final_border))
                                .child(content);
                            passive_el.into_any_element()
                        } else {
                            let mut btn = gpui_kit::component::button::Button::new("chip-body")
                                .with_variant(gpui_kit::component::button::ButtonVariant::Custom(
                                    variant_style,
                                ))
                                .with_size(kit_size)
                                .h(ui_rem(height_px))
                                .flex_shrink_0()
                                .px(ui_rem(px_pad))
                                .rounded(ui_scale.to_px(radius_px))
                                .bg(final_bg)
                                .text_color(final_fg)
                                .text_size(ui_rem(font_px))
                                .font_weight(label_weight)
                                .disabled(disabled)
                                .focus_ring(false)
                                .when_some(max_width, |d, w| d.max_w(ui_rem(w)).overflow_hidden())
                                .when(bordered, |d| d.border_1().border_color(final_border))
                                .when(active, |d| d.aria_selected(true))
                                .when(interactive, Styled::cursor_pointer)
                                .child(content);

                            if interactive {
                                let key_click = on_click.clone();
                                let prevent_focus_steal = focus_handle.is_none();
                                btn = btn
                                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                        if prevent_focus_steal {
                                            window.prevent_default();
                                        }
                                        cx.stop_propagation();
                                    })
                                    .when_some(focus_handle, |d, fh| {
                                        d.track_focus(&fh).on_key_down(
                                            move |ev: &KeyDownEvent, window, cx| {
                                                if is_activation_key(&ev.keystroke) {
                                                    cx.stop_propagation();
                                                    if let Some(ref handler) = key_click {
                                                        handler(window, cx);
                                                    }
                                                }
                                            },
                                        )
                                    })
                                    .active(move |s| {
                                        let styled = s.bg(pressed_bg);
                                        if allow_detent {
                                            styled.relative().top(ui_rem(0.5))
                                        } else {
                                            styled
                                        }
                                    })
                                    .when_some(on_click, |d, handler| {
                                        d.on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            handler(window, cx);
                                        })
                                    });
                            }
                            btn.into_any_element()
                        };

                        if let Some((tip_text, tip_shortcut)) = tooltip {
                            root.child(
                                div()
                                    .id("chip-tip-wrap")
                                    .relative()
                                    .flex_shrink_0()
                                    .when(show_focus_ring, |d| {
                                        apply_outline_focus_ring_with_gap(
                                            d,
                                            true,
                                            radius_px,
                                            0.0,
                                            1.0,
                                            &theme,
                                            theme.surface,
                                        )
                                    })
                                    .tooltip(move |_window, cx| {
                                        let p = resolve_motion(motion_override, cx);
                                        cx.new(|_| {
                                            TooltipView::new(
                                                tip_text.clone(),
                                                tip_shortcut.clone(),
                                                &theme,
                                                p,
                                            )
                                        })
                                        .into()
                                    })
                                    .child(el),
                            )
                        } else if show_focus_ring {
                            root.child(div().relative().flex_shrink_0().child(el).child(
                                focus_ring_overlay_with_gap(
                                    radius_px,
                                    0.0,
                                    1.0,
                                    &theme,
                                    theme.surface,
                                ),
                            ))
                        } else {
                            root.child(el)
                        }
                    });

                div().flex_shrink_0().child(chip_el)
            },
        )
        .channel(MotionChannel::Control)
    }
}
