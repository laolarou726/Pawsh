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
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
        (self.to_u32() << 8) | (a & 0xFF)
    }

    /// Parse a hex color string (`#RRGGBB`, `RRGGBB`, or `#RGB`).
    pub fn from_hex(s: &str) -> Result<Self, ColorParseError> {
        let trimmed = s.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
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
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            alpha.clamp(0.0, 1.0),
        ]
    }

    /// Linearly interpolate between `self` and `other` by `t` in `0.0..=1.0`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * t).round() as u8,
        }
    }

    /// WCAG 2.1 relative luminance in `0.0..=1.0`.
    pub fn relative_luminance(self) -> f32 {
        fn channel(v: u8) -> f32 {
            let s = v as f32 / 255.0;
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
    pub fn resolve(self, default_fg: RgbColor, default_bg: RgbColor, ansi16: &[RgbColor; 16]) -> RgbColor {
        match self {
            ColorSpec::DefaultFg => default_fg,
            ColorSpec::DefaultBg => default_bg,
            ColorSpec::Rgb(rgb) => rgb,
            ColorSpec::Indexed(idx) => resolve_xterm_256(idx, ansi16),
        }
    }
}

/// Resolve an xterm 256-color index using the active 16-color ANSI palette for indices 0..=15.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_and_shorthand() {
        let c = RgbColor::from_hex("#1a1b26").unwrap();
        assert_eq!(c, RgbColor::new(0x1A, 0x1B, 0x26));
        assert_eq!(c.to_hex(), "#1A1B26");
        assert_eq!(RgbColor::from_hex("#0f8").unwrap(), RgbColor::new(0x00, 0xFF, 0x88));
        assert!(RgbColor::from_hex("#12345").is_err());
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
        // Index 196 is pure red in 6x6x6 cube: 16 + 5*36 = 196
        assert_eq!(resolve_xterm_256(196, &ansi), RgbColor::new(0xFF, 0x00, 0x00));
        // Index 232 is darkest gray (8, 8, 8)
        assert_eq!(resolve_xterm_256(232, &ansi), RgbColor::new(8, 8, 8));
        // Index 255 is lightest gray (238, 238, 238)
        assert_eq!(resolve_xterm_256(255, &ansi), RgbColor::new(238, 238, 238));
    }
}
