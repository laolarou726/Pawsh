//! Surface containers, selectable cards, badges, status dots, callout banners, color swatches,
//! empty states, dividers, section headers, and smooth progress bars.

use crate::acrylic::{AcrylicBackdrop, AcrylicSurfaceKind};
use crate::button::{Button, ButtonVariant, IconButton};
use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, Elevation, Tone, WhenExt, resolve_motion,
};
use gpui::{
    Animation, AnimationExt, AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px, relative, rgba,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset, lerp_f32,
    lerp_hsla, with_motion_value,
};
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::Duration;

/// Styled surface container with semantic tone tinting, optional specular rim, and elevation shadow.
#[derive(IntoElement)]
pub struct Card {
    theme: ComponentTheme,
    elevation: Elevation,
    tone: Tone,
    padding: f32,
    radius: f32,
    bordered: bool,
    motion: Option<MotionPolicy>,
    children: Vec<AnyElement>,
}

impl Card {
    pub fn new(theme: &ComponentTheme) -> Self {
        Self {
            theme: *theme,
            elevation: Elevation::Flat,
            tone: Tone::Neutral,
            padding: 12.0,
            radius: theme.radius_md,
            bordered: true,
            motion: None,
            children: Vec::new(),
        }
    }

    pub fn elevation(mut self, elevation: Elevation) -> Self {
        self.elevation = elevation;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn padding(mut self, padding_px: f32) -> Self {
        self.padding = padding_px;
        self
    }

    pub fn radius(mut self, radius_px: f32) -> Self {
        self.radius = radius_px;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let (bg, border) = match self.tone {
            Tone::Neutral => (
                match self.elevation {
                    Elevation::Flat => self.theme.surface,
                    Elevation::Control => self.theme.elevated,
                    Elevation::Popover => self.theme.popover_bg,
                    Elevation::Modal => self.theme.modal_bg,
                },
                self.theme.border_subtle,
            ),
            tone => {
                let (tint, _, tone_border) = self.theme.tone_colors(tone);
                (tint, tone_border)
            }
        };
        let shadows = self.theme.shadow_for(self.elevation, &policy);
        let backdrop_kind = if self.theme.acrylic_blur {
            match (self.tone, self.elevation) {
                (Tone::Neutral, Elevation::Modal) => Some(AcrylicSurfaceKind::FloatingModal),
                (Tone::Neutral, Elevation::Popover) => Some(AcrylicSurfaceKind::FloatingPopover),
                _ => Some(AcrylicSurfaceKind::CardSurface),
            }
        } else {
            None
        };
        let use_backdrop_fill = matches!(
            backdrop_kind,
            Some(AcrylicSurfaceKind::FloatingModal | AcrylicSurfaceKind::FloatingPopover)
        );

        div()
            .w_full()
            .flex()
            .flex_col()
            .p(px(self.padding))
            .rounded(px(self.radius))
            .when(self.theme.acrylic_blur, |d| d.relative().overflow_hidden())
            .when(!use_backdrop_fill, |d| d.bg(bg))
            .when(self.bordered, |d| d.border_1().border_color(border))
            .when(!shadows.is_empty(), |d| d.shadow(shadows))
            .when_some(backdrop_kind, |d, kind| {
                d.child(AcrylicBackdrop::new(kind, bg, &self.theme).radius(self.radius))
            })
            .children(self.children)
    }
}

/// Interactive selectable card (ideal for OOBE theme/shell/preset pickers and settings galleries)
/// featuring smooth selection tint/border blending, optional GPU-scaled check badge pop-in, and
/// tactile hover/press feedback.
#[derive(IntoElement)]
pub struct SelectableCard {
    id: ElementId,
    selected: bool,
    disabled: bool,
    tone: Tone,
    padding: f32,
    radius: f32,
    check_icon: Option<IconSource>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    children: Vec<AnyElement>,
}

impl SelectableCard {
    pub fn new(id: impl Into<ElementId>, selected: bool, theme: &ComponentTheme) -> Self {
        Self {
            id: id.into(),
            selected,
            disabled: false,
            tone: Tone::Accent,
            padding: 12.0,
            radius: theme.radius_md,
            check_icon: None,
            theme: *theme,
            motion: None,
            on_click: None,
            children: Vec::new(),
        }
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn padding(mut self, padding_px: f32) -> Self {
        self.padding = padding_px;
        self
    }

    pub fn radius(mut self, radius_px: f32) -> Self {
        self.radius = radius_px;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Displays an animated top-right circular selection check badge when selected.
    pub fn check_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.check_icon = Some(icon.into());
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

impl ParentElement for SelectableCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SelectableCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let disabled = self.disabled;
        let selected = self.selected;
        let padding = self.padding;
        let radius = self.radius;
        let check_icon = self.check_icon;
        let on_click = self.on_click;
        let children = self.children;
        let allow_detent = !disabled && !policy.effective_reduced_motion();

        let (sel_bg, sel_fg, sel_border) = theme.tone_colors(self.tone);
        let rest_bg = theme.control_bg;
        let rest_border = theme.border_subtle;
        let hover_bg = if selected {
            sel_bg
        } else {
            theme.control_hover
        };
        let hover_border = if selected {
            sel_border
        } else {
            theme.border_overlay
        };
        let check_fg = theme.solid_tone_fg(self.tone);
        let target = if selected && !disabled { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let bg = lerp_hsla(rest_bg, sel_bg, clamped);
                let border = lerp_hsla(rest_border, sel_border, clamped);

                let mut card = root
                    .id("selectable-card-body")
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .p(px(padding))
                    .rounded(px(radius))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .when(policy.allows_animated_shadows() && clamped > 0.05, |d| {
                        d.shadow(theme.focus_halo_shadow(clamped * 0.75))
                    })
                    .children(children);

                if let Some(ic) = check_icon
                    && clamped > 0.02
                {
                    let badge_scale = lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12));
                    card = card.child(
                        div()
                            .absolute()
                            .top(px(8.0))
                            .right(px(8.0))
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded_full()
                            .bg(sel_fg.alpha(clamped))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(ic, 11.0, check_fg)
                                    .scale(badge_scale)
                                    .alpha(clamped),
                            ),
                    );
                }

