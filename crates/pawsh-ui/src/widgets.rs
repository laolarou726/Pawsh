//! Backward-compatible quiet native GPUI 0.3 widget facade delegating to [`pawsh_components`].
//!
//! All new callers in Core and plugins can use [`crate::components`] directly with
//! `&theme.components`, while every legacy helper here preserves its exact signature and
//! inherits smooth [`pawsh_motion::MotionPolicy`]-aware animations automatically.

use crate::icons::IconName;
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui_kit::{
    AnyElement, App, BoxShadow, Div, IntoElement, ParentElement, SharedString, Styled, Window, div,
};
use pawsh_components::{
    Button, ButtonVariant, Chip, ControlSize, Divider, GradientSlider, IconButton, SectionHeader,
    SegmentedOption, Slider, ToggleRow,
};
use pawsh_core::RgbColor;

pub use pawsh_components::{SliderPickHandler, WhenExt};

/// Subtle elevation shadow for docked slide-over panels and floating popovers.
pub fn overlay_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    pawsh_components::overlay_shadow(&theme.components)
}

/// Crisp soft shadow under floating slider thumbs and toggle knobs.
pub fn thumb_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    pawsh_components::thumb_shadow(&theme.components)
}

/// Quiet 1px horizontal section separator.
pub fn section_divider(theme: &ResolvedTheme) -> Div {
    div().w_full().child(Divider::horizontal(&theme.components))
}

/// Understated `11px` muted section label with optional right-side caption.
pub fn section_header(
    title: impl Into<SharedString>,
    trailing: Option<SharedString>,
    theme: &ResolvedTheme,
) -> Div {
    let mut header = SectionHeader::new(title, &theme.components);
    if let Some(right_text) = trailing {
        header = header.trailing(right_text);
    }
    div().w_full().child(header)
}

/// Quiet selectable pill chip with smooth active state transitions.
pub fn quiet_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    Chip::new(id, label, &theme.components)
        .active(active)
        .disabled(disabled)
        .on_click(on_click)
}

/// Quiet icon+label inline action button for secondary/primary actions.
pub fn icon_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    Button::new(id, label, &theme.components)
        .icon(icon)
        .size(ControlSize::Sm)
        .variant(if primary {
            ButtonVariant::Subtle
        } else {
            ButtonVariant::Secondary
        })
        .on_click(on_click)
}

/// Compact square SVG icon button with tactile hover & press feedback.
pub fn quiet_icon_button(
    id: impl Into<SharedString>,
    icon: IconName,
    icon_size: f32,
    box_size: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    IconButton::new(id, icon, &theme.components)
        .icon_size(icon_size)
        .box_size(box_size)
        .disabled(disabled)
        .on_click(on_click)
}

/// Sleek continuous `6px` rounded bar slider with floating `14px` circular thumb.
pub fn continuous_fill_slider(
    id_prefix: &'static str,
    normalized: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    on_pick: SliderPickHandler,
) -> AnyElement {
    Slider::new(id_prefix, normalized, &theme.components, on_pick)
        .disabled(disabled)
        .into_any_element()
}

/// Sleek continuous `6px` rounded gradient spectrum slider (for RGB & HSL color channels).
pub fn continuous_gradient_slider(
    id_prefix: &'static str,
    normalized: f32,
    thumb_color: RgbColor,
    sample_stop: impl Fn(f32) -> RgbColor,
    theme: &ResolvedTheme,
    on_pick: SliderPickHandler,
) -> AnyElement {
    GradientSlider::from_sampler(
        id_prefix,
        normalized,
        rgb_to_hsla(thumb_color, 1.0),
        |t| rgb_to_hsla(sample_stop(t), 1.0),
        &theme.components,
        on_pick,
    )
    .into_any_element()
}

/// Borderless native preference toggle switch row with animated spring switch.
pub fn toggle_row(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    enabled: bool,
    theme: &ResolvedTheme,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    ToggleRow::new(id, title, enabled, &theme.components)
        .subtitle(subtitle)
        .on_toggle(on_toggle)
}

/// Compact segmented control option inside a recessed track.
pub fn segmented_option(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    active: bool,
    theme: &ResolvedTheme,
    on_select: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id: SharedString = id.into();
    let mut opt = SegmentedOption::new(id, label, active, &theme.components).on_select(on_select);
    if let Some(ic) = icon {
        opt = opt.icon(ic);
    }
    opt
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, px, size};
    use pawsh_components::{
        SLIDER_THUMB_HIT_SLOP_PX, normalized_slider_position, slider_hit_bounds,
    };

    #[test]
    fn slider_math_and_theme_shadows_delegate_cleanly() {
        let bounds = Bounds::new(point(px(100.0), px(20.0)), size(px(200.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(200.0), bounds), 0.5);
        let hit = slider_hit_bounds(bounds);
        assert_eq!(hit.origin.x, px(100.0 - SLIDER_THUMB_HIT_SLOP_PX));

        let theme = ResolvedTheme::core_default();
        assert_eq!(overlay_shadow(&theme).len(), 2);
        assert_eq!(thumb_shadow(&theme).len(), 1);
    }
}
