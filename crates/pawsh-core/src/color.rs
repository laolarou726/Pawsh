use crate::num::f32_to_u8_clamped;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Error returned when parsing a hex color string into [`RgbColor`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid hex color '{input}': expected #RGB or #RRGGBB")]
pub struct ColorParseError {
    pub input: String,
}

/// 24-bit sRGB color value.
///
/// Serializes as `"#RRGGBB"` (uppercase hex) and deserializes from `"#RRGGBB"`,
/// `"RRGGBB"`, `"#RGB"`, or an `{ r, g, b }` struct map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const BLACK: Self = Self::new(0, 0, 0);
    pub const WHITE: Self = Self::new(255, 255, 255);

    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Construct from a packed `0xRRGGBB` integer.
    #[inline]
    pub const fn from_u32(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
        }
    }

    /// Convert to a packed `0xRRGGBB` integer.
    #[inline]
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    /// Convert to a packed `0xRRGGBBAA` integer suitable for `gpui::rgba(...)`.
    #[inline]
    pub fn to_rgba_u32(self, alpha: f32) -> u32 {
        let a = u32::from(f32_to_u8_clamped(alpha.clamp(0.0, 1.0) * 255.0));
        (self.to_u32() << 8) | a
    }

    /// Parse a hex color string (`#RRGGBB`, `RRGGBB`, or `#RGB`).
    pub fn from_hex(s: &str) -> Result<Self, ColorParseError> {
        let trimmed = s.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if !hex.is_ascii() {
            return Err(ColorParseError {
                input: s.to_string(),
            });
        }
        match hex.len() {
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                Ok(Self { r, g, b })
            }
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                let g = u8::from_str_radix(&hex[1..2], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                let b = u8::from_str_radix(&hex[2..3], 16).map_err(|_| ColorParseError {
                    input: s.to_string(),
                })?;
                Ok(Self {
                    r: r * 17,
                    g: g * 17,
                    b: b * 17,
                })
            }
            _ => Err(ColorParseError {
                input: s.to_string(),
            }),
        }
    }

    /// Format as `"#RRGGBB"`.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Convert to normalized `[r, g, b, a]` floats in `0.0..=1.0`.
    #[inline]
    pub fn to_rgba_f32(self, alpha: f32) -> [f32; 4] {
        [
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            alpha.clamp(0.0, 1.0),
        ]
    }

    /// Linearly interpolate between `self` and `other` by `t` in `0.0..=1.0`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: f32_to_u8_clamped(f32::from(self.r) * inv + f32::from(other.r) * t),
            g: f32_to_u8_clamped(f32::from(self.g) * inv + f32::from(other.g) * t),
            b: f32_to_u8_clamped(f32::from(self.b) * inv + f32::from(other.b) * t),
        }
    }

    /// WCAG 2.1 relative luminance in `0.0..=1.0` (IEC 61966-2-1 sRGB threshold `0.04045`),
    /// backed by a precomputed 256-entry sRGB-to-linear LUT (zero `powf` calls per cell).
    #[inline]
    pub fn relative_luminance(self) -> f32 {
        let lut = srgb_to_linear_lut();
        0.2126 * lut[usize::from(self.r)]
            + 0.7152 * lut[usize::from(self.g)]
            + 0.0722 * lut[usize::from(self.b)]
    }

    /// Returns `true` if the color is perceptually light.
    #[inline]
    pub fn is_light(self) -> bool {
        self.relative_luminance() > 0.45
    }
}

fn srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        let mut table = [0.0f32; 256];
        let mut i = 0usize;
        while i < 256 {
            let s = (i as f32) / 255.0;
            table[i] = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
            i += 1;
        }
        table
    });
    &LUT
}

impl FromStr for RgbColor {
    type Err = ColorParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

impl fmt::Display for RgbColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl Serialize for RgbColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for RgbColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RgbRepr {
            Hex(String),
            Channels { r: u8, g: u8, b: u8 },
        }