                if !disabled {
                    card = card
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                        .active(move |s| {
                            if allow_detent {
                                s.relative().top(px(0.5))
                            } else {
                                s
                            }
                        })
                        .when_some(on_click, |d, handler| {
                            d.on_click(move |_, window, cx| handler(window, cx))
                        });
                }

                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .child(card)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Understated `11px` muted section header with optional leading icon and right-side caption.
#[derive(IntoElement)]
pub struct SectionHeader {
    title: SharedString,
    trailing: Option<SharedString>,
    icon: Option<IconSource>,
    theme: ComponentTheme,
}

impl SectionHeader {
    pub fn new(title: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            title: title.into(),
            trailing: None,
            icon: None,
            theme: *theme,
        }
    }

    pub fn trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

impl RenderOnce for SectionHeader {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut left = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .items_center()
            .gap(px(5.0));

        if let Some(ic) = self.icon {
            left = left.child(render_svg_icon(ic, 12.0, self.theme.text_muted));
        }

        left = left.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(self.title),
        );

        let mut row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left);

        if let Some(right_text) = self.trailing {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.theme.text_muted)
                    .child(right_text),
            );
        }
        row
    }
}

/// Crisp `1px` horizontal or vertical hairline separator.
#[derive(IntoElement)]
pub struct Divider {
    vertical: bool,
    margin: f32,
    color: Hsla,
}

impl Divider {
    pub fn horizontal(theme: &ComponentTheme) -> Self {
        Self {
            vertical: false,
            margin: 2.0,
            color: theme.border_divider,
        }
    }

    pub fn vertical(theme: &ComponentTheme) -> Self {
        Self {
            vertical: true,
            margin: 2.0,
            color: theme.border_divider,
        }
    }

    pub fn margin(mut self, margin_px: f32) -> Self {
        self.margin = margin_px;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }
}

