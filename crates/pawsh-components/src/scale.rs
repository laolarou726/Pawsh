//! Single source of truth for Pawsh UI scaling (`0.75..=2.0`, base `16px` root `rem`),
//! type-safe design-unit (`Rems`) <-> logical-viewport (`Pixels`) conversions, and
//! viewport clamping helpers.
//!
//! Zero coupling to `pawsh-core`, `pawsh-config`, or `pawsh-plugin-api`.

use gpui_kit::{Corners, Pixels, Point, Rems, Size, Window, px, rems};

/// Base CSS/GPUI root `rem` size in logical pixels at `100%` UI scale.
pub const BASE_UI_REM_PX: f32 = 16.0;

/// Converts a logical pixel measurement authored at `100%` UI scale into a [`Rems`] length
/// that scales automatically with `window.set_rem_size(scale.rem_size())`.
#[inline]
#[must_use]
pub const fn ui_rem(px_at_100: f32) -> Rems {
    rems(px_at_100 / BASE_UI_REM_PX)
}

/// Type-safe overall UI scale factor (`0.75..=2.0`, default `1.0`, rounded to `0.01`).
///
/// Always finite and clamped within `[Self::MIN, Self::MAX]`. Keep OS HiDPI display scaling
/// (`window.scale_factor()`) separate from [`UiScale`].
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct UiScale(f32);

impl Default for UiScale {
    #[inline]
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

impl UiScale {
    /// Minimum supported UI scale factor (`75%`).
    pub const MIN: f32 = 0.75;
    /// Maximum supported UI scale factor (`200%`).
    pub const MAX: f32 = 2.0;
    /// Default UI scale factor (`100%`).
    pub const DEFAULT: f32 = 1.0;
    /// Increment step for zoom controls and the scaling slider (`5%`).
    pub const STEP: f32 = 0.05;
    /// Base root `rem` size in logical pixels at `100%` UI scale (`16.0`).
    pub const BASE_REM_PX: f32 = BASE_UI_REM_PX;
    /// Curated one-click UI scale presets.
    pub const PRESETS: [f32; 7] = [0.85, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0];

    /// Sanitizes and clamps a raw scale factor into `[Self::MIN, Self::MAX]`, replacing
    /// non-finite or non-positive values with [`Self::DEFAULT`] and rounding to `0.01`.
    #[inline]
    #[must_use]
    pub fn new(raw: f32) -> Self {
        if !raw.is_finite() || raw <= 0.0 {
            return Self(Self::DEFAULT);
        }
        let clamped = raw.clamp(Self::MIN, Self::MAX);
        Self((clamped * 100.0).round() / 100.0)
    }

    /// Reads the active [`UiScale`] from `window.rem_size()`.
    #[inline]
    #[must_use]
    pub fn from_window(window: &Window) -> Self {
        Self::new(f32::from(window.rem_size()) / Self::BASE_REM_PX)
    }

    /// Returns the raw sanitized scale multiplier (`0.75..=2.0`).
    #[inline]
    #[must_use]
    pub const fn factor(self) -> f32 {
        self.0
    }

    /// Returns the scale expressed as an integer percentage (`75..=200`).
    #[inline]
    #[must_use]
    pub fn percent(self) -> u16 {
        let pct = (self.0 * 100.0).round().clamp(75.0, 200.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped finite percentage in 75.0..=200.0 fits cleanly in u16"
        )]
        {
            pct as u16
        }
    }

    /// Returns the GPUI root `rem_size` in logical [`Pixels`] (`16.0 * factor`).
    #[inline]
    #[must_use]
    pub fn rem_size(self) -> Pixels {
        px(Self::BASE_REM_PX * self.0)
    }

    /// Synchronizes `window.rem_size()` idempotently to [`Self::rem_size`].
    #[inline]
    pub fn apply_to_window(self, window: &mut Window) {
        let target = self.rem_size();
        if window.rem_size() != target {
            window.set_rem_size(target);
        }
    }

    /// Scales a `100%`-authored design measurement into logical viewport [`Pixels`].
    ///
    /// Use this ONLY at GPUI `Pixels`-only boundaries (`Element::paint`, `TextSystem::shape_line`,
    /// `PrepaintMotionElement`, `KitButton::rounded`, `KitTheme`); use [`ui_rem`] for normal
    /// `Styled` layout properties.
    #[inline]
    #[must_use]
    pub fn to_px(self, design_px: f32) -> Pixels {
        px(self.to_px_f32(design_px))
    }

