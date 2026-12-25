//! Decoupled SVG icon source and GPU-transformable [`Icon`] component.
//!
//! `pawsh-components` has no hardcoded application icon catalog — host apps pass any asset path
//! via [`IconSource`] (e.g., `pawsh_ui::IconName` implements `Into<IconSource>`).

use crate::tokens::ui_rem;
use gpui_kit::{
    App, Hsla, InteractiveElement, IntoElement, RenderOnce, SharedString, Styled, Svg,
    Transformation, Window, radians, size, svg,
};

/// Asset path identifying an SVG icon loaded through the host's [`gpui_kit::AssetSource`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IconSource(SharedString);

impl IconSource {
    /// Creates an [`IconSource`] from a GPUI asset path (e.g. `"icons/check.svg"`).
    #[inline]
    #[must_use]
    pub fn new(path: impl Into<SharedString>) -> Self {
        Self(path.into())
    }

    /// Returns the underlying asset path as `&str`.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }

    /// Returns a cloned [`SharedString`] path.
    #[inline]
    #[must_use]
    pub fn as_shared(&self) -> SharedString {
        self.0.clone()
    }
}

impl From<&'static str> for IconSource {
    #[inline]
    fn from(value: &'static str) -> Self {
        Self(SharedString::new_static(value))
    }
}

impl From<String> for IconSource {
    #[inline]
    fn from(value: String) -> Self {
        Self(SharedString::from(value))
    }
}

impl From<SharedString> for IconSource {
    #[inline]
    fn from(value: SharedString) -> Self {
        Self(value)
    }
}

/// Renders a crisp square vector SVG icon explicitly tinted with `color`.
///
/// Backed by `gpui_kit::component::Icon` while ensuring `text_color` is set directly on the
/// element so GPUI 0.3's `Svg::paint` always paints the glyph.
#[inline]
#[must_use]
pub fn render_svg_icon(source: impl Into<IconSource>, size_px: f32, color: Hsla) -> Svg {
    let source = source.into();
    svg()
        .path(source.0)
        .w(ui_rem(size_px))
        .h(ui_rem(size_px))
        .flex_shrink_0()
        .text_color(color)
}

/// Converts an [`IconSource`] into a `gpui-component` [`gpui_kit::component::Icon`] tinted with
/// `color` and sized to `size_px`.
#[inline]
#[must_use]
pub fn kit_icon(
    source: impl Into<IconSource>,
    size_px: f32,
    color: Hsla,
) -> gpui_kit::component::Icon {
    let source = source.into();
    gpui_kit::component::Icon::empty()
        .path(source.0)
        .size(ui_rem(size_px))
        .text_color(color)
}

/// Renders a crisp square vector SVG icon explicitly tinted with `color` that shifts to
/// `hover_color` when its parent GPUI `group` is hovered.
#[inline]
#[must_use]
pub fn render_svg_icon_hoverable(
    source: impl Into<IconSource>,
    size_px: f32,
    color: Hsla,
    group: impl Into<SharedString>,
    hover_color: Hsla,
) -> Svg {
    render_svg_icon(source, size_px, color).group_hover(group, move |s| s.text_color(hover_color))
}

/// Reusable SVG icon component supporting GPU rotation, scaling, alpha transformations, and
/// group-hover color shifts with zero layout shift.
#[derive(IntoElement)]
pub struct Icon {
    source: IconSource,
    size_px: f32,
    color: Hsla,
    hover_color: Option<(SharedString, Hsla)>,
    rotation_rad: f32,
    scale: f32,
    alpha: f32,
}

impl Icon {
    /// Creates an icon sized to `size_px × size_px` tinted with `color`.
    #[must_use]
    pub fn new(source: impl Into<IconSource>, size_px: f32, color: Hsla) -> Self {
        Self {
            source: source.into(),
            size_px,
            color,
            hover_color: None,
            rotation_rad: 0.0,
            scale: 1.0,
            alpha: 1.0,
        }
    }

    /// Overrides the rendered square size in logical pixels.
    #[inline]
    pub fn size(mut self, size_px: f32) -> Self {
        self.size_px = size_px;
        self
    }

    /// Overrides the icon tint color.
    #[inline]
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    /// Shifts the icon tint to `color` when the named GPUI parent `group` is hovered.
    #[inline]
    pub fn hover_color(mut self, group: impl Into<SharedString>, color: Hsla) -> Self {
        self.hover_color = Some((group.into(), color));
        self
    }

    /// Applies a GPU rotation in degrees (clockwise).
    #[inline]
    pub fn rotate_deg(mut self, degrees: f32) -> Self {
        self.rotation_rad = degrees.to_radians();
        self
    }

    /// Applies a GPU rotation in radians.
    #[inline]
    pub fn rotate_rad(mut self, rad: f32) -> Self {
        self.rotation_rad = rad;
        self
    }

    /// Applies a uniform GPU scale factor (e.g. `0.6..=1.0` for checkmark pop-in).
    #[inline]
    pub fn scale(mut self, factor: f32) -> Self {
        self.scale = factor.max(0.01);
        self
    }

    /// Multiplies the icon's painted alpha in `0.0..=1.0`.
    #[inline]
    pub fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha.clamp(0.0, 1.0);
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut el = match self.hover_color {
            Some((group, hover_fg)) => {
                render_svg_icon_hoverable(self.source, self.size_px, self.color, group, hover_fg)
            }
            None => render_svg_icon(self.source, self.size_px, self.color),
        };
        let has_rot = self.rotation_rad.abs() > 1e-4;
        let has_scale = (self.scale - 1.0).abs() > 1e-4;
        let has_alpha = (self.alpha - 1.0).abs() > 1e-4;

        if has_rot || has_scale || has_alpha {
            let mut transform = Transformation::default();
            if has_scale {
                transform = transform.with_scaling(size(self.scale, self.scale));
            }
            if has_rot {
                transform = transform.with_rotation(radians(self.rotation_rad));
            }
            if has_alpha {
                transform = transform.with_alpha(self.alpha);
            }
            el = el.with_transformation(transform);
        }
        el
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::rgba;

    #[test]
    fn rendered_svgs_always_set_explicit_text_color_for_gpui_paint() {
        let fg: Hsla = rgba(0xE6EDF3FF).into();
        let hover_fg: Hsla = rgba(0xFFFFFFFF).into();

        let mut plain = render_svg_icon("icons/check.svg", 14.0, fg);
        assert_eq!(plain.style().text.color, Some(fg));

        let mut hoverable =
            render_svg_icon_hoverable("icons/check.svg", 14.0, fg, "btn-1", hover_fg);
        assert_eq!(hoverable.style().text.color, Some(fg));
    }
}