impl RenderOnce for Divider {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        if self.vertical {
            div()
                .h_full()
                .w(px(1.0))
                .flex_shrink_0()
                .bg(self.color)
                .mx(px(self.margin))
        } else {
            div()
                .w_full()
                .h(px(1.0))
                .flex_shrink_0()
                .bg(self.color)
                .my(px(self.margin))
        }
    }
}

/// Compact semantic status / metadata pill badge.
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    tone: Tone,
    solid: bool,
    bordered: bool,
    size: ControlSize,
    icon: Option<IconSource>,
    theme: ComponentTheme,
}

impl Badge {
    pub fn new(label: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            label: label.into(),
            tone: Tone::Neutral,
            solid: false,
            bordered: false,
            size: ControlSize::Xs,
            icon: None,
            theme: *theme,
        }
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn solid(mut self, solid: bool) -> Self {
        self.solid = solid;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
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
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (bg, fg, border) = if self.solid {
            let solid_bg = match self.tone {
                Tone::Neutral => self.theme.elevated,
                Tone::Accent => self.theme.accent,
                Tone::Success => self.theme.success,
                Tone::Warning => self.theme.warning,
                Tone::Danger => self.theme.danger,
            };
            (solid_bg, self.theme.solid_tone_fg(self.tone), solid_bg)
        } else {
            self.theme.tone_colors(self.tone)
        };

        let (px_pad, py_pad, font_px, icon_px) = match self.size {
            ControlSize::Xs => (5.0, 1.5, 10.0, 10.0),
            ControlSize::Sm => (7.0, 2.5, 11.0, 12.0),
            ControlSize::Md | ControlSize::Lg => (8.0, 3.0, 11.5, 13.0),
        };

        div()
            .flex_shrink_0()
            .px(px(px_pad))
            .py(px(py_pad))
            .rounded(px(self.theme.radius_xs))
            .bg(bg)
            .flex()
            .items_center()
            .gap(px(4.0))
            .whitespace_nowrap()
            .text_size(px(font_px))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .when(self.bordered, |d| d.border_1().border_color(border))
            .when_some(self.icon, |d, ic| d.child(render_svg_icon(ic, icon_px, fg)))
            .child(self.label)
    }
}

/// Circular semantic status indicator dot with optional policy-aware pulse breathing.
#[derive(IntoElement)]
pub struct StatusDot {
    color: Hsla,
    size_px: f32,
    pulsing: bool,
    pulse_id: Option<ElementId>,
    motion: Option<MotionPolicy>,
}

impl StatusDot {
    pub fn new(color: Hsla) -> Self {
        Self {
            color,
            size_px: 7.0,
            pulsing: false,
            pulse_id: None,
            motion: None,
        }
    }

    pub fn from_tone(tone: Tone, theme: &ComponentTheme) -> Self {
        let color = match tone {
            Tone::Neutral => theme.text_muted,
            Tone::Accent => theme.accent,
            Tone::Success => theme.success,
            Tone::Warning => theme.warning,
            Tone::Danger => theme.danger,
        };
        Self::new(color)
    }

    pub fn size(mut self, size_px: f32) -> Self {
        self.size_px = size_px;
        self
    }

    /// Enables a gentle synchronized opacity pulse (disabled automatically on Low-End / Off /
    /// reduced motion for zero idle wakeups).
    pub fn pulsing(mut self, id: impl Into<ElementId>, pulsing: bool) -> Self {
        self.pulse_id = Some(id.into());
        self.pulsing = pulsing;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dot = div()
            .w(px(self.size_px))
            .h(px(self.size_px))
            .flex_shrink_0()
            .rounded_full()
            .bg(self.color);

        if !self.pulsing {
            return dot.into_any_element();
        }

        let policy = resolve_motion(self.motion, cx);
        if !policy.should_animate_control() {
            return dot.into_any_element();
        }

        let id = self
            .pulse_id
            .unwrap_or_else(|| ElementId::Name(SharedString::new_static("status-dot-pulse")));
        let cap_fps = policy.max_fps().map_or(24.0, |fps| fps.min(24.0));
        let anim = Animation::new(Duration::from_millis(1400))
            .repeat_synced()
            .with_max_fps(cap_fps);

        dot.with_animation(id, anim, |el, t| {
            let wave = f32::midpoint(1.0, (t * TAU).cos());
            el.opacity(0.42 + 0.58 * wave)
        })
        .into_any_element()
    }
}