        match RgbRepr::deserialize(deserializer)? {
            RgbRepr::Hex(s) => Self::from_hex(&s).map_err(serde::de::Error::custom),
            RgbRepr::Channels { r, g, b } => Ok(Self { r, g, b }),
        }
    }
}

/// Symbolic terminal color specification stored per cell so live theme updates
/// take effect immediately without re-parsing VT escape sequences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorSpec {
    #[default]
    DefaultFg,
    DefaultBg,
    /// Standard xterm 256-color palette index (0-15 ANSI, 16-231 color cube, 232-255 grayscale).
    Indexed(u8),
    /// Direct 24-bit truecolor value.
    Rgb(RgbColor),
}

impl ColorSpec {
    /// Resolve this color specification to a concrete [`RgbColor`] given the active theme palette.
    #[inline]
    pub fn resolve(
        self,
        default_fg: RgbColor,
        default_bg: RgbColor,
        ansi16: &[RgbColor; 16],
    ) -> RgbColor {
        match self {
            ColorSpec::DefaultFg => default_fg,
            ColorSpec::DefaultBg => default_bg,
            ColorSpec::Rgb(rgb) => rgb,
            ColorSpec::Indexed(idx) => resolve_xterm_256(idx, ansi16),
        }
    }
}

/// Resolve an xterm 256-color index using the active 16-color ANSI palette for indices 0..=15.
#[inline]
pub fn resolve_xterm_256(index: u8, ansi16: &[RgbColor; 16]) -> RgbColor {
    match index {
        0..=15 => ansi16[index as usize],
        16..=231 => {
            const CUBE: [u8; 6] = [0x00, 0x5F, 0x87, 0xAF, 0xD7, 0xFF];
            let n = index - 16;
            let r = CUBE[(n / 36) as usize];
            let g = CUBE[((n / 6) % 6) as usize];
            let b = CUBE[(n % 6) as usize];
            RgbColor::new(r, g, b)
        }
        232..=255 => {
            let gray = 8 + (index - 232) * 10;
            RgbColor::new(gray, gray, gray)
        }
    }
}

/// WCAG 2.1 contrast compliance grade for normal/large text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WcagLevel {
    Fail,
    AaLarge,
    Aa,
    Aaa,
}

impl WcagLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fail => "Fail",
            Self::AaLarge => "AA Large",
            Self::Aa => "AA",
            Self::Aaa => "AAA",
        }
    }
}

/// Parses a `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB` hex string into [`RgbColor`].
pub fn parse_hex_color(input: &str) -> Result<RgbColor, ColorParseError> {
    RgbColor::from_hex(input)
}

/// Formats an [`RgbColor`] as an uppercase `"#RRGGBB"` hex string.
pub fn format_hex_color(color: RgbColor) -> String {
    color.to_hex()
}

