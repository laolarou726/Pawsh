//! Pure easing functions, cubic-bezier solver, and scalar/color interpolation helpers.

use gpui_kit::{Hsla, Pixels, Rgba};
use serde::{Deserialize, Serialize};

/// Identity linear easing clamped to `0.0..=1.0`.
#[inline]
pub fn linear(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

/// Cubic ease-in (`t^3`) — brisk acceleration for exiting overlays and outgoing pages.
#[inline]
pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Cubic ease-out (`1 - (1 - t)^3`) — crisp deceleration for drawers, tabs, and panels.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// Quartic ease-out (`1 - (1 - t)^4`) — snappy control and toggle deceleration.
#[inline]
pub fn ease_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let inv2 = inv * inv;
    1.0 - inv2 * inv2
}

/// Quintic ease-out (`1 - (1 - t)^5`) — ultra-responsive modal and popover entry.
#[inline]
pub fn ease_out_quint(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let inv2 = inv * inv;
    1.0 - inv2 * inv2 * inv
}

/// Exponential ease-out (`1 - 2^(-10 t)`) with exact endpoints `0.0` and `1.0`.
#[inline]
pub fn ease_out_expo(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        0.0
    } else if t >= 1.0 {
        1.0
    } else {
        1.0 - (-10.0 * t).exp2()
    }
}

/// Symmetric cubic S-curve for bidirectional state transitions.
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let p = -2.0 * t + 2.0;
        1.0 - (p * p * p) / 2.0
    }
}

/// Symmetric quartic S-curve with deeper ease-in/out shoulders.
#[inline]
pub fn ease_in_out_quart(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        8.0 * t * t * t * t
    } else {
        let p = -2.0 * t + 2.0;
        let p2 = p * p;
        1.0 - (p2 * p2) / 2.0
    }
}

/// Subtle ease-out back curve (~3% peak overshoot) that settles cleanly at `1.0`.
#[inline]
pub fn ease_out_back_subtle(t: f32) -> f32 {
    const C1: f32 = 0.65;
    const C3: f32 = C1 + 1.0;
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let u = t - 1.0;
    1.0 + C3 * u * u * u + C1 * u * u
}

/// Evaluates a CSS-compatible cubic-bezier timing curve `(x1, y1, x2, y2)` at `t in 0.0..=1.0`.
///
/// Uses Newton-Raphson iteration with bisection fallback for monotonic precision and exact
/// endpoints `0.0 -> 0.0`, `1.0 -> 1.0`.
#[inline]
pub fn cubic_bezier_eval(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let x1 = x1.clamp(0.0, 1.0);
    let x2 = x2.clamp(0.0, 1.0);

    // Cubic polynomial coefficients for B(u) = ((a*u + b)*u + c)*u
    let ax = 3.0 * x1 - 3.0 * x2 + 1.0;
    let bx = 3.0 * x2 - 6.0 * x1;
    let cx = 3.0 * x1;

    let sample_x = |u: f32| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f32| (3.0 * ax * u + 2.0 * bx) * u + cx;

    // Solve sample_x(u) = x via Newton-Raphson, falling back to bisection if needed.
    let mut u = x;
    let mut solved = false;
    for _ in 0..8 {
        let err = sample_x(u) - x;
        if err.abs() < 1e-6 {
            solved = true;
            break;
        }
        let dx = sample_dx(u);
        if dx.abs() < 1e-6 {
            break;
        }
        u = (u - err / dx).clamp(0.0, 1.0);
    }

    if !solved {
        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        u = x;
        for _ in 0..20 {
            let cur = sample_x(u);
            if (cur - x).abs() < 1e-6 {
                break;
            }
            if cur < x {
                lo = u;
            } else {
                hi = u;
            }
            u = f32::midpoint(lo, hi);
        }
    }

    let ay = 3.0 * y1 - 3.0 * y2 + 1.0;
    let by = 3.0 * y2 - 6.0 * y1;
    let cy = 3.0 * y1;
    ((ay * u + by) * u + cy) * u
}

/// Returns a `Copy` closure evaluating a CSS-compatible cubic-bezier timing curve `(x1, y1, x2, y2)`.
#[inline]
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + Copy + 'static {
    move |t| cubic_bezier_eval(x1, y1, x2, y2, t)
}

/// Serializable, `Copy` easing curve descriptor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EasingCurve {
    Linear,
    EaseInCubic,
    #[default]
    EaseOutCubic,
    EaseOutQuart,
    EaseOutQuint,
    EaseOutExpo,
    EaseInOutCubic,
    EaseInOutQuart,
    EaseOutBackSubtle,
    CubicBezier(f32, f32, f32, f32),
}

impl EasingCurve {
    /// Expressive decelerating page-transition bezier (`cubic-bezier(0.16, 1, 0.3, 1)`).
    pub const STANDARD_DECELERATE: Self = Self::CubicBezier(0.16, 1.0, 0.3, 1.0);

    /// Standard UI ease-out (`cubic-bezier(0.2, 0.8, 0.2, 1)`).
    pub const STANDARD_EASE: Self = Self::CubicBezier(0.2, 0.8, 0.2, 1.0);

