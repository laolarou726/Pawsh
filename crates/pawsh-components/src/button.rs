//! Interactive button, icon-button, split-button, and selectable chip components.
//!
//! All controls support explicit `&ComponentTheme` tokens, automatic [`MotionPolicy`] resolution
//! (with `.motion(policy)` override), tactile hover & press detent feedback (`.active()`),
//! optional GPUI tooltips, and smooth retargetable selection/rotation transitions.

use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::overlay::TooltipView;
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, Tone, WhenExt, resolve_motion};
use gpui::{
    App, AppContext, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
    transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_hsla, with_motion_value,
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
            fg: theme.disabled_text(),
            hover_fg: theme.disabled_text(),
            has_border,
        };
    }

    if selected && matches!(variant, ButtonVariant::Secondary | ButtonVariant::Ghost) {
        return ButtonPalette {
            bg: theme.accent_subtle,
            hover_bg: theme.accent_subtle_hover(),
            active_bg: theme.accent_subtle_pressed(),
            border: theme.accent.alpha(if theme.is_light { 0.44 } else { 0.48 }),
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
            border: transparent_black(),
            fg: theme.accent_fg,
            hover_fg: theme.accent_fg,
            has_border: false,
        },
        ButtonVariant::Secondary => ButtonPalette {
            bg: theme.control_bg,
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: theme.border_subtle,
            fg: theme.text,
            hover_fg: theme.text,
            has_border: true,
        },
        ButtonVariant::Subtle => ButtonPalette {
            bg: theme.accent_subtle,
            hover_bg: theme.accent_subtle_hover(),
            active_bg: theme.accent_subtle_pressed(),
            border: transparent_black(),
            fg: theme.accent,
            hover_fg: theme.accent,
            has_border: false,
        },
        ButtonVariant::Ghost => ButtonPalette {
            bg: transparent_black(),
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: transparent_black(),
            fg: theme.text_muted,
            hover_fg: theme.text,
            has_border: false,
        },
        ButtonVariant::Danger => {
            let fg = theme.solid_tone_fg(Tone::Danger);
            ButtonPalette {
                bg: theme.danger,
                hover_bg: theme.danger.alpha(0.88),
                active_bg: theme.danger.alpha(0.76),
                border: transparent_black(),
                fg,
                hover_fg: fg,
                has_border: false,
            }
        }
        ButtonVariant::DangerOutline => {
            let (bg, fg, border) = theme.tone_colors(Tone::Danger);
            ButtonPalette {
                bg,
                hover_bg: theme.danger.alpha(if theme.is_light { 0.18 } else { 0.22 }),
                active_bg: theme.danger.alpha(if theme.is_light { 0.24 } else { 0.28 }),
                border,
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
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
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

        let mut el = div()
            .id(self.id)
            .h(px(self.size.height_px()))
            .px(px(self.size.padding_x_px()))
            .rounded(px(self.size.radius_px()))
            .bg(palette.bg)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(gap_px))
            .whitespace_nowrap()
            .text_size(px(self.size.font_size_px()))
            .font_weight(font_weight)
            .text_color(palette.fg)
            .when(self.full_width, Styled::w_full)
            .when(!self.full_width, Styled::flex_shrink_0)
            .when(palette.has_border, |d| {
                d.border_1().border_color(palette.border)
            });

        if let Some(ic) = self.icon {
            el = el.child(render_svg_icon(ic, icon_px, palette.fg));
        }

        el = el.child(self.label);

        if let Some(ic) = self.trailing_icon {
            el = el.child(render_svg_icon(ic, icon_px, palette.fg));
        }

        if let Some((tip_text, tip_shortcut)) = self.tooltip {
            let theme = self.theme;
            let motion_override = self.motion;
            el = el.tooltip(move |_window, cx| {
                let p = resolve_motion(motion_override, cx);
                cx.new(|_| TooltipView::new(tip_text.clone(), tip_shortcut.clone(), &theme, p))
                    .into()
            });
        }

        if !self.disabled {
            let hover_bg = palette.hover_bg;
            let hover_fg = palette.hover_fg;
            let active_bg = palette.active_bg;
            el = el
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .when_some(self.on_click, |d, handler| {
                    d.on_click(move |_, window, cx| handler(window, cx))
                });
        }

        el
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
    box_size: f32,
    icon_size: f32,
    radius: f32,
    active: bool,
    disabled: bool,
    rotate_deg: f32,
    animate_rotation: bool,
    tooltip: Option<(SharedString, Option<SharedString>)>,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    /// Creates a compact `26×26px` ghost icon button with a `14px` SVG icon.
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
            box_size: ControlSize::Sm.height_px(),
            icon_size: ControlSize::Sm.icon_size_px(),
            radius: ControlSize::Sm.radius_px(),
            active: false,
            disabled: false,
            rotate_deg: 0.0,
            animate_rotation: false,
            tooltip: None,
            motion: None,
            on_click: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.box_size = size.height_px();
        self.icon_size = size.icon_size_px();
        self.radius = size.radius_px();
        self
    }

    pub fn box_size(mut self, box_size: f32) -> Self {
        self.box_size = box_size;
        self
    }

    pub fn icon_size(mut self, icon_size: f32) -> Self {
        self.icon_size = icon_size;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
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
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let palette = resolve_button_palette(self.variant, self.active, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let icon = self.icon;
        let icon_size = self.icon_size;
        let fg = palette.fg;

        let mut el = div()
            .id(self.id)
            .w(px(self.box_size))
            .h(px(self.box_size))
            .flex_shrink_0()
            .rounded(px(self.radius))
            .bg(palette.bg)
            .flex()
            .items_center()
            .justify_center()
            .when(palette.has_border, |d| {
                d.border_1().border_color(palette.border)
            });

        if self.animate_rotation {
            el = el.child(
                with_motion_value(
                    "icon-btn-rot",
                    div().flex().items_center().justify_center(),
                    self.rotate_deg,
                    &policy,
                    SpringPreset::Snappy,
                    MotionTokens::DEFAULT.fast,
                    move |wrap, deg| wrap.child(Icon::new(icon, icon_size, fg).rotate_deg(deg)),
                )
                .channel(MotionChannel::Control),
            );
        } else {
            el = el.child(Icon::new(icon, icon_size, fg).rotate_deg(self.rotate_deg));
        }

        if let Some((tip_text, tip_shortcut)) = self.tooltip {
            let theme = self.theme;
            let motion_override = self.motion;
            el = el.tooltip(move |_window, cx| {
                let p = resolve_motion(motion_override, cx);
                cx.new(|_| TooltipView::new(tip_text.clone(), tip_shortcut.clone(), &theme, p))
                    .into()
            });
        }

        if !self.disabled {
            let hover_bg = palette.hover_bg;
            let hover_fg = palette.hover_fg;
            let active_bg = palette.active_bg;
            el = el
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .when_some(self.on_click, |d, handler| {
                    d.on_click(move |_, window, cx| handler(window, cx))
                });
        }

        el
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let palette = resolve_button_palette(self.variant, false, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let height = self.size.height_px();
        let icon_px = self.size.icon_size_px();
        let divider_color = match self.variant {
            ButtonVariant::Primary | ButtonVariant::Danger => palette.fg.alpha(0.24),
            _ => self.theme.border_divider,
        };

        let mut primary = div()
            .id("split-primary")
            .h_full()
            .px(px(self.size.padding_x_px()))
            .flex()
            .items_center()
            .gap(px(5.0))
            .whitespace_nowrap()
            .text_size(px(self.size.font_size_px()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.fg)
            .when_some(self.icon, |d, ic| {
                d.child(render_svg_icon(ic, icon_px, palette.fg))
            })
            .child(self.label);

        let chevron = self.chevron_icon;
        let chevron_fg = palette.fg;
        let chevron_target = if self.menu_open { 180.0 } else { 0.0 };
        let mut menu_btn = div()
            .id("split-menu")
            .h_full()
            .px(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .when(self.menu_open && !self.disabled, |d| d.bg(palette.hover_bg))
            .child(
                with_motion_value(
                    "split-chevron",
                    div().flex().items_center().justify_center(),
                    chevron_target,
                    &policy,
                    SpringPreset::Snappy,
                    MotionTokens::DEFAULT.fast,
                    move |wrap, deg| {
                        wrap.child(Icon::new(chevron, icon_px - 1.0, chevron_fg).rotate_deg(deg))
                    },
                )
                .channel(MotionChannel::Control),
            );

        if !self.disabled {
            let hover_bg = palette.hover_bg;
            let active_bg = palette.active_bg;
            primary = primary
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .when_some(self.on_click, |d, handler| {
                    d.on_click(move |_, window, cx| handler(window, cx))
                });

            menu_btn = menu_btn
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| {
                    let styled = s.bg(active_bg);
                    if allow_detent {
                        styled.relative().top(px(0.5))
                    } else {
                        styled
                    }
                })
                .when_some(self.on_menu_click, |d, handler| {
                    d.on_click(move |_, window, cx| handler(window, cx))
                });
        }

        div()
            .id(self.id)
            .h(px(height))
            .flex_shrink_0()
            .rounded(px(self.size.radius_px()))
            .overflow_hidden()
            .bg(palette.bg)
            .flex()
            .items_center()
            .when(palette.has_border, |d| {
                d.border_1().border_color(palette.border)
            })
            .child(primary)
            .child(div().w(px(1.0)).h(px(height * 0.56)).bg(divider_color))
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
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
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
            motion: None,
            on_click: None,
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

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Chip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active = self.active;
        let disabled = self.disabled;
        let bordered = self.bordered;
        let label = self.label;
        let icon = self.icon;
        let on_click = self.on_click;
        let allow_detent = !disabled && !policy.effective_reduced_motion();

        let (active_bg, active_fg, active_border) = theme.tone_colors(self.tone);
        let inactive_bg = theme.control_bg;
        let inactive_fg = theme.text_muted;
        let inactive_border = theme.border_subtle;
        let hover_bg = if active {
            active_fg.alpha(if theme.is_light { 0.19 } else { 0.22 })
        } else {
            theme.control_hover
        };
        let pressed_bg = if active {
            active_fg.alpha(if theme.is_light { 0.25 } else { 0.28 })
        } else {
            theme.control_active
        };
        let hover_fg = if active { active_fg } else { theme.text };

        let (px_pad, py_pad, font_px, icon_px, radius_px) = match self.size {
            ControlSize::Xs => (6.0, 2.5, 10.5, 11.0, 5.0),
            ControlSize::Sm => (8.0, 4.0, 11.5, 13.0, 6.0),
            ControlSize::Md => (10.0, 5.0, 12.0, 14.0, 7.0),
            ControlSize::Lg => (12.0, 6.0, 12.5, 15.0, 8.0),
        };

        let target = if active && !disabled { 1.0 } else { 0.0 };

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

                let mut el = root
                    .id("chip-body")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(px_pad))
                    .py(px(py_pad))
                    .rounded(px(radius_px))
                    .bg(bg)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(font_px))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(fg)
                    .when(bordered, |d| d.border_1().border_color(border));

                if let Some(ic) = icon {
                    el = el.child(render_svg_icon(ic, icon_px, fg));
                }
                el = el.child(label);

                if !disabled {
                    el = el
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                        .active(move |s| {
                            let styled = s.bg(pressed_bg);
                            if allow_detent {
                                styled.relative().top(px(0.5))
                            } else {
                                styled
                            }
                        })
                        .when_some(on_click, |d, handler| {
                            d.on_click(move |_, window, cx| handler(window, cx))
                        });
                }
                div().flex_shrink_0().child(el)
            },
        )
        .channel(MotionChannel::Control)
    }
}