    /// Scales a `100%`-authored design measurement into raw logical pixel `f32`.
    #[inline]
    #[must_use]
    pub fn to_px_f32(self, design_px: f32) -> f32 {
        if design_px.is_finite() {
            design_px * self.0
        } else {
            0.0
        }
    }

    /// Converts a logical viewport pixel length back into `100%`-scale design units.
    #[inline]
    #[must_use]
    pub fn to_design(self, viewport_px: f32) -> f32 {
        if viewport_px.is_finite() {
            viewport_px / self.0
        } else {
            0.0
        }
    }

    /// Scales a uniform `100%`-authored corner radius into [`Corners<Pixels>`] for quad painting.
    #[inline]
    #[must_use]
    pub fn scale_corners(self, design_radius_px: f32) -> Corners<Pixels> {
        let r = px(self.to_px_f32(design_radius_px.max(0.0)));
        Corners::all(r)
    }

    /// Scales per-corner `100%`-authored radii into [`Corners<Pixels>`] for quad painting.
    #[inline]
    #[must_use]
    pub fn scale_corner_radii(self, design_radii: Corners<f32>) -> Corners<Pixels> {
        Corners {
            top_left: px(self.to_px_f32(design_radii.top_left.max(0.0))),
            top_right: px(self.to_px_f32(design_radii.top_right.max(0.0))),
            bottom_right: px(self.to_px_f32(design_radii.bottom_right.max(0.0))),
            bottom_left: px(self.to_px_f32(design_radii.bottom_left.max(0.0))),
        }
    }
}

/// Clamped geometry for a viewport-anchored floating overlay (popover or context menu).
///
/// Coordinates (`left`, `top`) are in logical viewport [`Pixels`]; card dimensions (`width`,
/// `max_height`, `scroll_max_height`) are in GPUI [`Rems`] so layout never double-scales.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredOverlayRect {
    pub left: Pixels,
    pub top: Pixels,
    pub width: Rems,
    pub max_height: Rems,
    pub scroll_max_height: Rems,
}

impl AnchoredOverlayRect {
    /// Returns [`Self::width`] in `100%`-scale design units (for builders like `Popover::width`).
    #[inline]
    #[must_use]
    pub fn width_design(self) -> f32 {
        self.width.0 * BASE_UI_REM_PX
    }

    /// Returns [`Self::max_height`] in `100%`-scale design units (for builders like `Popover::max_height`).
    #[inline]
    #[must_use]
    pub fn max_height_design(self) -> f32 {
        self.max_height.0 * BASE_UI_REM_PX
    }

    /// Returns [`Self::scroll_max_height`] in `100%`-scale design units.
    #[inline]
    #[must_use]
    pub fn scroll_max_height_design(self) -> f32 {
        self.scroll_max_height.0 * BASE_UI_REM_PX
    }
}

/// Clamps `val` safely even when `lo > hi` (prevents `f32::clamp` panics on narrow viewports).
#[inline]
fn safe_clamp(val: f32, lo: f32, hi: f32) -> f32 {
    if lo <= hi {
        val.clamp(lo, hi)
    } else {
        val.clamp(hi, lo)
    }
}

/// Scale-aware viewport geometry helper bridging logical viewport [`Pixels`] and `100%`-authored
/// design units (`Rems`) without manual `* scale` / `/ scale` arithmetic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportScaleMetrics {
    pub viewport_px: Size<Pixels>,
    pub scale: UiScale,
}

impl ViewportScaleMetrics {
    /// Creates metrics from a logical viewport size and sanitized [`UiScale`].
    #[inline]
    #[must_use]
    pub const fn new(viewport_px: Size<Pixels>, scale: UiScale) -> Self {
        Self { viewport_px, scale }
    }

    /// Reads both `viewport_size()` and [`UiScale`] directly from `window`.
    #[inline]
    #[must_use]
    pub fn from_window(window: &Window) -> Self {
        Self::new(window.viewport_size(), UiScale::from_window(window))
    }

    /// Logical viewport width in pixels (`0.0` when non-finite/non-positive).
    #[inline]
    #[must_use]
    pub fn viewport_width_px(&self) -> f32 {
        let w = f32::from(self.viewport_px.width);
        if w.is_finite() && w > 0.0 { w } else { 0.0 }
    }

    /// Logical viewport height in pixels (`0.0` when non-finite/non-positive).
    #[inline]
    #[must_use]
    pub fn viewport_height_px(&self) -> f32 {
        let h = f32::from(self.viewport_px.height);
        if h.is_finite() && h > 0.0 { h } else { 0.0 }
    }

