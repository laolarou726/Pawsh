use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Converts a scaled float channel into an 8-bit sRGB channel (`0..=255`).
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "value is rounded and clamped to 0.0..=255.0 before narrowing to u8"
)]
fn f32_to_u8_clamped(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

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

    /// WCAG 2.1 relative luminance in `0.0..=1.0`.
    pub fn relative_luminance(self) -> f32 {
        fn channel(v: u8) -> f32 {
            let s = f32::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// Returns `true` if the color is perceptually light.
    pub fn is_light(self) -> bool {
        self.relative_luminance() > 0.45
    }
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
}
