//! Surface containers, selectable cards, badges, status dots, callout banners, color swatches,
//! empty states, dividers, section headers, and smooth progress bars.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, apply_group_row_inset_focus_ring,
    focus_ring_inset_overlay_for_group_row, is_activation_key,
};
use crate::acrylic::{AcrylicBackdrop, AcrylicSurfaceKind, BackdropQualityTier};
use crate::button::{Button, ButtonVariant, IconButton};
use crate::density::DensityMetrics;
use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::overlay::TooltipView;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, Elevation, Tone, WhenExt, contrast_fg_for,
    element_group_name, hover_motion_is_animated, hsla_relative_luminance, resolve_motion, ui_rem,
};
use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::separator::Separator;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, AppContext, Div, ElementId, FocusHandle, FontWeight,
    Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px, relative, rgba,
    transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionPreset, MotionTokens, SpringPreset,
    TransitionPreset, lerp_f32, lerp_hsla, with_hover_motion, with_motion_value,
};
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::Duration;

/// Equal-column horizontal row that automatically stretches every child to identical height
/// and width (`flex_row().items_stretch()` + per-slot `flex_1().min_w_0().flex().flex_row().items_stretch()`).
///
/// Prevents uneven card heights when sibling cards wrap to different line counts.
#[derive(IntoElement)]
pub struct CardRow {
    gap: f32,
    children: Vec<AnyElement>,
}

impl CardRow {
    /// Creates an equal-height horizontal card row with `8px` default column spacing.
    #[must_use]
    pub fn new() -> Self {
        Self {
            gap: 8.0,
            children: Vec::new(),
        }
    }

    /// Sets the horizontal gap between columns in logical pixels.
    pub fn gap(mut self, gap_px: f32) -> Self {
        self.gap = gap_px;
        self
    }
}

impl Default for CardRow {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for CardRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for CardRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .items_stretch()
            .gap(ui_rem(self.gap));

        for child in self.children {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .child(child),
            );
        }
        row
    }
}

/// Styled surface container with semantic tone tinting, optional specular rim, and elevation shadow.
#[derive(IntoElement)]
pub struct Card {
    theme: ComponentTheme,
    elevation: Elevation,
    tone: Tone,
    padding: Option<f32>,
    gap: Option<f32>,
    radius: f32,
    bordered: bool,
    fill_height: bool,
    motion: Option<MotionPolicy>,
    children: Vec<AnyElement>,
}

