//! Pure color-space conversion (`RGB <-> HSL`), lenient hex parsing,
//! WCAG contrast calculation, and curated harmony swatch generation.
//!
//! Delegates core sRGB/HSL conversion and WCAG 2.1 contrast math to [`pawsh_core::color`].

use pawsh_core::{RgbColor, ThemePalette};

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
    let (h, s, l) = pawsh_core::rgb_to_hsl(rgb);
    HslColor {
        h: h.rem_euclid(360.0),
        s: (s * 100.0).clamp(0.0, 100.0),
        l: (l * 100.0).clamp(0.0, 100.0),
    }
}

/// Converts [`HslColor`] (`h: 0..=360`, `s: 0..=100`, `l: 0..=100`) into an sRGB [`RgbColor`].
pub fn hsl_to_rgb(hsl: HslColor) -> RgbColor {
    pawsh_core::hsl_to_rgb(
        hsl.h,
        (hsl.s / 100.0).clamp(0.0, 1.0),
        (hsl.l / 100.0).clamp(0.0, 1.0),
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

/// Picks crisp dark or light foreground text over an arbitrary swatch background, guaranteed to
/// achieve at least WCAG 2.1 AA (`>= 4.5:1`) contrast across every 24-bit sRGB color.
///
/// Prefers soft ink (`#111621` / `#F8FAFC`) whenever it meets `>= 4.5:1`, falling back to pure
/// `#000000` / `#FFFFFF` in the narrow mid-luminance band where softened inks dip below `4.5:1`.
pub fn contrasting_label_rgb(bg: RgbColor) -> RgbColor {
    const DARK_INK: RgbColor = RgbColor::from_u32(0x111621);
    const LIGHT_INK: RgbColor = RgbColor::from_u32(0xF8FAFC);

    let dark_ratio = pawsh_core::contrast_ratio(DARK_INK, bg);
    let light_ratio = pawsh_core::contrast_ratio(LIGHT_INK, bg);
    if dark_ratio >= light_ratio && dark_ratio >= 4.5 {
        DARK_INK
    } else if light_ratio >= 4.5 {
        LIGHT_INK
    } else {
        pawsh_core::best_contrast_text(bg)
    }
}

/// Generates 16 harmonious quick-pick swatches derived from the active theme plus curated glass accents.
pub fn curated_swatches(theme: &ThemePalette) -> [RgbColor; 16] {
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
                rgb.r.abs_diff(back.r) <= 1
                    && rgb.g.abs_diff(back.g) <= 1
                    && rgb.b.abs_diff(back.b) <= 1,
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
        let ratio =
            pawsh_core::contrast_ratio(RgbColor::from_u32(0xE6EDF7), RgbColor::from_u32(0x0B0E14));
        assert!(ratio > 14.0, "expected AAA contrast, got {ratio}");
        assert_eq!(
            pawsh_core::wcag_contrast_level(ratio),
            pawsh_core::WcagLevel::Aaa
        );
    }

    #[test]
    fn hsl_hue_endpoints_are_exact() {
        assert_eq!(
            hsl_to_rgb(HslColor::new(0.0, 100.0, 50.0)),
            RgbColor::new(255, 0, 0)
        );
        assert_eq!(
            hsl_to_rgb(HslColor::new(120.0, 100.0, 50.0)),
            RgbColor::new(0, 255, 0)
        );
        assert_eq!(
            hsl_to_rgb(HslColor::new(240.0, 100.0, 50.0)),
            RgbColor::new(0, 0, 255)
        );
        assert_eq!(
            hsl_to_rgb(HslColor::new(180.0, 0.0, 50.0)),
            RgbColor::new(128, 128, 128)
        );
    }

    #[test]
    fn contrasting_label_rgb_always_meets_wcag_aa_including_mid_luminance_swatches() {
        // Sweeps the entire grayscale ramp (including the critical 0.17..=0.36 mid-luminance
        // band where the legacy 0.36 heuristic dropped to ~2.51:1) plus vivid chromatic accents.
        for v in (0..=255).step_by(3) {
            let bg = RgbColor::new(v, v, v);
            let fg = contrasting_label_rgb(bg);
            let ratio = pawsh_core::contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "grayscale {bg} got contrast {ratio:.2}:1 with {fg} (< 4.5 WCAG AA)"
            );
        }
        let chromatic = [
            RgbColor::from_u32(0x0B0E14),
            RgbColor::from_u32(0x4B5568),
            RgbColor::from_u32(0x60A5FA),
            RgbColor::from_u32(0x22C55E),
            RgbColor::from_u32(0xEAB308),
            RgbColor::from_u32(0xF97316),
            RgbColor::from_u32(0xEC4899),
            RgbColor::from_u32(0x06B6D4),
            RgbColor::from_u32(0x8B95A8),
            RgbColor::from_u32(0xA3A3A3),
            RgbColor::from_u32(0xFFFFFF),
        ];
        for bg in chromatic {
            let fg = contrasting_label_rgb(bg);
            let ratio = pawsh_core::contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "swatch {bg} got contrast {ratio:.2}:1 with {fg} (< 4.5 WCAG AA)"
            );
        }
    }
}