    /// Returns `true` when the viewport has a valid non-degenerate width (`> 1.0px`).
    #[inline]
    #[must_use]
    pub fn has_valid_width(&self) -> bool {
        self.viewport_width_px() > 1.0
    }

    /// Returns `true` when the viewport has a valid non-degenerate height (`> 1.0px`).
    #[inline]
    #[must_use]
    pub fn has_valid_height(&self) -> bool {
        self.viewport_height_px() > 1.0
    }

    /// Effective viewport width expressed in `100%`-scale design units (`0.0` if invalid).
    #[inline]
    #[must_use]
    pub fn design_width(&self) -> f32 {
        if self.has_valid_width() {
            self.scale.to_design(self.viewport_width_px())
        } else {
            0.0
        }
    }

    /// Effective viewport width in design units, returning `fallback` when viewport width is unset.
    #[inline]
    #[must_use]
    pub fn design_width_or(&self, fallback: f32) -> f32 {
        if self.has_valid_width() {
            self.design_width()
        } else {
            fallback
        }
    }

    /// Effective viewport height expressed in `100%`-scale design units (`0.0` if invalid).
    #[inline]
    #[must_use]
    pub fn design_height(&self) -> f32 {
        if self.has_valid_height() {
            self.scale.to_design(self.viewport_height_px())
        } else {
            0.0
        }
    }

    /// Effective viewport height in design units, returning `fallback` when viewport height is unset.
    #[inline]
    #[must_use]
    pub fn design_height_or(&self, fallback: f32) -> f32 {
        if self.has_valid_height() {
            self.design_height()
        } else {
            fallback
        }
    }

    /// Responsive breakpoint check in `100%`-scale design units.
    ///
    /// Returns `true` when the viewport width is unset (`<= 1px`, e.g. unit tests) or at least
    /// `min_design_w` design units wide.
    #[inline]
    #[must_use]
    pub fn is_at_least_design_width(&self, min_design_w: f32) -> bool {
        !self.has_valid_width() || self.design_width() >= min_design_w
    }

    /// Clamps a `100%`-authored width into `[min, max]` while guaranteeing fit inside
    /// `viewport_width - margin_px`, returning GPUI [`Rems`].
    #[inline]
    #[must_use]
    pub fn clamp_width_rems(&self, preferred: f32, min: f32, max: f32, margin_px: f32) -> Rems {
        let base = safe_clamp(preferred.max(0.0), min.max(0.0), max.max(0.0));
        if !self.has_valid_width() {
            return ui_rem(base);
        }
        let vw = self.viewport_width_px();
        let avail_px = (vw - margin_px.max(0.0)).max(0.0);
        let fit_design = if avail_px > 0.0 {
            self.scale.to_design(avail_px)
        } else {
            self.scale.to_design(vw)
        };
        ui_rem(base.min(fit_design))
    }

    /// Clamps a `100%`-authored height into `[min, max]` while subtracting `reserved_design_h`
    /// (scaled) and `margin_px` (unscaled) from viewport height, returning GPUI [`Rems`].
    #[inline]
    #[must_use]
    pub fn clamp_height_rems(
        &self,
        preferred: f32,
        min: f32,
        max: f32,
        reserved_design_h: f32,
        margin_px: f32,
    ) -> Rems {
        let base = safe_clamp(preferred.max(0.0), min.max(0.0), max.max(0.0));
        if !self.has_valid_height() {
            return ui_rem(base);
        }
        let vh = self.viewport_height_px();
        let reserved_px = self.scale.to_px_f32(reserved_design_h.max(0.0));
        let avail_px = (vh - reserved_px - margin_px.max(0.0)).max(0.0);
        let fit_design = if avail_px > 0.0 {
            self.scale.to_design(avail_px)
        } else {
            self.scale.to_design(vh)
        };
        ui_rem(base.min(fit_design))
    }

    /// Clamps a `100%`-authored width into logical viewport [`Pixels`], bounded below by `min_px`
    /// (never exceeding viewport width) and above by `max_design * scale` / `viewport_w - margin_px`.
    #[inline]
    #[must_use]
    pub fn clamp_width_px(
        &self,
        preferred_design: f32,
        min_px: f32,
        max_design: f32,
        margin_px: f32,
    ) -> Pixels {
        let desired_px = self
            .scale
            .to_px_f32(preferred_design.min(max_design).max(0.0));
        let floor_px = min_px.max(0.0);
        if !self.has_valid_width() {
            return px(desired_px.max(floor_px));
        }
        let vw = self.viewport_width_px();
        let safe_floor = floor_px.min(vw);
        let max_fit = (vw - margin_px.max(0.0)).max(safe_floor).min(vw);
        px(safe_clamp(desired_px, safe_floor, max_fit))
    }