impl Card {
    pub fn new(theme: &ComponentTheme) -> Self {
        Self {
            theme: *theme,
            elevation: Elevation::Flat,
            tone: Tone::Neutral,
            padding: None,
            gap: None,
            radius: theme.radius_md,
            bordered: true,
            fill_height: false,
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
        self.padding = Some(padding_px);
        self
    }

    /// Sets vertical spacing between direct children inside the card column.
    pub fn gap(mut self, gap_px: f32) -> Self {
        self.gap = Some(gap_px);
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

    /// Stretches the card to fill `100%` of its parent container height (ideal inside `items_stretch()` rows).
    pub fn fill_height(mut self, fill: bool) -> Self {
        self.fill_height = fill;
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
                    Elevation::Flat => {
                        if self.theme.acrylic_blur {
                            self.theme.control_bg
                        } else {
                            self.theme.surface
                        }
                    }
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
        let shadows = self.theme.elevation_shadow(self.elevation, &policy);
        let quality_tier = BackdropQualityTier::from_policy(&policy, self.theme.high_contrast);
        let backdrop_kind = if self.theme.acrylic_blur {
            match (self.tone, self.elevation) {
                (Tone::Neutral, Elevation::Modal) => Some(AcrylicSurfaceKind::FloatingModal),
                (Tone::Neutral, Elevation::Popover) => Some(AcrylicSurfaceKind::FloatingPopover),
                // Inline cards rely on crisp 1px borders instead of mounting per-card SDF shadow elements.
                _ => None,
            }
        } else {
            None
        };
        let use_backdrop_fill = backdrop_kind.is_some();

        let m = self.theme.metrics;
        let effective_padding = self
            .padding
            .map_or(m.card_pad, |p| m.scale_custom_pad(p, 4.0));
        let effective_gap = self.gap.map(|g| m.scale_custom_gap(g, 3.0));

        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .when(self.fill_height, Styled::h_full)
            .flex()
            .flex_col()
            .when_some(effective_gap, |d, g| d.gap(ui_rem(g)))
            .p(ui_rem(effective_padding))
            .rounded(ui_rem(self.radius))
            .when(use_backdrop_fill, |d| d.relative().overflow_hidden())
            .when(!use_backdrop_fill, |d| d.bg(bg))
            .when(self.bordered, |d| d.border_1().border_color(border))
            .when(!shadows.is_empty(), |d| d.shadow(shadows))
            .when_some(backdrop_kind, |d, kind| {
                d.child(
                    AcrylicBackdrop::new(kind, bg, &self.theme)
                        .quality_tier(quality_tier)
                        .radius(self.radius),
                )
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
    padding: Option<f32>,
    radius: f32,
    min_height: Option<f32>,
    fill_height: bool,
    compact_check: bool,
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
            padding: None,
            radius: theme.radius_md,
            min_height: None,
            fill_height: false,
            compact_check: false,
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
        self.padding = Some(padding_px);
        self
    }

    pub fn radius(mut self, radius_px: f32) -> Self {
        self.radius = radius_px;
        self
    }

    /// Sets a minimum logical height for consistent card rhythm across rows.
    pub fn min_height(mut self, height_px: f32) -> Self {
        self.min_height = Some(height_px);
        self
    }

    /// Stretches the card to fill `100%` of its parent slot height (ideal when wrapped in a plain
    /// `div().flex_1().min_w_0()` inside an `items_stretch()` row).
    pub fn fill_height(mut self, fill: bool) -> Self {
        self.fill_height = fill;
        self
    }

    /// Uses a compact `16×16px` top-right selection check badge (instead of `18×18px`).
    pub fn compact_check(mut self, compact: bool) -> Self {
        self.compact_check = compact;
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
        let tone = self.tone;
        let m = theme.metrics;
        let padding = self
            .padding
            .map_or(m.card_pad, |p| m.scale_custom_pad(p, 4.0));
        let radius = self.radius;
        let min_height = self.min_height;
        let fill_height = self.fill_height;
        let compact_check = self.compact_check;
        let check_icon = self.check_icon;
        let on_click = self.on_click;
        let children = self.children;
        let allow_detent = !disabled && !policy.effective_reduced_motion();

        let (sel_bg, sel_fg, sel_border) = theme.tone_colors(tone);
        let rest_bg = theme.control_bg;
        let rest_border = theme.border_subtle;
        let sel_hover_bg = sel_fg.alpha(if theme.is_light { 0.16 } else { 0.21 });
        let sel_hover_border = sel_fg.alpha(if theme.high_contrast {
            1.0
        } else if theme.is_light {
            0.60
        } else {
            0.64
        });
        let check_fg = theme.solid_tone_fg(tone);
        let check_m = if compact_check {
            DensityMetrics::COMPACT
        } else {
            m
        };
        let check_box_px = check_m.card_check_box;
        let check_icon_px = check_m.card_check_icon;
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
                let base_bg = lerp_hsla(rest_bg, sel_bg, clamped);
                let base_border = lerp_hsla(rest_border, sel_border, clamped);
                let hover_bg_target = lerp_hsla(theme.control_hover, sel_hover_bg, clamped);
                let hover_border_target =
                    lerp_hsla(theme.border_overlay, sel_hover_border, clamped);

                let card = with_hover_motion(
                    "selectable-card-hover",
                    !disabled,
                    &policy,
                    move |hover_t| {
                        let bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                        let border = lerp_hsla(base_border, hover_border_target, hover_t);

                        let mut card = root
                            .id("selectable-card-body")
                            .relative()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .when(fill_height, Styled::h_full)
                            .when_some(min_height, |d, h| d.min_h(ui_rem(h)))
                            .flex()
                            .flex_col()
                            .p(ui_rem(padding))
                            .rounded(ui_rem(radius))
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .when(disabled, |d| d.opacity(0.55))
                            .when(policy.allows_animated_shadows() && clamped > 0.05, |d| {
                                d.shadow(theme.focus_halo_shadow_color(
                                    theme.tone_color(tone),
                                    clamped * 0.55,
                                ))
                            })
                            .children(children);

                        if let Some(ic) = check_icon
                            && clamped > 0.02
                        {
                            let badge_scale = lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12));
                            card = card.child(
                                div()
                                    .absolute()
                                    .top(ui_rem(8.0))
                                    .right(ui_rem(8.0))
                                    .w(ui_rem(check_box_px))
                                    .h(ui_rem(check_box_px))
                                    .rounded_full()
                                    .bg(sel_fg.alpha(clamped))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(ic, check_icon_px, check_fg)
                                            .scale(badge_scale)
                                            .alpha(clamped),
                                    ),
                            );
                        }

                        if !disabled {
                            card = card
                                .cursor_pointer()
                                .active(move |s| {
                                    if allow_detent {
                                        s.relative().top(ui_rem(0.5))
                                    } else {
                                        s
                                    }
                                })
                                .when_some(on_click, |d, handler| {
                                    d.on_click(move |_, window, cx| handler(window, cx))
                                });
                        }
                        card
                    },
                );

                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .when(fill_height, Styled::h_full)
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .child(card)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Positional slot of a flush child row inside a rounded bordered container such as
/// [`SettingsGroup`].
///
/// GPUI 0.3's `overflow_hidden()` clips only to a rectangular `ContentMask`, so any flush child
/// row painting a background fill (resting, hovered, active, or selected) or inset focus ring
/// must apply concentric corner radii on outer-facing edges while keeping divider-adjacent corners
/// square (`0px`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroupRowPosition {
    /// Single row filling the entire group (all 4 corners rounded).
    #[default]
    Only,
    /// First row of a multi-row group (top-left and top-right corners rounded).
    First,
    /// Interior row between horizontal dividers (all 4 corners square).
    Middle,
    /// Last row of a multi-row group (bottom-left and bottom-right corners rounded).
    Last,
}

impl GroupRowPosition {
    /// Resolves the positional slot for `index` within a group of `len` rows.
    #[inline]
    #[must_use]
    pub const fn from_index(index: usize, len: usize) -> Self {
        if len <= 1 {
            Self::Only
        } else if index == 0 {
            Self::First
        } else if index >= len - 1 {
            Self::Last
        } else {
            Self::Middle
        }
    }

    /// Computes the exact concentric inner corner radius for a flush child inside a container with
    /// `ui_rem(outer_radius_px)` outer corner radius and `px(border_px)` border width.
    #[inline]
    #[must_use]
    pub fn inner_radius(outer_radius_px: f32, rem_size: Pixels, border_px: f32) -> Pixels {
        (ui_rem(outer_radius_px).to_pixels(rem_size) - px(border_px)).max(px(0.0))
    }

    /// Computes the exact concentric inner corner radius for a given `ui_scale` multiplier when a
    /// [`Window`] reference is not directly in scope.
    #[inline]
    #[must_use]
    pub fn inner_radius_for_scale(outer_radius_px: f32, ui_scale: f32, border_px: f32) -> Pixels {
        px((outer_radius_px * ui_scale - border_px).max(0.0))
    }

    /// Applies concentric corner radii matching this row's slot onto `el`, guaranteeing square
    /// (`0px`) corners on edges adjacent to horizontal group dividers.
    #[inline]
    #[must_use]
    pub fn apply_corners<E: Styled>(self, el: E, inner_r: Pixels) -> E {
        match self {
            Self::Only => el.rounded(inner_r),
            Self::First => el.rounded_none().rounded_t(inner_r),
            Self::Middle => el.rounded_none(),
            Self::Last => el.rounded_none().rounded_b(inner_r),
        }
    }

    /// Builds a border-only flush inset WCAG 2.1 focus ring overlay whose corners match this row's
    /// slot and concentric `inner_r`.
    #[inline]
    #[must_use]
    pub fn inset_focus_ring_overlay(
        self,
        inner_r: Pixels,
        theme: &ComponentTheme,
        surface_bg: Hsla,
    ) -> Div {
        focus_ring_inset_overlay_for_group_row(self, inner_r, theme, surface_bg)
    }
}

/// Clean grouped settings container (`radius_md`, unified flat/frosted card surface, `1px`
/// `border_subtle` outline, and automatic `1px` inset `border_divider` hairlines between child rows).
#[derive(IntoElement)]
pub struct SettingsGroup {
    theme: ComponentTheme,
    padding_x: f32,
    motion: Option<MotionPolicy>,
    children: Vec<AnyElement>,
}

impl SettingsGroup {
    /// Creates an empty grouped settings card styled from `theme`.
    #[must_use]
    pub fn new(theme: &ComponentTheme) -> Self {
        Self {
            theme: *theme,
            padding_x: 0.0,
            motion: None,
            children: Vec::new(),
        }
    }

    /// Sets horizontal inner padding (defaults to `0.0` for row-managed padding such as
    /// [`SettingRow`] and [`crate::ToggleRow`]).
    pub fn padding_x(mut self, padding_px: f32) -> Self {
        self.padding_x = padding_px.max(0.0);
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl ParentElement for SettingsGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for SettingsGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let _policy = resolve_motion(self.motion, cx);
        let bg = if self.theme.acrylic_blur {
            self.theme.control_bg
        } else {
            self.theme.surface
        };
        let divider_inset = if self.padding_x > 0.0 {
            0.0
        } else {
            self.theme.metrics.row_pad_x
        };
        let child_count = self.children.len();

        let mut container = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .when(self.padding_x > 0.0, |d| d.px(ui_rem(self.padding_x)))
            .rounded(ui_rem(self.theme.radius_md))
            .bg(bg)
            .border_1()
            .border_color(self.theme.border_subtle)
            .overflow_hidden()
            .flex()
            .flex_col();

        for (idx, child) in self.children.into_iter().enumerate() {
            container = container.child(child);
            if idx + 1 < child_count {
                container = container.child(
                    div().w_full().px(ui_rem(divider_inset)).child(
                        Separator::horizontal()
                            .color(self.theme.border_divider)
                            .flex_shrink_0(),
                    ),
                );
            }
        }

        container
    }
}

/// Canonical macOS System Settings-style grouped navigation row for [`SettingsGroup`].
///
/// Renders a clickable topic row with optional tinted icon badge, title, optional description,
/// optional trailing status [`Badge`], and animated right chevron, automatically matching its
/// hover/active fill and inset focus ring corners to [`GroupRowPosition`] so corners never bleed
/// past [`SettingsGroup`]'s rounded border.
#[derive(IntoElement)]
pub struct SettingsNavRow {
    id: ElementId,
    theme: ComponentTheme,
    position: GroupRowPosition,
    icon: Option<IconSource>,
    icon_tint: Option<Hsla>,
    title: SharedString,
    description: Option<SharedString>,
    badge: Option<(SharedString, Tone)>,
    chevron_icon: Option<IconSource>,
    disabled: bool,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl SettingsNavRow {
    /// Creates a new [`SettingsNavRow`] with `id`, `title`, and `theme`.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            theme: *theme,
            position: GroupRowPosition::Only,
            icon: None,
            icon_tint: None,
            title: title.into(),
            description: None,
            badge: None,
            chevron_icon: Some(IconSource::from("icons/chevron-right.svg")),
            disabled: false,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Button),
            focus_handle: None,
        }
    }

