//! Interactive button, icon-button, split-button, and selectable chip components.
//!
//! All controls support explicit `&ComponentTheme` tokens, automatic [`MotionPolicy`] resolution
//! (with `.motion(policy)` override), tactile hover & press detent feedback (`.active()`),
//! optional GPUI tooltips, and smooth retargetable selection/rotation transitions.

use crate::icon::{Icon, IconSource, render_svg_icon, render_svg_icon_hoverable};
use crate::overlay::TooltipView;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, Tone, WhenExt, element_group_name, resolve_motion,
};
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
            border: transparent_black(),
            hover_border: transparent_black(),
            fg: theme.accent_fg,
            hover_fg: theme.accent_fg,
            has_border: false,
        },
        ButtonVariant::Secondary => ButtonPalette {
            bg: theme.control_bg,
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: theme.border_subtle,
            hover_border: theme.border_overlay,
            fg: theme.text,
            hover_fg: theme.text,
            has_border: true,
        },
        ButtonVariant::Subtle => ButtonPalette {
            bg: theme.accent_subtle,
            hover_bg: theme.accent_subtle_hover(),
            active_bg: theme.accent_subtle_pressed(),
            border: theme.accent.alpha(if theme.is_light { 0.22 } else { 0.24 }),
            hover_border: theme.accent.alpha(if theme.is_light { 0.36 } else { 0.40 }),
            fg: theme.accent,
            hover_fg: theme.accent,
            has_border: true,
        },
        ButtonVariant::Ghost => ButtonPalette {
            bg: transparent_black(),
            hover_bg: theme.control_hover,
            active_bg: theme.control_active,
            border: transparent_black(),
            hover_border: transparent_black(),
            fg: theme.text_muted,
            hover_fg: theme.text,
            has_border: false,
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
                border: transparent_black(),
                hover_border: transparent_black(),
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
                hover_border: theme.danger.alpha(if theme.is_light { 0.65 } else { 0.70 }),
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

        let hover_tint_changes = !self.disabled && palette.hover_fg != palette.fg;
        let group = hover_tint_changes.then(|| element_group_name("btn", &self.id));

        let mut el = div()
            .id(self.id)
            .when_some(group.clone(), InteractiveElement::group)
            .h(px(self.size.height_px()))
            .px(px(self.size.padding_x_px()))
            .rounded(px(self.size.radius_px()))
            .bg(palette.bg)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(gap_px))
            .text_size(px(self.size.font_size_px()))
            .font_weight(font_weight)
            .text_color(palette.fg)
            .when(self.full_width, |d| {
                d.w_full().min_w(px(0.0)).overflow_hidden()
            })
            .when(!self.full_width, Styled::flex_shrink_0)
            .when(palette.has_border, |d| {
                d.border_1().border_color(palette.border)
            });

        if let Some(ic) = self.icon {
            el = el.child(match group.clone() {
                Some(g) => render_svg_icon_hoverable(ic, icon_px, palette.fg, g, palette.hover_fg),
                None => render_svg_icon(ic, icon_px, palette.fg),
            });
        }

        el = el.child(
            div()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .when(self.full_width, Styled::truncate)
                .child(self.label),
        );

        if let Some(ic) = self.trailing_icon {
            el = el.child(match group {
                Some(g) => render_svg_icon_hoverable(ic, icon_px, palette.fg, g, palette.hover_fg),
                None => render_svg_icon(ic, icon_px, palette.fg),
            });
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
            let hover_border = palette.hover_border;
            let has_border = palette.has_border;
            let active_bg = palette.active_bg;
            el = el
                .cursor_pointer()
                .hover(move |s| {
                    let s = s.bg(hover_bg).text_color(hover_fg);
                    if has_border {
                        s.border_color(hover_border)
                    } else {
                        s
                    }
                })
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
    danger_hover: bool,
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
            danger_hover: false,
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
}