/// Computes the WCAG 2.1 relative luminance (`0.0..=1.0`) for an sRGB color.
pub fn relative_luminance(color: RgbColor) -> f32 {
    color.relative_luminance()
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two sRGB colors.
pub fn contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Classifies a WCAG 2.1 contrast ratio into [`WcagLevel`].
pub fn wcag_contrast_level(ratio: f32) -> WcagLevel {
    if ratio >= 7.0 {
        WcagLevel::Aaa
    } else if ratio >= 4.5 {
        WcagLevel::Aa
    } else if ratio >= 3.0 {
        WcagLevel::AaLarge
    } else {
        WcagLevel::Fail
    }
}

/// Returns `true` if `fg` over `bg` meets WCAG 2.1 AA contrast (`>= 4.5:1`).
pub fn meets_wcag_aa(fg: RgbColor, bg: RgbColor) -> bool {
    contrast_ratio(fg, bg) >= 4.5
}

/// Returns `true` if `fg` over `bg` meets WCAG 2.1 AAA contrast (`>= 7.0:1`).
pub fn meets_wcag_aaa(fg: RgbColor, bg: RgbColor) -> bool {
    contrast_ratio(fg, bg) >= 7.0
}

/// Chooses pure black or pure white — whichever yields higher WCAG contrast against `bg`.
pub fn best_contrast_text(bg: RgbColor) -> RgbColor {
    if contrast_ratio(RgbColor::WHITE, bg) >= contrast_ratio(RgbColor::BLACK, bg) {
        RgbColor::WHITE
    } else {
        RgbColor::BLACK
    }
}

/// Minimum WCAG contrast floor (disabled — returns foreground unchanged).
pub const MINIMUM_CONTRAST_DISABLED: f32 = 1.0;
/// Maximum physically possible WCAG 2.1 contrast ratio (`#FFFFFF` over `#000000`).
pub const MINIMUM_CONTRAST_MAX: f32 = 21.0;

/// Enforces a minimum WCAG 2.1 luminance contrast ratio (`1.0..=21.0`) for `fg` over `bg`.
///
/// - Zero allocations; uses the precomputed 256-entry sRGB LUT for fast hot-path evaluation.
/// - Leaves already-compliant pairs (and `min_contrast <= 1.0`) completely untouched so
///   calibrated palettes and High-Contrast themes preserve exact author colors.
/// - Adjusts non-compliant foregrounds minimally toward white or black via 10-step monotonic
///   binary search (preserving hue where possible) to meet or maximize contrast against `bg`.
#[inline]
pub fn enforce_minimum_contrast(fg: RgbColor, bg: RgbColor, min_contrast: f32) -> RgbColor {
    if !min_contrast.is_finite() || min_contrast <= 1.001 {
        return fg;
    }
    let target = min_contrast.clamp(MINIMUM_CONTRAST_DISABLED, MINIMUM_CONTRAST_MAX);
    let l_bg = bg.relative_luminance();
    let l_fg = fg.relative_luminance();
    let (hi_l, lo_l) = if l_fg >= l_bg {
        (l_fg, l_bg)
    } else {
        (l_bg, l_fg)
    };
    if (hi_l + 0.05) / (lo_l + 0.05) >= target {
        return fg;
    }

    let c_white = 1.05 / (l_bg + 0.05);
    let c_black = (l_bg + 0.05) / 0.05;

    let endpoint = if l_fg >= l_bg {
        if c_white >= target {
            RgbColor::WHITE
        } else if c_black >= target {
            RgbColor::BLACK
        } else if c_white >= c_black {
            RgbColor::WHITE
        } else {
            RgbColor::BLACK
        }
    } else if c_black >= target {
        RgbColor::BLACK
    } else if c_white >= target {
        RgbColor::WHITE
    } else if c_black >= c_white {
        RgbColor::BLACK
    } else {
        RgbColor::WHITE
    };

    let endpoint_contrast = if endpoint == RgbColor::WHITE {
        c_white
    } else {
        c_black
    };
    if endpoint_contrast <= target {
        return endpoint;
    }

    // Linear RGB interpolation toward pure white or pure black is strictly monotonic in every
    // channel and therefore strictly monotonic in WCAG relative luminance.
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..10 {
        let mid = f32::midpoint(lo, hi);
        let cand = fg.lerp(endpoint, mid);
        let l_cand = cand.relative_luminance();
        let (a, b) = if l_cand >= l_bg {
            (l_cand, l_bg)
        } else {
            (l_bg, l_cand)
        };
        if (a + 0.05) / (b + 0.05) >= target {
            hi = mid;
        } else {
            lo = mid;
        }
    }

    let result = fg.lerp(endpoint, hi);
    if contrast_ratio(result, bg) >= target {
        result
    } else {
        // Rounding guard: step 1/255 further toward endpoint if 8-bit quantization dipped below floor.
        let nudged = fg.lerp(endpoint, (hi + (1.0 / 255.0)).min(1.0));
        if contrast_ratio(nudged, bg) >= target {
            nudged
        } else {
            endpoint
        }
    }
}

/// Converts an sRGB [`RgbColor`] into `(hue_deg: 0.0..360.0, saturation: 0.0..=1.0, lightness: 0.0..=1.0)`.
pub fn rgb_to_hsl(color: RgbColor) -> (f32, f32, f32) {
    let r = f32::from(color.r) / 255.0;
    let g = f32::from(color.g) / 255.0;
    let b = f32::from(color.b) / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = f32::midpoint(max, min);

    if delta <= f32::EPSILON {
        return (0.0, 0.0, l);
    }

    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };

    let mut h = if (max - r).abs() <= f32::EPSILON {
        ((g - b) / delta) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= f32::EPSILON {
        ((b - r) / delta) + 2.0
    } else {
        ((r - g) / delta) + 4.0
    };
    h *= 60.0;
    if h >= 360.0 {
        h -= 360.0;
    }

    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Converts `(hue_deg, saturation: 0.0..=1.0, lightness: 0.0..=1.0)` into [`RgbColor`].
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> RgbColor {
    fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    }

    let h = if h.is_finite() {
        h.rem_euclid(360.0) / 360.0
    } else {
        0.0
    };
    let s = if s.is_finite() {
        s.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let l = if l.is_finite() {
        l.clamp(0.0, 1.0)
    } else {
        0.0
    };

    if s <= f32::EPSILON {
        let v = f32_to_u8_clamped(l * 255.0);
        return RgbColor::new(v, v, v);
    }

    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;

    let r = f32_to_u8_clamped(hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0);
    let g = f32_to_u8_clamped(hue_to_rgb(p, q, h) * 255.0);
    let b = f32_to_u8_clamped(hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0);
    RgbColor::new(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_and_shorthand() {
        let c = RgbColor::from_hex("#1a1b26").unwrap();
        assert_eq!(c, RgbColor::new(0x1A, 0x1B, 0x26));
        assert_eq!(c.to_hex(), "#1A1B26");
        assert_eq!(
            RgbColor::from_hex("#0f8").unwrap(),
            RgbColor::new(0x00, 0xFF, 0x88)
        );
        RgbColor::from_hex("#12345").unwrap_err();
    }

    #[test]
    fn hex_rejects_multibyte_utf8_with_3_or_6_byte_lengths_without_panicking() {
        // 3-byte and 6-byte UTF-8 inputs previously panicked slicing `&hex[0..1]` / `&hex[0..2]`.
        for invalid in ["红", "#红", "红色", "#红色", "äöü", "#äöü", "🔥a"] {
            assert!(
                RgbColor::from_hex(invalid).is_err(),
                "expected error for non-ASCII color input {invalid:?}"
            );
        }
    }

    #[test]
    fn serde_hex_and_struct() {
        let c = RgbColor::new(0x7A, 0xA2, 0xF7);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(json, "\"#7AA2F7\"");
        let parsed: RgbColor = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, c);
        let from_map: RgbColor = serde_json::from_str(r#"{"r":122,"g":162,"b":247}"#).unwrap();
        assert_eq!(from_map, c);
    }

    #[test]
    fn xterm_256_resolution() {
        let ansi = [RgbColor::BLACK; 16];
        assert_eq!(
            resolve_xterm_256(196, &ansi),
            RgbColor::new(0xFF, 0x00, 0x00)
        );
        assert_eq!(resolve_xterm_256(232, &ansi), RgbColor::new(8, 8, 8));
        assert_eq!(resolve_xterm_256(255, &ansi), RgbColor::new(238, 238, 238));
    }

    #[test]
    fn wcag_and_hsl_math_helpers() {
        let bw = contrast_ratio(RgbColor::WHITE, RgbColor::BLACK);
        assert!((bw - 21.0).abs() < 0.01);
        assert_eq!(wcag_contrast_level(bw), WcagLevel::Aaa);
        assert!(meets_wcag_aa(RgbColor::WHITE, RgbColor::BLACK));
        assert!(meets_wcag_aaa(RgbColor::WHITE, RgbColor::BLACK));
        assert_eq!(best_contrast_text(RgbColor::BLACK), RgbColor::WHITE);

        let sample = RgbColor::from_u32(0x60A5FA);
        let (h, s, l) = rgb_to_hsl(sample);
        let back = hsl_to_rgb(h, s, l);
        assert!((i16::from(sample.r) - i16::from(back.r)).abs() <= 1);
        assert!((i16::from(sample.g) - i16::from(back.g)).abs() <= 1);
        assert!((i16::from(sample.b) - i16::from(back.b)).abs() <= 1);
    }

    #[test]
    fn enforce_minimum_contrast_lifts_low_contrast_pairs_and_preserves_compliant_colors() {
        // Disabled (`<= 1.0` or NaN) returns fg untouched.
        let dark_fg = RgbColor::new(30, 32, 40);
        let dark_bg = RgbColor::new(18, 20, 28);
        assert_eq!(enforce_minimum_contrast(dark_fg, dark_bg, 1.0), dark_fg);
        assert_eq!(
            enforce_minimum_contrast(dark_fg, dark_bg, f32::NAN),
            dark_fg
        );

        // Already-compliant pair (e.g. High-Contrast yellow on black) stays byte-identical.
        let hc_yellow = RgbColor::new(0xFF, 0xE6, 0x00);
        assert_eq!(
            enforce_minimum_contrast(hc_yellow, RgbColor::BLACK, 7.0),
            hc_yellow
        );
        let ok_blue = RgbColor::new(0x7A, 0xA2, 0xF7);
        assert!(contrast_ratio(ok_blue, dark_bg) >= 4.5);
        assert_eq!(enforce_minimum_contrast(ok_blue, dark_bg, 4.5), ok_blue);

        // Dark-on-dark lifted to >= 4.5 (AA) and >= 7.0 (AAA).
        let lifted_aa = enforce_minimum_contrast(dark_fg, dark_bg, 4.5);
        assert!(contrast_ratio(lifted_aa, dark_bg) >= 4.5);
        assert!(lifted_aa.relative_luminance() > dark_fg.relative_luminance());

        let lifted_aaa = enforce_minimum_contrast(dark_fg, dark_bg, 7.0);
        assert!(contrast_ratio(lifted_aaa, dark_bg) >= 7.0);
        assert!(lifted_aaa.relative_luminance() > lifted_aa.relative_luminance());

        // Light-on-light darkened to >= 4.5 (AA) and >= 7.0 (AAA).
        let light_fg = RgbColor::new(220, 224, 232);
        let light_bg = RgbColor::new(248, 249, 252);
        let dark_aa = enforce_minimum_contrast(light_fg, light_bg, 4.5);
        assert!(contrast_ratio(dark_aa, light_bg) >= 4.5);
        assert!(dark_aa.relative_luminance() < light_fg.relative_luminance());

        let dark_aaa = enforce_minimum_contrast(light_fg, light_bg, 7.0);
        assert!(contrast_ratio(dark_aaa, light_bg) >= 7.0);

        // Colored-on-colored pairs (dark blue on navy, pale yellow on white, green on teal).
        let pairs = [
            (RgbColor::new(25, 50, 140), RgbColor::new(12, 18, 42)),
            (RgbColor::new(240, 230, 110), RgbColor::new(250, 250, 245)),
            (RgbColor::new(40, 150, 110), RgbColor::new(20, 110, 95)),
            (RgbColor::new(180, 45, 55), RgbColor::new(140, 35, 40)),
        ];
        for (fg, bg) in pairs {
            for target in [4.5f32, 7.0] {
                let adj = enforce_minimum_contrast(fg, bg, target);
                let max_possible =
                    contrast_ratio(RgbColor::WHITE, bg).max(contrast_ratio(RgbColor::BLACK, bg));
                let expected = target.min(max_possible - 0.01);
                assert!(
                    contrast_ratio(adj, bg) >= expected,
                    "fg={fg} bg={bg} target={target} -> adj={adj} ratio={}",
                    contrast_ratio(adj, bg)
                );
            }
        }

        // Unachievable target (21.0 on mid-gray) returns best possible contrast (black or white).
        let mid_gray = RgbColor::new(128, 128, 128);
        let extreme = enforce_minimum_contrast(mid_gray, mid_gray, 21.0);
        assert_eq!(extreme, best_contrast_text(mid_gray));
    }
}