    /// Sets this row's positional slot inside a [`SettingsGroup`] (`Only`/`First`/`Middle`/`Last`).
    pub fn position(mut self, position: GroupRowPosition) -> Self {
        self.position = position;
        self
    }

    /// Sets the leading icon from any [`IconSource`] (including `pawsh_ui::IconName` or an SVG path).
    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Sets the leading icon directly from an SVG asset path.
    pub fn icon_path(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Some(IconSource::new(path));
        self
    }

    /// Overrides the leading icon badge tint color (defaults to `theme.accent`).
    pub fn icon_tint(mut self, color: Hsla) -> Self {
        self.icon_tint = Some(color);
        self
    }

    /// Sets an optional secondary description line below the title (ignored when empty).
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        let s: SharedString = description.into();
        if !s.is_empty() {
            self.description = Some(s);
        }
        self
    }

    /// Attaches a trailing compact status [`Badge`] before the chevron.
    pub fn badge(mut self, text: impl Into<SharedString>, tone: Tone) -> Self {
        self.badge = Some((text.into(), tone));
        self
    }

    /// Overrides the trailing disclosure chevron icon (defaults to `"icons/chevron-right.svg"`).
    pub fn chevron_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.chevron_icon = Some(icon.into());
        self
    }

    /// Controls whether the trailing disclosure chevron is rendered (defaults to `true`).
    pub fn show_chevron(mut self, show: bool) -> Self {
        if show {
            if self.chevron_icon.is_none() {
                self.chevron_icon = Some(IconSource::from("icons/chevron-right.svg"));
            }
        } else {
            self.chevron_icon = None;
        }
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

impl FocusableControl for SettingsNavRow {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.title.clone());
        }
        if props.description.is_none() {
            props.description.clone_from(&self.description);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Button);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for SettingsNavRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let animated_hover = hover_motion_is_animated(&policy);
        let theme = self.theme;
        let position = self.position;
        let disabled = self.disabled;
        let focus_handle = self.focus_handle;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let inner_r = GroupRowPosition::inner_radius(theme.radius_md, window.rem_size(), 1.0);
        let m = theme.metrics;
        let (icon_box_sz, row_py) = if theme.compact {
            (26.0, 8.0)
        } else {
            (30.0, 11.0)
        };
        let row_px = m.row_pad_x + 2.0;

        let hover_bg = theme.control_hover;
        let active_bg = theme.control_active;
        let text_fg = if disabled {
            theme.disabled_text()
        } else {
            theme.text
        };
        let muted_fg = if disabled {
            theme.disabled_text()
        } else {
            theme.text_muted
        };
        let chevron_base = if disabled {
            theme.disabled_text()
        } else {
            theme.text_muted.alpha(0.55)
        };
        let chevron_hover = if disabled { chevron_base } else { theme.accent };
        let radius_sm = theme.radius_sm;

        let a11y_label = self.a11y.label.unwrap_or_else(|| {
            if let Some(ref desc) = self.description {
                SharedString::from(format!("{} — {}", self.title.as_ref(), desc.as_ref()))
            } else {
                self.title.clone()
            }
        });

        let row_id = self.id;
        let hover_id = element_group_name("settings-nav-row-hover", &row_id);
        let row_group = element_group_name("settings-nav-row-grp", &row_id);
        let icon = self.icon;
        let icon_tint = self.icon_tint;
        let title = self.title;
        let description = self.description;
        let badge = self.badge;
        let chevron_icon = self.chevron_icon;
        let on_click = self.on_click;

        with_hover_motion(hover_id, !disabled, &policy, move |hover_t| {
            let chevron_group = row_group.clone();
            let mut el = position.apply_corners(
                div()
                    .id(row_id)
                    .when(!disabled && !animated_hover, |d| d.group(row_group))
                    .role(Role::Button)
                    .aria_label(a11y_label)
                    .relative()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(row_px))
                    .py(ui_rem(row_py))
                    .bg(lerp_hsla(
                        transparent_black(),
                        hover_bg,
                        if disabled { 0.0 } else { hover_t },
                    ))
                    .flex()
                    .items_center()
                    .gap(ui_rem(12.0)),
                inner_r,
            );

            if show_focus_ring {
                el = apply_group_row_inset_focus_ring(
                    el,
                    true,
                    position,
                    inner_r,
                    &theme,
                    theme.surface,
                );
            }

            if disabled {
                el = el.cursor_default();
            } else {
                let key_click = on_click.clone();
                el = el
                    .cursor_pointer()
                    .when(!animated_hover, |d| d.hover(move |s| s.bg(hover_bg)))
                    .active(move |s| s.bg(active_bg))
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
                    .when_some(on_click, |d, handler| {
                        d.on_click(move |_, window, cx| handler(window, cx))
                    });
            }

            if let Some(icon_src) = icon {
                let icon_fg = if disabled {
                    theme.disabled_text()
                } else {
                    icon_tint.unwrap_or(theme.accent)
                };
                let icon_bg = if disabled {
                    theme.pill_bg
                } else if let Some(tint) = icon_tint {
                    tint.alpha(if theme.is_light { 0.13 } else { 0.15 })
                } else {
                    theme.accent_subtle
                };
                let icon_border = if disabled {
                    theme.border_subtle
                } else {
                    icon_fg.alpha(if theme.high_contrast {
                        0.85
                    } else if theme.is_light {
                        0.22
                    } else {
                        0.28
                    })
                };
                el = el.child(
                    div()
                        .w(ui_rem(icon_box_sz))
                        .h(ui_rem(icon_box_sz))
                        .flex_shrink_0()
                        .rounded(ui_rem(radius_sm + 1.0))
                        .bg(icon_bg)
                        .border_1()
                        .border_color(icon_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon_src, 15.0, icon_fg)),
                );
            }

            let mut text_col = div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(title),
                );

            if let Some(desc) = description {
                text_col = text_col.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(muted_fg)
                        .child(desc),
                );
            }

            el = el.child(text_col);

            if let Some((badge_text, badge_tone)) = badge {
                el = el.child(
                    div().flex_shrink_0().child(
                        Badge::new(badge_text, &theme)
                            .tone(badge_tone)
                            .size(ControlSize::Xs),
                    ),
                );
            }

            if let Some(chevron_src) = chevron_icon {
                let chevron_color = lerp_hsla(
                    chevron_base,
                    chevron_hover,
                    if disabled { 0.0 } else { hover_t },
                );
                let mut chevron = Icon::new(chevron_src, 14.0, chevron_color);
                if !disabled && !animated_hover {
                    chevron = chevron.hover_color(chevron_group, chevron_hover);
                }
                el = el.child(div().flex_shrink_0().child(chevron));
            }

            el.a11y_disabled(disabled)
        })
    }
}