    /// Clamps a `100%`-authored height into logical viewport [`Pixels`], subtracting scaled
    /// `reserved_design_h` and unscaled `margin_px`.
    #[inline]
    #[must_use]
    pub fn clamp_height_px(
        &self,
        preferred_design: f32,
        min_px: f32,
        max_design: f32,
        reserved_design_h: f32,
        margin_px: f32,
    ) -> Pixels {
        let desired_px = self
            .scale
            .to_px_f32(preferred_design.min(max_design).max(0.0));
        let floor_px = min_px.max(0.0);
        if !self.has_valid_height() {
            return px(desired_px.max(floor_px));
        }
        let vh = self.viewport_height_px();
        let reserved_px = self.scale.to_px_f32(reserved_design_h.max(0.0));
        let safe_floor = floor_px.min(vh);
        let max_fit = (vh - reserved_px - margin_px.max(0.0))
            .max(safe_floor)
            .min(vh);
        px(safe_clamp(desired_px, safe_floor, max_fit))
    }

    /// Clamps a docked drawer/sidebar width in design units to at most `max_fraction` of the
    /// viewport (with `min_design` floor), returning GPUI [`Rems`].
    #[inline]
    #[must_use]
    pub fn clamp_drawer_width_rems(
        &self,
        desired_design: f32,
        max_fraction: f32,
        min_design: f32,
    ) -> Rems {
        let desired = desired_design.max(0.0);
        if !self.has_valid_width() {
            return ui_rem(desired);
        }
        let frac = max_fraction.clamp(0.1, 1.0);
        let cap_design = (self.design_width() * frac).max(min_design.max(0.0));
        ui_rem(desired.min(cap_design))
    }

    /// Clamps an anchor-positioned popover or context menu cleanly inside the viewport while
    /// respecting scaled top/bottom chrome insets (`top_inset_design`, `bottom_inset_design`) and
    /// logical `edge_margin_px`.
    #[must_use]
    pub fn clamp_anchored_rect(
        &self,
        anchor: Point<Pixels>,
        size_design: Size<f32>,
        top_inset_design: f32,
        bottom_inset_design: f32,
        edge_margin_px: f32,
    ) -> AnchoredOverlayRect {
        let edge = edge_margin_px.max(0.0);
        let top_pad_px = self.scale.to_px_f32(top_inset_design.max(0.0)) + edge;
        let bottom_pad_px = self.scale.to_px_f32(bottom_inset_design.max(0.0)) + edge;

        let width_rems =
            self.clamp_width_rems(size_design.width, 0.0, size_design.width, edge * 2.0);
        let width_px = f32::from(width_rems.to_pixels(self.scale.rem_size()));

        let anchor_x = f32::from(anchor.x);
        let anchor_y = f32::from(anchor.y);
        let left_px = if self.has_valid_width() {
            let vw = self.viewport_width_px();
            let max_left = (vw - width_px - edge).max(edge);
            safe_clamp(anchor_x, edge, max_left)
        } else {
            anchor_x.max(edge)
        };

        let est_h_px = self.scale.to_px_f32(size_design.height.max(0.0));
        let top_px = if self.has_valid_height() {
            let vh = self.viewport_height_px();
            let max_top = (vh - est_h_px - bottom_pad_px).max(top_pad_px);
            safe_clamp(anchor_y, top_pad_px, max_top)
        } else {
            anchor_y.max(top_pad_px)
        };

        let avail_h_px = if self.has_valid_height() {
            let vh = self.viewport_height_px();
            let floor_px = self.scale.to_px_f32(120.0).min(vh);
            (vh - top_px - bottom_pad_px).max(floor_px)
        } else {
            est_h_px.max(self.scale.to_px_f32(120.0))
        };

        let max_h_design = self.scale.to_design(avail_h_px).max(0.0);
        let scroll_h_design = (max_h_design - 16.0)
            .max(80.0_f32.min(max_h_design))
            .min(max_h_design);

        AnchoredOverlayRect {
            left: px(left_px),
            top: px(top_px),
            width: width_rems,
            max_height: ui_rem(max_h_design),
            scroll_max_height: ui_rem(scroll_h_design),
        }
    }
}