impl RenderOnce for IconButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let palette = resolve_button_palette(self.variant, self.active, self.disabled, &self.theme);
        let allow_detent = !self.disabled && !policy.effective_reduced_motion();
        let icon = self.icon;
        let icon_size = self.icon_size;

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
        let group =
            (!self.disabled && hover_fg != fg).then(|| element_group_name("ibtn", &self.id));

        let mut el = div()
            .id(self.id)
            .when_some(group.clone(), InteractiveElement::group)
            .w(px(self.box_size))
            .h(px(self.box_size))
            .flex_shrink_0()
            .rounded(px(self.radius))
            .bg(palette.bg)
            .text_color(fg)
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
                    move |wrap, deg| {
                        let ic = Icon::new(icon, icon_size, fg).rotate_deg(deg);
                        let ic = match group {
                            Some(g) => ic.hover_color(g, hover_fg),
                            None => ic,
                        };
                        wrap.child(ic)
                    },
                )
                .channel(MotionChannel::Control),
            );
        } else {
            let ic = Icon::new(icon, icon_size, fg).rotate_deg(self.rotate_deg);
            let ic = match group {
                Some(g) => ic.hover_color(g, hover_fg),
                None => ic,
            };
            el = el.child(ic);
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
            let hover_border = palette.hover_border;
            let has_border = palette.has_border;
            el = el
                .cursor_pointer()
                .hover(move |s| {
                    let s = s.bg(hover_bg).text_color(hover_fg);
                    if has_border {
                        s.border_color(hover_border)
                    } else {
                        s
                    }
                })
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

        let hover_tint_changes = !self.disabled && palette.hover_fg != palette.fg;
        let primary_group = hover_tint_changes.then(|| element_group_name("sbtn-p", &self.id));
        let menu_group = hover_tint_changes.then(|| element_group_name("sbtn-m", &self.id));

        let mut primary = div()
            .id("split-primary")
            .when_some(primary_group.clone(), InteractiveElement::group)
            .h_full()
            .px(px(self.size.padding_x_px()))
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(self.size.font_size_px()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.fg)
            .when_some(self.icon, |d, ic| {
                d.child(match primary_group {
                    Some(g) => {
                        render_svg_icon_hoverable(ic, icon_px, palette.fg, g, palette.hover_fg)
                    }
                    None => render_svg_icon(ic, icon_px, palette.fg),
                })
            })
            .child(div().min_w(px(0.0)).whitespace_nowrap().child(self.label));

        let chevron = self.chevron_icon;
        let chevron_fg = palette.fg;
        let chevron_hover_fg = palette.hover_fg;
        let chevron_target = if self.menu_open { 180.0 } else { 0.0 };
        let mut menu_btn = div()
            .id("split-menu")
            .when_some(menu_group.clone(), InteractiveElement::group)
            .h_full()
            .px(px(7.0))
            .text_color(palette.fg)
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
                        let ic = Icon::new(chevron, icon_px - 1.0, chevron_fg).rotate_deg(deg);
                        let ic = match menu_group {
                            Some(g) => ic.hover_color(g, chevron_hover_fg),
                            None => ic,
                        };
                        wrap.child(ic)
                    },
                )
                .channel(MotionChannel::Control),
            );

        if !self.disabled {
            let hover_bg = palette.hover_bg;
            let hover_fg = palette.hover_fg;
            let active_bg = palette.active_bg;
            primary = primary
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

            menu_btn = menu_btn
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
    max_width: Option<f32>,
    tooltip: Option<(SharedString, Option<SharedString>)>,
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
            max_width: None,
            tooltip: None,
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
        let max_width = self.max_width;
        let tooltip = self.tooltip;
        let on_click = self.on_click;
        let motion_override = self.motion;
        let interactive = !disabled && on_click.is_some();
        let allow_detent = interactive && !policy.effective_reduced_motion();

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

        let height_px = self.size.height_px();
        let (px_pad, font_px, icon_px, radius_px) = match self.size {
            ControlSize::Xs => (7.0, 10.5, 11.0, 5.0),
            ControlSize::Sm => (8.0, 11.5, 13.0, 6.0),
            ControlSize::Md => (10.0, 12.0, 14.0, 7.0),
            ControlSize::Lg => (12.0, 12.5, 15.0, 8.0),
        };
        let has_max_w = max_width.is_some();

        let target = if active && !disabled { 1.0 } else { 0.0 };
        let chip_group = interactive.then(|| element_group_name("chip", &self.id));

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
                    .when_some(chip_group.clone(), InteractiveElement::group)
                    .h(px(height_px))
                    .flex_shrink_0()
                    .px(px(px_pad))
                    .rounded(px(radius_px))
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .text_size(px(font_px))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(fg)
                    .when_some(max_width, |d, w| d.max_w(px(w)).overflow_hidden())
                    .when(bordered, |d| d.border_1().border_color(border));

                if let Some(ic) = icon {
                    el = el.child(match chip_group {
                        Some(g) if hover_fg != fg => {
                            render_svg_icon_hoverable(ic, icon_px, fg, g, hover_fg)
                        }
                        _ => render_svg_icon(ic, icon_px, fg),
                    });
                }
                el = el.child(
                    div()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .when(has_max_w, Styled::truncate)
                        .child(label),
                );

                if let Some((tip_text, tip_shortcut)) = tooltip {
                    el = el.tooltip(move |_window, cx| {
                        let p = resolve_motion(motion_override, cx);
                        cx.new(|_| {
                            TooltipView::new(tip_text.clone(), tip_shortcut.clone(), &theme, p)
                        })
                        .into()
                    });
                }

                if interactive {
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