    /// Evaluates this easing curve at normalized progress `t in 0.0..=1.0`.
    #[inline]
    pub fn evaluate(self, t: f32) -> f32 {
        match self {
            Self::Linear => linear(t),
            Self::EaseInCubic => ease_in_cubic(t),
            Self::EaseOutCubic => ease_out_cubic(t),
            Self::EaseOutQuart => ease_out_quart(t),
            Self::EaseOutQuint => ease_out_quint(t),
            Self::EaseOutExpo => ease_out_expo(t),
            Self::EaseInOutCubic => ease_in_out_cubic(t),
            Self::EaseInOutQuart => ease_in_out_quart(t),
            Self::EaseOutBackSubtle => ease_out_back_subtle(t),
            Self::CubicBezier(x1, y1, x2, y2) => cubic_bezier_eval(x1, y1, x2, y2, t),
        }
    }

    /// Converts this curve into a `'static` closure compatible with `gpui_kit::Animation::with_easing`.
    #[inline]
    pub fn as_fn(self) -> impl Fn(f32) -> f32 + Copy + 'static {
        move |t| self.evaluate(t)
    }
}

/// Linearly interpolates between `from` and `to` (unclamped so overshoot curves work naturally).
#[inline]
pub fn lerp_f32(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Linearly interpolates between `from` and `to` with `t` clamped to `0.0..=1.0`.
#[inline]
pub fn lerp_f32_clamped(from: f32, to: f32, t: f32) -> f32 {
    lerp_f32(from, to, t.clamp(0.0, 1.0))
}

/// Linearly interpolates between two GPUI [`Pixels`] values.
#[inline]
pub fn lerp_px(from: Pixels, to: Pixels, t: f32) -> Pixels {
    from + (to - from) * t
}

/// Smoothly interpolates between two GPUI [`Hsla`] colors in premultiplied sRGB space.
///
/// Interpolating in Cartesian premultiplied sRGB (instead of polar HSL hue/saturation) avoids
/// rainbow hue sweeps when blending slightly tinted neutrals (such as cool slate `text_muted`
/// or `text`) toward warm accents, and prevents dark-halo fringing when fading from transparent
/// colors such as `transparent_black()`.
#[inline]
pub fn lerp_hsla(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t.is_nan() || t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }

    let a_rgb = from.to_rgb();
    let b_rgb = to.to_rgb();
    let a_alpha = a_rgb.a.clamp(0.0, 1.0);
    let b_alpha = b_rgb.a.clamp(0.0, 1.0);

    let a = lerp_f32(a_alpha, b_alpha, t).clamp(0.0, 1.0);
    if a <= 1e-6 {
        return Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 0.0,
        };
    }

    let inv_a = 1.0 / a;
    let r = (lerp_f32(a_rgb.r * a_alpha, b_rgb.r * b_alpha, t) * inv_a).clamp(0.0, 1.0);
    let g = (lerp_f32(a_rgb.g * a_alpha, b_rgb.g * b_alpha, t) * inv_a).clamp(0.0, 1.0);
    let b = (lerp_f32(a_rgb.b * a_alpha, b_rgb.b * b_alpha, t) * inv_a).clamp(0.0, 1.0);

    Rgba { r, g, b, a }.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn all_easing_curves_hit_exact_endpoints_and_stay_finite() {
        let curves = [
            EasingCurve::Linear,
            EasingCurve::EaseInCubic,
            EasingCurve::EaseOutCubic,
            EasingCurve::EaseOutQuart,
            EasingCurve::EaseOutQuint,
            EasingCurve::EaseOutExpo,
            EasingCurve::EaseInOutCubic,
            EasingCurve::EaseInOutQuart,
            EasingCurve::EaseOutBackSubtle,
            EasingCurve::STANDARD_DECELERATE,
            EasingCurve::STANDARD_EASE,
        ];

        for curve in curves {
            assert!(
                curve.evaluate(0.0).abs() < 1e-5,
                "{curve:?} at 0.0 = {}",
                curve.evaluate(0.0)
            );
            assert!(
                (curve.evaluate(1.0) - 1.0).abs() < 1e-5,
                "{curve:?} at 1.0 = {}",
                curve.evaluate(1.0)
            );
            let mid = curve.evaluate(0.5);
            assert!(mid.is_finite(), "{curve:?} at 0.5 not finite");
        }

        // Subtle back curve gently overshoots near 0.7..0.85 and lands cleanly at 1.0.
        let peak = (0..=100)
            .map(|i| ease_out_back_subtle(i as f32 / 100.0))
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.01 && peak < 1.06, "unexpected peak {peak}");
    }

    #[test]
    fn cubic_bezier_matches_linear_and_decelerate_profiles() {
        let lin = cubic_bezier(0.0, 0.0, 1.0, 1.0);
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            assert!((lin(t) - t).abs() < 1e-4);
        }

        let decel = cubic_bezier(0.16, 1.0, 0.3, 1.0);
        assert!(decel(0.25) > 0.60);
        assert!(decel(0.5) > 0.85);
        assert!((decel(1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn lerp_helpers_interpolate_f32_pixels_and_hsla() {
        assert!((lerp_f32(10.0, 30.0, 0.25) - 15.0).abs() < 1e-5);
        assert_eq!(lerp_px(px(4.0), px(20.0), 0.5), px(12.0));

        // Direct crossfade across the red 0/1 hue seam does not wrap through green/blue.
        let from = Hsla {
            h: 0.95,
            s: 0.8,
            l: 0.5,
            a: 1.0,
        };
        let to = Hsla {
            h: 0.05,
            s: 0.8,
            l: 0.5,
            a: 1.0,
        };
        let mid = lerp_hsla(from, to, 0.5);
        assert!(mid.h < 1e-4 || (1.0 - mid.h) < 1e-4);
        assert!((mid.a - 1.0).abs() < 1e-4);

        // Exact endpoints and NaN clamping.
        assert_eq!(lerp_hsla(from, to, 0.0), from);
        assert_eq!(lerp_hsla(from, to, -0.5), from);
        assert_eq!(lerp_hsla(from, to, f32::NAN), from);
        assert_eq!(lerp_hsla(from, to, 1.0), to);
        assert_eq!(lerp_hsla(from, to, 1.5), to);

        // Achromatic gray -> blue preserves blue hue without rainbow sweep.
        let gray = Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.5,
            a: 1.0,
        };
        let blue = Hsla {
            h: 0.6,
            s: 0.9,
            l: 0.5,
            a: 1.0,
        };
        let blend = lerp_hsla(gray, blue, 0.5);
        assert!((blend.h - 0.6).abs() < 1e-5);
        assert!((blend.s - 0.45).abs() < 1e-5);
    }

    #[test]
    fn lerp_hsla_avoids_rainbow_flash_from_tinted_neutrals_to_warm_accent() {
        // Cool slate `text_muted` (#8492AA) -> warm amber accent (#A2661D).
        // Polar HSL previously swept through purple/magenta/red (~#AA2B30) mid-transition.
        let muted: Hsla = gpui_kit::rgba(0x8492_AAFF).into();
        let accent: Hsla = gpui_kit::rgba(0xA266_1DFF).into();
        let muted_rgb = muted.to_rgb();
        let accent_rgb = accent.to_rgb();

        let mut prev_rgb = muted_rgb;
        for step in 1..=20 {
            let t = step as f32 / 20.0;
            let cur = lerp_hsla(muted, accent, t);
            let rgb = cur.to_rgb();

            // Each sRGB channel must move monotonically from muted to accent (no red spike).
            assert!(
                rgb.r + 1e-4 >= prev_rgb.r && rgb.r <= accent_rgb.r + 1e-4,
                "step {step}: non-monotonic R ({} -> {})",
                prev_rgb.r,
                rgb.r
            );
            assert!(
                rgb.g <= prev_rgb.g + 1e-4 && rgb.g + 1e-4 >= accent_rgb.g,
                "step {step}: non-monotonic G ({} -> {})",
                prev_rgb.g,
                rgb.g
            );
            assert!(
                rgb.b <= prev_rgb.b + 1e-4 && rgb.b + 1e-4 >= accent_rgb.b,
                "step {step}: non-monotonic B ({} -> {})",
                prev_rgb.b,
                rgb.b
            );
            prev_rgb = rgb;
        }

        // Cool off-white `text` (#E6EDF7) blended 35% toward warm amber (#A2661D) must stay warm
        // sand/cream (R >= G >= B), never swinging to purple (B > R > G).
        let text: Hsla = gpui_kit::rgba(0xE6ED_F7FF).into();
        let tinted_title = lerp_hsla(text, accent, 0.35).to_rgb();
        assert!(
            tinted_title.r >= tinted_title.g && tinted_title.g >= tinted_title.b,
            "expected warm tinted text, got rgb=({}, {}, {})",
            tinted_title.r,
            tinted_title.g,
            tinted_title.b
        );
    }

    #[test]
    fn lerp_hsla_premultiplied_alpha_preserves_target_color_from_transparent() {
        let transparent = gpui_kit::transparent_black();
        let accent_subtle: Hsla = gpui_kit::rgba(0xA266_1D26).into();
        let mid = lerp_hsla(transparent, accent_subtle, 0.5);
        let mid_rgb = mid.to_rgb();
        let target_rgb = accent_subtle.to_rgb();

        assert!((mid.a - accent_subtle.a * 0.5).abs() < 1e-5);
        assert!((mid_rgb.r - target_rgb.r).abs() < 1e-4);
        assert!((mid_rgb.g - target_rgb.g).abs() < 1e-4);
        assert!((mid_rgb.b - target_rgb.b).abs() < 1e-4);

        // Both fully transparent stays finite with zero alpha.
        let both_clear = lerp_hsla(transparent, gpui_kit::transparent_white(), 0.5);
        assert!(both_clear.h.is_finite() && both_clear.s.is_finite() && both_clear.l.is_finite());
        assert_eq!(both_clear.a, 0.0);
    }
}