/// Canonical preference row preventing horizontal squishing permanently.
///
/// Supports both horizontal (`title + subtitle` left, compact `control` right with
/// `flex_shrink_0()`) and stacked (`title + subtitle` above, full-width `control` below)
/// layouts, optional badge, disabled muting, and left-indented vertical rail cues for dependent
/// child settings.
#[derive(IntoElement)]
pub struct SettingRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    badge: Option<SharedString>,
    disabled: bool,
    indent: bool,
    stacked: bool,
    control: Option<AnyElement>,
    footer: Option<AnyElement>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

impl SettingRow {
    /// Creates a new horizontal [`SettingRow`] with `title`.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            badge: None,
            disabled: false,
            indent: false,
            stacked: false,
            control: None,
            footer: None,
            theme: *theme,
            motion: None,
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

    /// Indents the row with a subtle `2px` vertical rail cue for dependent child settings.
    pub fn indent(mut self, indent: bool) -> Self {
        self.indent = indent;
        self
    }

    /// Places the label/subtitle above a full-width control slot instead of side-by-side.
    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// Places a full-width secondary element (such as preset chips) directly beneath the main
    /// row inside the same [`SettingRow`], sharing its padding, vertical spacing, and indent rail
    /// without inserting an extra [`SettingsGroup`] divider.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let _policy = resolve_motion(self.motion, cx);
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
        let (badge_bg, badge_fg) = if self.disabled {
            (self.theme.pill_bg, self.theme.disabled_text())
        } else {
            (self.theme.accent_subtle, self.theme.accent)
        };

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
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .when(!self.stacked, Styled::flex_1)
            .when(self.stacked, Styled::w_full)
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

