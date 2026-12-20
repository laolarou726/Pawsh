//! Decoupled SVG icon source and GPU-transformable [`Icon`] component.
//!
//! `pawsh-components` has no hardcoded application icon catalog — host apps pass any asset path
//! via [`IconSource`] (e.g., `pawsh_ui::IconName` implements `Into<IconSource>`).

use gpui::{
    App, Hsla, IntoElement, RenderOnce, SharedString, Styled, Svg, Transformation, Window, px,
    radians, size, svg,
};

/// Asset path identifying an SVG icon loaded through the host's [`gpui::AssetSource`].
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

/// Renders a crisp square vector SVG icon tinted with `color`.
#[inline]
#[must_use]
pub fn render_svg_icon(source: impl Into<IconSource>, size_px: f32, color: Hsla) -> Svg {
    let source = source.into();
    svg()
        .path(source.0)
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

/// Reusable SVG icon component supporting GPU rotation, scaling, and alpha transformations
/// with zero layout shift.
#[derive(IntoElement)]
pub struct Icon {
    source: IconSource,
    size_px: f32,
    color: Hsla,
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
        let mut el = render_svg_icon(self.source, self.size_px, self.color);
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