/// Semantic callout / alert banner with optional title, icon, action button, and dismiss button.
#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    title: Option<SharedString>,
    message: SharedString,
    tone: Tone,
    icon: Option<IconSource>,
    action: Option<(SharedString, ClickHandler)>,
    dismiss: Option<(IconSource, ClickHandler)>,
    dismiss_tooltip: Option<SharedString>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

/// Alias for [`Banner`].
pub type Callout = Banner;

impl Banner {
    pub fn new(
        id: impl Into<ElementId>,
        message: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: None,
            message: message.into(),
            tone: Tone::Neutral,
            icon: None,
            action: None,
            dismiss: None,
            dismiss_tooltip: None,
            theme: *theme,
            motion: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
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

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(handler)));
        self
    }

    pub fn dismiss(
        mut self,
        close_icon: impl Into<IconSource>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.dismiss = Some((close_icon.into(), Rc::new(handler)));
        self
    }

    pub fn dismiss_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.dismiss_tooltip = Some(tooltip.into());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let (bg, fg, border) = self.theme.tone_colors(self.tone);

        let mut text_col = div().flex_1().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
        if let Some(title) = self.title {
            text_col = text_col.child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(title),
            );
        }
        text_col = text_col.child(
            div()
                .text_size(px(11.5))
                .text_color(if matches!(self.tone, Tone::Neutral) {
                    self.theme.text_muted
                } else {
                    self.theme.text
                })
                .child(self.message),
        );

        let mut row = div()
            .id(self.id.clone())
            .w_full()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(self.theme.radius_md))
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .gap(px(8.0))
            .when_some(self.icon, |d, ic| d.child(render_svg_icon(ic, 15.0, fg)))
            .child(text_col);

        if let Some((action_label, action_cb)) = self.action {
            row = row.child(
                Button::new("banner-action", action_label, &self.theme)
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .motion(policy)
                    .on_click(move |w, cx| action_cb(w, cx)),
            );
        }
        if let Some((close_icon, dismiss_cb)) = self.dismiss {
            let mut dismiss_btn = IconButton::new("banner-dismiss", close_icon, &self.theme)
                .variant(ButtonVariant::Ghost)
                .box_size(20.0)
                .icon_size(12.0)
                .motion(policy)
                .on_click(move |w, cx| dismiss_cb(w, cx));
            if let Some(tip) = self.dismiss_tooltip {
                dismiss_btn = dismiss_btn.tooltip(tip);
            }
            row = row.child(dismiss_btn);
        }

        row.motion_enter(self.id, &policy, TransitionPreset::Fade)
    }
}

/// Centered empty-state placeholder with optional icon, description, and primary CTA.
#[derive(IntoElement)]
pub struct EmptyState {
    title: SharedString,
    description: Option<SharedString>,
    icon: Option<IconSource>,
    action: Option<(SharedString, ClickHandler)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

impl EmptyState {
    pub fn new(title: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            title: title.into(),
            description: None,
            icon: None,
            action: None,
            theme: *theme,
            motion: None,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(handler)));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let mut col = div()
            .w_full()
            .py(px(24.0))
            .px(px(16.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0));