        let m = self.theme.metrics;
        let rail = self.indent.then(|| {
            div()
                .absolute()
                .left(ui_rem(m.row_pad_x))
                .top(ui_rem(8.0))
                .bottom(ui_rem(8.0))
                .w(ui_rem(2.0))
                .rounded_full()
                .bg(self.theme.border_divider)
        });

        if self.stacked {
            div()
                .id(self.id)
                .relative()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(m.row_pad_x))
                .when(self.indent, |d| d.pl(ui_rem(m.row_indent_pl)))
                .py(ui_rem(m.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(m.row_gap_stacked))
                .when_some(rail, ParentElement::child)
                .child(text_col)
                .when_some(self.control, |d, ctrl| {
                    d.child(div().w_full().min_w(ui_rem(0.0)).child(ctrl))
                })
                .when_some(self.footer, |d, footer| {
                    d.child(div().w_full().min_w(ui_rem(0.0)).child(footer))
                })
        } else if let Some(footer) = self.footer {
            let header_row = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(m.row_gap_h))
                .child(text_col)
                .when_some(self.control, |d, ctrl| {
                    d.child(div().flex_shrink_0().flex().items_center().child(ctrl))
                });

            div()
                .id(self.id)
                .relative()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(m.row_pad_x))
                .when(self.indent, |d| d.pl(ui_rem(m.row_indent_pl)))
                .py(ui_rem(m.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(m.row_gap_stacked))
                .when_some(rail, ParentElement::child)
                .child(header_row)
                .child(div().w_full().min_w(ui_rem(0.0)).child(footer))
        } else {
            div()
                .id(self.id)
                .relative()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(m.row_pad_x))
                .when(self.indent, |d| d.pl(ui_rem(m.row_indent_pl)))
                .py(ui_rem(m.row_pad_y))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(m.row_gap_h))
                .when_some(rail, ParentElement::child)
                .child(text_col)
                .when_some(self.control, |d, ctrl| {
                    d.child(div().flex_shrink_0().flex().items_center().child(ctrl))
                })
        }
    }
}

/// Understated `11px` muted section header with optional leading icon, inline badge next to
/// the title, and right-side caption or trailing action element.
#[derive(IntoElement)]
pub struct SectionHeader {
    title: SharedString,
    trailing: Option<SharedString>,
    badge: Option<AnyElement>,
    trailing_element: Option<AnyElement>,
    icon: Option<IconSource>,
    theme: ComponentTheme,
}

