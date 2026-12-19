//! Pure color-space conversion (`RGB <-> HSL`), lenient hex parsing,
//! WCAG contrast calculation, and curated harmony swatch generation.

use pawsh_config::Theme;
use pawsh_core::RgbColor;

/// HSL color representation used by the live color editor sliders.
///
/// - `h`: Hue in degrees `0.0..=360.0`
/// - `s`: Saturation percentage `0.0..=100.0`
/// - `l`: Lightness percentage `0.0..=100.0`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HslColor {
    pub h: f32,
    pub s: f32,
    pub l: f32,
}

impl HslColor {
    pub const fn new(h: f32, s: f32, l: f32) -> Self {
        Self { h, s, l }
    }

    pub fn clamped(self) -> Self {
        Self {
            h: self.h.rem_euclid(360.0),
            s: self.s.clamp(0.0, 100.0),
            l: self.l.clamp(0.0, 100.0),
        }
    }
}

/// Converts an sRGB [`RgbColor`] into [`HslColor`] (`h: 0..=360`, `s: 0..=100`, `l: 0..=100`).
pub fn rgb_to_hsl(rgb: RgbColor) -> HslColor {
    let r = rgb.r as f32 / 255.0;
    let g = rgb.g as f32 / 255.0;
    let b = rgb.b as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) * 0.5;

    if delta <= f32::EPSILON {
        return HslColor {
            h: 0.0,
            s: 0.0,
            l: (l * 100.0).clamp(0.0, 100.0),
        };
    }

    let s = delta / (1.0 - (2.0 * l - 1.0).abs());
    let mut h = if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    if h < 0.0 {
        h += 360.0;
    }

    HslColor {
        h: h.rem_euclid(360.0),
        s: (s * 100.0).clamp(0.0, 100.0),
        l: (l * 100.0).clamp(0.0, 100.0),
    }
}

/// Converts [`HslColor`] (`h: 0..=360`, `s: 0..=100`, `l: 0..=100`) into an sRGB [`RgbColor`].
pub fn hsl_to_rgb(hsl: HslColor) -> RgbColor {
    let h = hsl.h.rem_euclid(360.0);
    let s = (hsl.s / 100.0).clamp(0.0, 1.0);
    let l = (hsl.l / 100.0).clamp(0.0, 1.0);

    if s <= f32::EPSILON {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return RgbColor::new(v, v, v);
    }

    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;

    let (r1, g1, b1) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    RgbColor::new(
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Parses a `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB` hex color string leniently.
pub fn parse_hex_lenient(input: &str) -> Option<RgbColor> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    RgbColor::from_hex(trimmed).ok()
}

/// Computes WCAG 2.1 contrast ratio (`1.0..=21.0`) between two sRGB colors.
pub fn contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = a.relative_luminance();
    let lb = b.relative_luminance();
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns a concise WCAG accessibility grade for a contrast ratio.
pub fn wcag_grade(ratio: f32) -> &'static str {
    if ratio >= 7.0 {
        "AAA"
    } else if ratio >= 4.5 {
        "AA"
    } else if ratio >= 3.0 {
        "AA Large"
    } else {
        "Low"
    }
}

/// Picks crisp black or white foreground text over an arbitrary swatch background.
pub fn contrasting_label_rgb(bg: RgbColor) -> RgbColor {
    if bg.relative_luminance() > 0.36 {
        RgbColor::from_u32(0x111621)
    } else {
        RgbColor::from_u32(0xF8FAFC)
    }
}

/// Generates 16 harmonious quick-pick swatches derived from the active theme plus curated glass accents.
pub fn curated_swatches(theme: &Theme) -> [RgbColor; 16] {
    [
        // Row 1: Active theme chromatic accents & semantic palette
        theme.colors.accent,
        theme.colors.success,
        theme.colors.warning,
        theme.colors.danger,
        theme.ansi.blue,
        theme.ansi.magenta,
        theme.ansi.cyan,
        theme.ansi.bright_yellow,
        // Row 2: Neutral & atmospheric glass ramp
        RgbColor::from_u32(0x0B0E14),
        RgbColor::from_u32(0x161B26),
        RgbColor::from_u32(0x282C3A),
        RgbColor::from_u32(0x4B5568),
        RgbColor::from_u32(0x8B95A8),
        RgbColor::from_u32(0xCBD5E1),
        RgbColor::from_u32(0xEFF1F5),
        RgbColor::from_u32(0xFFFFFF),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_hsl_roundtrip_primaries_and_theme_colors() {
        let samples = [
            RgbColor::new(0, 0, 0),
            RgbColor::new(255, 255, 255),
            RgbColor::new(255, 0, 0),
            RgbColor::new(0, 255, 0),
            RgbColor::new(0, 0, 255),
            RgbColor::from_u32(0x60A5FA),
            RgbColor::from_u32(0xCBA6F7),
            RgbColor::from_u32(0x0B0E14),
            RgbColor::from_u32(0xFE8019),
            RgbColor::from_u32(0x8839EF),
        ];

        for rgb in samples {
            let hsl = rgb_to_hsl(rgb);
            let back = hsl_to_rgb(hsl);
            assert!(
                (rgb.r as i16 - back.r as i16).abs() <= 1
                    && (rgb.g as i16 - back.g as i16).abs() <= 1
                    && (rgb.b as i16 - back.b as i16).abs() <= 1,
                "roundtrip mismatch for {rgb:?} -> {hsl:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn hex_lenient_parsing() {
        assert_eq!(
            parse_hex_lenient("#60a5fa"),
            Some(RgbColor::from_u32(0x60A5FA))
        );
        assert_eq!(
            parse_hex_lenient("  60A5FA "),
            Some(RgbColor::from_u32(0x60A5FA))
        );
        assert_eq!(
            parse_hex_lenient("#0f8"),
            Some(RgbColor::new(0x00, 0xFF, 0x88))
        );
        assert_eq!(parse_hex_lenient("not-hex"), None);
        assert_eq!(parse_hex_lenient("#12345"), None);
    }

    #[test]
    fn wcag_contrast_obsidian_passes_aaa() {
        let ratio = contrast_ratio(
            RgbColor::from_u32(0xE6EDF7),
            RgbColor::from_u32(0x0B0E14),
        );
        assert!(ratio > 14.0, "expected AAA contrast, got {ratio}");
        assert_eq!(wcag_grade(ratio), "AAA");
    }

    #[test]
    fn hsl_hue_endpoints_are_exact() {
        assert_eq!(hsl_to_rgb(HslColor::new(0.0, 100.0, 50.0)), RgbColor::new(255, 0, 0));
        assert_eq!(hsl_to_rgb(HslColor::new(120.0, 100.0, 50.0)), RgbColor::new(0, 255, 0));
        assert_eq!(hsl_to_rgb(HslColor::new(240.0, 100.0, 50.0)), RgbColor::new(0, 0, 255));
        assert_eq!(hsl_to_rgb(HslColor::new(180.0, 0.0, 50.0)), RgbColor::new(128, 128, 128));
    }
}