        if let Some(ic) = self.icon {
            col = col.child(
                div()
                    .w(px(40.0))
                    .h(px(40.0))
                    .rounded_full()
                    .bg(self.theme.control_bg)
                    .border_1()
                    .border_color(self.theme.border_subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(render_svg_icon(ic, 20.0, self.theme.text_muted)),
            );
        }

        col = col.child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.theme.text)
                .child(self.title),
        );

        if let Some(desc) = self.description {
            col = col.child(
                div()
                    .max_w(px(280.0))
                    .text_size(px(11.5))
                    .text_color(self.theme.text_muted)
                    .child(desc),
            );
        }

        if let Some((label, handler)) = self.action {
            col = col.child(
                div().pt(px(4.0)).child(
                    Button::new("empty-state-action", label, &self.theme)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .motion(policy)
                        .on_click(move |w, cx| handler(w, cx)),
                ),
            );
        }

        col
    }
}

/// Interactive circular color swatch pill with smooth active border/tint blend and optional
/// checkmark pop-in (for accent / theme / terminal color pickers).
#[derive(IntoElement)]
pub struct SwatchPill {
    id: ElementId,
    color: Hsla,
    label: Option<SharedString>,
    selected: bool,
    disabled: bool,
    check_icon: Option<IconSource>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
}