impl SectionHeader {
    pub fn new(title: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            title: title.into(),
            trailing: None,
            badge: None,
            trailing_element: None,
            icon: None,
            theme: *theme,
        }
    }

    pub fn trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    /// Places an inline badge/pill immediately next to the section title on the left side.
    pub fn badge(mut self, badge: impl IntoElement) -> Self {
        self.badge = Some(badge.into_any_element());
        self
    }

    /// Places an arbitrary right-aligned action control (e.g. Reset button) in the trailing slot.
    pub fn trailing_element(mut self, element: impl IntoElement) -> Self {
        self.trailing_element = Some(element.into_any_element());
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
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .gap(ui_rem(6.0));

        if let Some(ic) = self.icon {
            left = left.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(render_svg_icon(ic, 12.0, self.theme.text_muted)),
            );
        }

        left = left.child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(self.title),
        );

        if let Some(badge) = self.badge {
            left = left.child(div().flex_shrink_0().child(badge));
        }

        let mut row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .pt(ui_rem(self.theme.metrics.section_header_pt))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(left);

        if self.trailing.is_some() || self.trailing_element.is_some() {
            let mut right = div().flex_shrink_0().flex().items_center().gap(ui_rem(6.0));
            if let Some(right_text) = self.trailing {
                right = right.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(self.theme.text_muted)
                        .child(right_text),
                );
            }
            if let Some(el) = self.trailing_element {
                right = right.child(div().flex_shrink_0().child(el));
            }
            row = row.child(right);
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        if self.vertical {
            Separator::vertical()
                .color(self.color)
                .flex_shrink_0()
                .mx(ui_rem(self.margin))
        } else {
            Separator::horizontal()
                .color(self.color)
                .flex_shrink_0()
                .my(ui_rem(self.margin))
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
    monospace: bool,
    max_width: Option<f32>,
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
            monospace: false,
            max_width: None,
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

    /// Renders badge text in a monospace font (ideal for hex colors, ports, paths, and metrics).
    pub fn monospace(mut self, monospace: bool) -> Self {
        self.monospace = monospace;
        self
    }

    /// Constrains the badge width and cleanly ellipsizes overflowing text instead of hard-clipping.
    pub fn max_width(mut self, width_px: f32) -> Self {
        self.max_width = Some(width_px);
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
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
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

        let kit_size = match self.size {
            ControlSize::Xs => gpui_kit::component::Size::XSmall,
            ControlSize::Sm => gpui_kit::component::Size::Small,
            ControlSize::Md => gpui_kit::component::Size::Medium,
            ControlSize::Lg => gpui_kit::component::Size::Large,
        };
        let (px_pad, py_pad, min_h, font_px, icon_px) = match self.size {
            ControlSize::Xs => (5.0, 1.0, 16.0, 9.5, 10.0),
            ControlSize::Sm => (6.5, 1.5, 19.0, 10.5, 11.5),
            ControlSize::Md | ControlSize::Lg => (8.0, 1.5, 22.0, 11.5, 13.0),
        };
        let has_max_w = self.max_width.is_some();
        let mono_family = if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(target_os = "windows") {
            "Consolas"
        } else {
            "monospace"
        };

        let bordered = self.bordered || self.theme.high_contrast;
        gpui_kit::component::tag::Tag::custom(bg, fg, if bordered { border } else { bg })
            .with_size(kit_size)
            .flex_shrink_0()
            .min_h(ui_rem(min_h))
            .px(ui_rem(px_pad))
            .py(ui_rem(py_pad))
            .rounded(ui_rem(self.theme.radius_xs))
            .when(!bordered, Styled::border_0)
            .flex()
            .items_center()
            .gap(ui_rem(3.5))
            .text_size(ui_rem(font_px))
            .line_height(relative(1.1))
            .font_weight(FontWeight::SEMIBOLD)
            .when(self.monospace, |d| d.font_family(mono_family))
            .when_some(self.max_width, |d, w| d.max_w(ui_rem(w)).overflow_hidden())
            .when_some(self.icon, |d, ic| d.child(render_svg_icon(ic, icon_px, fg)))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .whitespace_nowrap()
                    .when(has_max_w, Styled::truncate)
                    .text_size(ui_rem(font_px))
                    .line_height(relative(1.1))
                    .child(self.label),
            )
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
            .w(ui_rem(self.size_px))
            .h(ui_rem(self.size_px))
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
        let preset_cap = match policy.preset {
            MotionPreset::Ultra => 24.0_f32,
            MotionPreset::Balanced => 12.0_f32,
            MotionPreset::LowEnd | MotionPreset::Minimal | MotionPreset::Off => {
                return dot.into_any_element();
            }
        };
        let cap_fps = policy
            .max_fps()
            .map_or(preset_cap, |fps| fps.min(preset_cap));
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
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        crate::kit_theme::sync_kit_motion(policy, cx);
        let (bg, fg, border) = self.theme.tone_colors(self.tone);

        let mut text_col = div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(2.0));
        if let Some(title) = self.title {
            text_col = text_col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(title),
            );
        }
        text_col = text_col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.5))
                .text_color(if matches!(self.tone, Tone::Neutral) {
                    self.theme.text_muted
                } else {
                    self.theme.text
                })
                .child(self.message),
        );

        let mut row = div()
            .id(self.id.clone())
            .role(Role::Alert)
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(10.0))
            .py(ui_rem(8.0))
            .rounded(ui_rem(self.theme.radius_md))
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .gap(ui_rem(8.0))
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
                .size(ControlSize::Xs)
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
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let mut header = EmptyHeader::new().gap(ui_rem(4.0)).title(
            EmptyTitle::new()
                .text_size(ui_rem(12.5))
                .line_height(relative(1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.theme.text)
                .child(self.title),
        );
        if let Some(ic) = self.icon {
            header = header.media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .mb(ui_rem(4.0))
                    .bg(self.theme.control_bg)
                    .border_1()
                    .border_color(self.theme.border_subtle)
                    .child(render_svg_icon(ic, 18.0, self.theme.text_muted)),
            );
        }
        if let Some(desc) = self.description {
            header = header.description(
                EmptyDescription::new()
                    .max_w(ui_rem(280.0))
                    .text_size(ui_rem(11.5))
                    .line_height(relative(1.45))
                    .text_color(self.theme.text_muted)
                    .child(desc),
            );
        }
        let mut empty = Empty::new()
            .w_full()
            .min_w(ui_rem(0.0))
            .gap(ui_rem(10.0))
            .py(ui_rem(20.0))
            .px(ui_rem(16.0))
            .header(header);
        if let Some((label, handler)) = self.action {
            empty = empty.content(
                EmptyContent::new().child(
                    Button::new("empty-state-action", label, &self.theme)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .motion(policy)
                        .on_click(move |w, cx| handler(w, cx)),
                ),
            );
        }
        empty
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
    size: ControlSize,
    full_width: bool,
    max_width: Option<f32>,
    tooltip: Option<SharedString>,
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
            size: ControlSize::Sm,
            full_width: false,
            max_width: None,
            tooltip: None,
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

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    pub fn max_width(mut self, width_px: f32) -> Self {
        self.max_width = Some(width_px);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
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
        let size = self.size;
        let full_width = self.full_width;
        let max_width = self.max_width;
        let tooltip = self.tooltip;
        let check_icon = self.check_icon;
        let on_click = self.on_click;
        let motion_override = self.motion;
        let allow_detent = !disabled && !policy.effective_reduced_motion();
        let target = if selected && !disabled { 1.0 } else { 0.0 };
        // Luminance-aware swatch hairline so light swatches on light themes and dark swatches on
        // dark themes always remain crisp and bounded.
        let lum = hsla_relative_luminance(color);
        let ring_color: Hsla = if lum > 0.45 {
            rgba(0x181C2A48).into()
        } else {
            rgba(0xFFFFFF44).into()
        };
        let check_fg = contrast_fg_for(color);
        let ctrl = theme.metrics.control(size);
        let height_px = ctrl.height;
        let radius_px = ctrl.radius;
        let (base_dot_px, check_px, px_with_label, px_no_label, font_px) = match size {
            ControlSize::Xs => (13.0_f32, 8.5, 6.0, 4.0, 10.5),
            ControlSize::Sm => (16.0_f32, 10.0, 7.0, 4.0, 11.5),
            ControlSize::Md => (18.0_f32, 11.0, 8.0, 5.0, 12.0),
            ControlSize::Lg => (20.0_f32, 12.0, 10.0, 6.0, 12.5),
        };
        let dot_px = base_dot_px.min((height_px - 8.0).max(11.0));

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Bouncy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let base_bg = lerp_hsla(theme.control_bg, theme.accent_subtle, clamped);
                let base_border = lerp_hsla(
                    theme.border_subtle,
                    theme.accent.alpha(if theme.is_light { 0.55 } else { 0.60 }),
                    clamped,
                );
                let hover_bg_target =
                    lerp_hsla(theme.control_hover, theme.accent_subtle_hover(), clamped);
                let hover_border_target = lerp_hsla(
                    theme.border_overlay,
                    theme.accent.alpha(if theme.is_light { 0.65 } else { 0.70 }),
                    clamped,
                );
                let text_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, theme.text, clamped)
                };

                let el =
                    with_hover_motion("swatch-pill-hover", !disabled, &policy, move |hover_t| {
                        let pill_bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                        let pill_border = lerp_hsla(base_border, hover_border_target, hover_t);

                        let mut swatch = div()
                            .w(ui_rem(dot_px))
                            .h(ui_rem(dot_px))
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
                                Icon::new(ic, check_px, check_fg)
                                    .scale(lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12)))
                                    .alpha(clamped),
                            );
                        }

                        let mut el = root
                            .id("swatch-pill-body")
                            .h(ui_rem(height_px))
                            .when(full_width, |d| {
                                d.w_full().min_w(ui_rem(0.0)).justify_center()
                            })
                            .when(!full_width, Styled::flex_shrink_0)
                            .when_some(max_width, |d, w| d.max_w(ui_rem(w)).overflow_hidden())
                            .px(ui_rem(if label.is_some() {
                                px_with_label
                            } else {
                                px_no_label
                            }))
                            .rounded(ui_rem(radius_px))
                            .bg(pill_bg)
                            .border_1()
                            .border_color(pill_border)
                            .when(disabled, |d| d.opacity(0.55))
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(swatch)
                            .when_some(label, |d, text| {
                                d.child(
                                    div()
                                        .min_w(ui_rem(0.0))
                                        .whitespace_nowrap()
                                        .when(full_width || max_width.is_some(), Styled::truncate)
                                        .text_size(ui_rem(font_px))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(text_fg)
                                        .child(text),
                                )
                            });

                        if let Some(tip) = tooltip {
                            el = el.tooltip(move |_window, cx| {
                                let p = resolve_motion(motion_override, cx);
                                cx.new(|_| TooltipView::new(tip.clone(), None, &theme, p))
                                    .into()
                            });
                        }

                        if !disabled {
                            el = el
                                .cursor_pointer()
                                .active(move |s| {
                                    if allow_detent {
                                        s.relative().top(ui_rem(0.5))
                                    } else {
                                        s
                                    }
                                })
                                .when_some(on_click, |d, handler| {
                                    d.on_click(move |_, window, cx| handler(window, cx))
                                });
                        }
                        el
                    });

                if full_width {
                    div().w_full().min_w(ui_rem(0.0)).child(el)
                } else {
                    div().flex_shrink_0().child(el)
                }
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Smoothly damped horizontal progress bar optionally driven by [`with_motion_value`].
///
/// Call `.animated(false)` on high-frequency live meters (such as system telemetry bars) to render
/// a static fill with zero spring registration and zero `request_animation_frame` wakeups.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    progress: f32,
    height_px: f32,
    tone: Tone,
    animated: bool,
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
            animated: true,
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

    /// Enables or disables spring/tween fill animation (default `true`).
    ///
    /// When `false`, skips `with_motion_value` completely and paints the target fill directly
    /// with zero animation-frame wakeups.
    pub fn animated(mut self, enabled: bool) -> Self {
        self.animated = enabled;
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

        let build_bar = move |frac: f32| {
            let clamped = frac.clamp(0.0, 1.0);
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .h(ui_rem(height_px))
                .rounded_full()
                .bg(track_bg)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(clamped))
                        .rounded_full()
                        .bg(fill_color),
                )
        };

        if !self.animated || !policy.should_animate_control() {
            return build_bar(target).into_any_element();
        }

        with_motion_value(
            self.id,
            div().w_full().min_w(ui_rem(0.0)),
            target,
            &policy,
            SpringPreset::Smooth,
            MotionTokens::DEFAULT.normal,
            move |root, t| root.child(build_bar(t)),
        )
        .channel(MotionChannel::Control)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, Context, Pixels, Render, TestAppContext, canvas, px, size};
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
                .gap(ui_rem(14.0));

            for (idx, desc_h) in desc_heights.into_iter().enumerate() {
                let p_card = Rc::clone(&self.probes);
                let p_title = Rc::clone(&self.probes);
                let p_pill = Rc::clone(&self.probes);

                let card_inner = div()
                    .w_full()
                    .flex_grow_1()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(14.0))
                    .child(div().h(ui_rem(40.0)).w(ui_rem(40.0)))
                    .child(
                        div()
                            .w_full()
                            .flex_grow_1()
                            .flex()
                            .flex_col()
                            .gap(ui_rem(4.0))
                            .child(
                                div().relative().w_full().h(ui_rem(20.0)).child(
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
                            .child(div().w_full().h(ui_rem(desc_h))),
                    )
                    .child(
                        div().relative().w_full().h(ui_rem(24.0)).child(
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
                    .min_w(ui_rem(0.0))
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

            div().w_full().p(ui_rem(20.0)).child(row)
        }
    }

    #[gpui_kit::test]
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
                (f32::from(captured[0].card.origin.y) - f32::from(captured[i].card.origin.y)).abs()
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

    #[gpui_kit::test]
    fn card_row_and_fill_height_stretch_actual_card_bodies_to_equal_height(
        cx: &mut TestAppContext,
    ) {
        // Probes are placed INSIDE the card bodies themselves (not on outer slot wrappers)
        // so this directly verifies the Motion screenshot bug stays permanently fixed.
        struct BodyProbeView {
            card_row_selectable: Rc<RefCell<[Bounds<Pixels>; 3]>>,
            block_slot_fill: Rc<RefCell<[Bounds<Pixels>; 3]>>,
            card_row_plain: Rc<RefCell<[Bounds<Pixels>; 2]>>,
        }

        impl Render for BodyProbeView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ComponentTheme::dark_default();
                let policy = MotionPolicy::instant();
                let heights = [48.0_f32, 18.0_f32, 48.0_f32];

                // 1. CardRow + SelectableCard (no fill_height needed — CardRow stretches automatically)
                let mut row1 = CardRow::new().gap(8.0);
                for (idx, h) in heights.into_iter().enumerate() {
                    let probe = Rc::clone(&self.card_row_selectable);
                    row1 = row1.child(
                        SelectableCard::new(("cr-sel", idx), idx == 1, &theme)
                            .padding(10.0)
                            .motion(policy)
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .flex_1()
                                    .child(div().h(ui_rem(h)).w_full())
                                    .child(
                                        canvas(
                                            move |bounds, _, _| probe.borrow_mut()[idx] = bounds,
                                            |_, (), _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            ),
                    );
                }

                // 2. Plain block div().flex_1().min_w_0() + SelectableCard::fill_height(true)
                let mut row2 = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .gap(ui_rem(8.0));
                for (idx, h) in heights.into_iter().enumerate() {
                    let probe = Rc::clone(&self.block_slot_fill);
                    row2 = row2.child(
                        div().flex_1().min_w(ui_rem(0.0)).child(
                            SelectableCard::new(("blk-sel", idx), idx == 1, &theme)
                                .padding(10.0)
                                .fill_height(true)
                                .motion(policy)
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .flex_1()
                                        .child(div().h(ui_rem(h)).w_full())
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    probe.borrow_mut()[idx] = bounds;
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

                // 3. CardRow + plain Card (2-line vs 3-line KPI cards)
                let mut row3 = CardRow::new().gap(8.0);
                for (idx, h) in [24.0_f32, 54.0_f32].into_iter().enumerate() {
                    let probe = Rc::clone(&self.card_row_plain);
                    row3 = row3.child(
                        Card::new(&theme).padding(10.0).motion(policy).child(
                            div()
                                .relative()
                                .w_full()
                                .flex_1()
                                .child(div().h(ui_rem(h)).w_full())
                                .child(
                                    canvas(
                                        move |bounds, _, _| probe.borrow_mut()[idx] = bounds,
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        ),
                    );
                }

                div()
                    .w_full()
                    .p(ui_rem(16.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(12.0))
                    .child(row1)
                    .child(row2)
                    .child(row3)
            }
        }

        let p1 = Rc::new(RefCell::new([Bounds::default(); 3]));
        let p2 = Rc::new(RefCell::new([Bounds::default(); 3]));
        let p3 = Rc::new(RefCell::new([Bounds::default(); 2]));
        let window = cx.open_window(size(px(720.0), px(420.0)), {
            let (p1, p2, p3) = (Rc::clone(&p1), Rc::clone(&p2), Rc::clone(&p3));
            move |_, _| BodyProbeView {
                card_row_selectable: p1,
                block_slot_fill: p2,
                card_row_plain: p3,
            }
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let b1 = p1.borrow();
        let b2 = p2.borrow();
        let b3 = p3.borrow();

        for (label, b) in [
            ("CardRow+SelectableCard", &b1[..]),
            ("BlockSlot+fill_height", &b2[..]),
        ] {
            let h0 = f32::from(b[0].size.height);
            let h1 = f32::from(b[1].size.height);
            let h2 = f32::from(b[2].size.height);
            assert!(
                h0 >= 47.5,
                "{label}: expected >= 48px inner height, got {h0}"
            );
            assert!(
                (h0 - h1).abs() < 0.5 && (h1 - h2).abs() < 0.5,
                "{label}: middle 1-line card body must stretch to match 2-line siblings: {h0}, {h1}, {h2}"
            );
        }

        let kh0 = f32::from(b3[0].size.height);
        let kh1 = f32::from(b3[1].size.height);
        assert!(kh1 >= 53.5, "CardRow+Card: expected >= 54px, got {kh1}");
        assert!(
            (kh0 - kh1).abs() < 0.5,
            "CardRow+Card: shorter KPI card body must stretch to match taller sibling: {kh0} vs {kh1}"
        );
    }

    #[gpui_kit::test]
    fn progress_bar_animated_false_schedules_zero_animation_frames_even_on_ultra(
        cx: &mut TestAppContext,
    ) {
        struct ProgressProbeView {
            progress: f32,
            animated: bool,
            policy: MotionPolicy,
        }

        impl Render for ProgressProbeView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ComponentTheme::dark_default();
                div().w(px(120.0)).h(px(20.0)).child(
                    ProgressBar::new("probe-bar", self.progress, &theme)
                        .animated(self.animated)
                        .motion(self.policy),
                )
            }
        }

        // 1. animated(false) under Ultra: updating progress schedules ZERO RAF callbacks!
        let static_win = cx.open_window(size(px(160.0), px(40.0)), |_, _| ProgressProbeView {
            progress: 0.2,
            animated: false,
            policy: MotionPolicy::ultra(),
        });
        cx.run_until_parked();
        static_win
            .update(cx, |view, _, cx| {
                view.progress = 0.85;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let static_rafs = static_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            static_rafs, 0,
            "ProgressBar::animated(false) must schedule 0 RAF frames on value update"
        );

        // 2. Default animated(true) under Ultra: updating progress DOES animate via spring.
        let anim_win = cx.open_window(size(px(160.0), px(40.0)), |_, _| ProgressProbeView {
            progress: 0.2,
            animated: true,
            policy: MotionPolicy::ultra(),
        });
        cx.run_until_parked();
        anim_win
            .update(cx, |view, _, cx| {
                view.progress = 0.85;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
        let anim_rafs = anim_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(
            anim_rafs > 0,
            "default animated ProgressBar should schedule spring frames under Ultra"
        );
    }

    #[gpui_kit::test]
    fn status_dot_pulsing_is_static_on_low_end_and_off(cx: &mut TestAppContext) {
        struct DotProbeView {
            policy: MotionPolicy,
        }

        impl Render for DotProbeView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = ComponentTheme::dark_default();
                div().w(px(32.0)).h(px(32.0)).child(
                    StatusDot::from_tone(Tone::Success, &theme)
                        .pulsing("probe-dot", true)
                        .motion(self.policy),
                )
            }
        }

        for policy in [
            MotionPolicy::low_end(),
            MotionPolicy::minimal(),
            MotionPolicy::instant(),
        ] {
            let win = cx.open_window(size(px(64.0), px(64.0)), move |_, _| DotProbeView {
                policy,
            });
            cx.run_until_parked();
            let rafs = win
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            assert_eq!(
                rafs, 0,
                "StatusDot::pulsing must schedule 0 frames under {:?}",
                policy.preset
            );
        }
    }
}