impl SwatchPill {
    pub fn new(
        id: impl Into<ElementId>,
        color: Hsla,
        selected: bool,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            color,
            label: None,
            selected,
            disabled: false,
            check_icon: None,
            theme: *theme,
            motion: None,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn check_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.check_icon = Some(icon.into());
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
}

impl RenderOnce for SwatchPill {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let color = self.color;
        let label = self.label;
        let selected = self.selected;
        let disabled = self.disabled;
        let check_icon = self.check_icon;
        let on_click = self.on_click;
        let allow_detent = !disabled && !policy.effective_reduced_motion();
        let target = if selected && !disabled { 1.0 } else { 0.0 };
        let ring_color: Hsla = if theme.is_light {
            rgba(0x181C2A44).into()
        } else {
            rgba(0xFFFFFF38).into()
        };
        let check_fg: Hsla = if color.l > 0.62 {
            rgba(0x0B0E14FF).into()
        } else {
            rgba(0xFFFFFFFF).into()
        };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Bouncy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let pill_bg = lerp_hsla(theme.control_bg, theme.accent_subtle, clamped);
                let pill_border = lerp_hsla(
                    theme.border_subtle,
                    theme.accent.alpha(if theme.is_light { 0.55 } else { 0.60 }),
                    clamped,
                );
                let text_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, theme.text, clamped)
                };

                let mut swatch = div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(color)
                    .border_1()
                    .border_color(ring_color)
                    .flex()
                    .items_center()
                    .justify_center();

                if let Some(ic) = check_icon
                    && clamped > 0.02
                {
                    swatch = swatch.child(
                        Icon::new(ic, 10.0, check_fg)
                            .scale(lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12)))
                            .alpha(clamped),
                    );
                }

                let mut el = root
                    .id("swatch-pill-body")
                    .flex_shrink_0()
                    .px(px(if label.is_some() { 7.0 } else { 4.0 }))
                    .py(px(4.0))
                    .rounded(px(theme.radius_sm))
                    .bg(pill_bg)
                    .border_1()
                    .border_color(pill_border)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(swatch)
                    .when_some(label, |d, text| {
                        d.child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(text_fg)
                                .child(text),
                        )
                    });

                if !disabled {
                    let hover_bg = if selected {
                        theme.accent_subtle_hover()
                    } else {
                        theme.control_hover
                    };
                    el = el
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .active(move |s| {
                            if allow_detent {
                                s.relative().top(px(0.5))
                            } else {
                                s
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

/// Smoothly damped horizontal progress bar driven by [`with_motion_value`].
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    progress: f32,
    height_px: f32,
    tone: Tone,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

impl ProgressBar {
    pub fn new(id: impl Into<ElementId>, progress: f32, theme: &ComponentTheme) -> Self {
        Self {
            id: id.into(),
            progress,
            height_px: 5.0,
            tone: Tone::Accent,
            theme: *theme,
            motion: None,
        }
    }

    pub fn height(mut self, height_px: f32) -> Self {
        self.height_px = height_px;
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let fill_color = match self.tone {
            Tone::Neutral => self.theme.text_muted,
            Tone::Accent => self.theme.accent,
            Tone::Success => self.theme.success,
            Tone::Warning => self.theme.warning,
            Tone::Danger => self.theme.danger,
        };
        let track_bg = self.theme.control_active;
        let height_px = self.height_px;
        let target = self.progress.clamp(0.0, 1.0);

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Smooth,
            MotionTokens::DEFAULT.normal,
            move |root, t| {
                let frac = t.clamp(0.0, 1.0);
                root.w_full()
                    .h(px(height_px))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(track_bg)
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded_full()
                            .bg(fill_color),
                    )
            },
        )
        .channel(MotionChannel::Control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Bounds, Context, Pixels, Render, TestAppContext, canvas, size};
    use std::cell::RefCell;

    #[derive(Clone, Default)]
    struct CardProbe {
        card: Bounds<Pixels>,
        title: Bounds<Pixels>,
        pill: Bounds<Pixels>,
    }

    struct EqualHeightCardsView {
        probes: Rc<RefCell<[CardProbe; 3]>>,
    }

    impl Render for EqualHeightCardsView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let policy = MotionPolicy::instant();
            let desc_heights = [36.0_f32, 18.0_f32, 36.0_f32];

            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(px(14.0));

            for (idx, desc_h) in desc_heights.into_iter().enumerate() {
                let p_card = Rc::clone(&self.probes);
                let p_title = Rc::clone(&self.probes);
                let p_pill = Rc::clone(&self.probes);

                let card_inner = div()
                    .w_full()
                    .flex_grow_1()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(div().h(px(40.0)).w(px(40.0)))
                    .child(
                        div()
                            .w_full()
                            .flex_grow_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(20.0))
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                p_title.borrow_mut()[idx].title = bounds;
                                            },
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            )
                            .child(div().w_full().h(px(desc_h))),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(24.0))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        p_pill.borrow_mut()[idx].pill = bounds;
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            ),
                    );

                let card = SelectableCard::new(("eq-card", idx), idx == 2, &theme)
                    .padding(16.0)
                    .radius(12.0)
                    .motion(policy)
                    .child(card_inner);

                let slot = div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .child(card)
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                p_card.borrow_mut()[idx].card = bounds;
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    );

                row = row.child(slot);
            }

            div().w_full().p(px(20.0)).child(row)
        }
    }

    #[gpui::test]
    fn selectable_cards_stretch_to_equal_heights_and_align_inner_anchors(cx: &mut TestAppContext) {
        let probes = Rc::new(RefCell::new([
            CardProbe::default(),
            CardProbe::default(),
            CardProbe::default(),
        ]));
        let probes_ref = Rc::clone(&probes);

        let window = cx.open_window(size(px(800.0), px(400.0)), move |_, _| {
            EqualHeightCardsView { probes: probes_ref }
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let captured = probes.borrow();
        let h0 = f32::from(captured[0].card.size.height);
        let h1 = f32::from(captured[1].card.size.height);
        let h2 = f32::from(captured[2].card.size.height);
        assert!(h0 > 120.0, "expected realistic card height, got {h0}");
        assert!(
            (h0 - h1).abs() < 0.5 && (h1 - h2).abs() < 0.5,
            "card heights must match: {h0}, {h1}, {h2}"
        );

        for i in 1..3 {
            assert!(
                (f32::from(captured[0].card.origin.y) - f32::from(captured[i].card.origin.y))
                    .abs()
                    < 0.5,
                "card top Y must match"
            );
            assert!(
                (f32::from(captured[0].card.bottom()) - f32::from(captured[i].card.bottom())).abs()
                    < 0.5,
                "card bottom Y must match"
            );
            assert!(
                (f32::from(captured[0].title.origin.y) - f32::from(captured[i].title.origin.y))
                    .abs()
                    < 0.5,
                "title Y must match across cards"
            );
            assert!(
                (f32::from(captured[0].pill.origin.y) - f32::from(captured[i].pill.origin.y)).abs()
                    < 0.5,
                "bottom pill Y must match across cards"
            );
        }
    }
}
