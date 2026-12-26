//! Pure-Rust community terminal theme importers with automatic format detection,
//! harmonious 32-slot UI chrome derivation, and WCAG 2.1 contrast verification/adjustment.
//!
//! Supported community formats:
//! 1. **iTerm2 `.itermcolors`** (Apple XML plist)
//! 2. **Alacritty TOML** (`[colors.primary]`, `[colors.normal]`, `[colors.bright]`, ...)
//! 3. **Kitty `.conf`** (`foreground`, `background`, `cursor`, `color0`..`color15`, ...)
//! 4. **Base16 YAML** (`scheme`, `author`, `base00`..`base0F`)
//! 5. **Windows Terminal JSON** (`name`, `background`, `foreground`, `black`..`brightWhite`, ...)

use crate::registry::ThemeError;
use pawsh_core::{
    AnsiPalette, RgbColor, ThemeColors, ThemePalette, best_contrast_text, contrast_ratio,
    hsl_to_rgb, rgb_to_hsl, slugify_theme_id,
};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::path::Path;

/// Minimum WCAG 2.1 AA contrast ratio enforced for derived UI chrome text & semantic tokens.
pub const WCAG_AA_MIN_RATIO: f32 = 4.5;

/// Minimum subtle border visibility contrast against frosted chrome surface.
const BORDER_MIN_CONTRAST: f32 = 1.35;

/// Supported theme import formats (selectable in UI or resolved via [`ThemeImportFormat::Auto`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeImportFormat {
    #[default]
    Auto,
    PawshToml,
    PawshJson,
    Iterm2,
    AlacrittyToml,
    KittyConf,
    Base16Yaml,
    WindowsTerminalJson,
}

impl ThemeImportFormat {
    /// All formats presented in the Theme Import selector UI (`Auto` first).
    pub const SELECTABLE: [Self; 8] = [
        Self::Auto,
        Self::Iterm2,
        Self::AlacrittyToml,
        Self::KittyConf,
        Self::Base16Yaml,
        Self::WindowsTerminalJson,
        Self::PawshToml,
        Self::PawshJson,
    ];

    /// The 5 external community theme formats supported out of the box.
    pub const COMMUNITY_FORMATS: [Self; 5] = [
        Self::Iterm2,
        Self::AlacrittyToml,
        Self::KittyConf,
        Self::Base16Yaml,
        Self::WindowsTerminalJson,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto-Detect",
            Self::PawshToml => "Pawsh TOML",
            Self::PawshJson => "Pawsh JSON",
            Self::Iterm2 => "iTerm2 (.itermcolors)",
            Self::AlacrittyToml => "Alacritty TOML",
            Self::KittyConf => "Kitty (.conf)",
            Self::Base16Yaml => "Base16 YAML",
            Self::WindowsTerminalJson => "Windows Terminal JSON",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::PawshToml => "Pawsh TOML",
            Self::PawshJson => "Pawsh JSON",
            Self::Iterm2 => "iTerm2",
            Self::AlacrittyToml => "Alacritty",
            Self::KittyConf => "Kitty",
            Self::Base16Yaml => "Base16",
            Self::WindowsTerminalJson => "WinTerminal",
        }
    }

    pub const fn key(self) -> crate::i18n::ThemesKey {
        match self {
            Self::Auto => crate::i18n::ThemesKey::ImportFormatAuto,
            Self::PawshToml => crate::i18n::ThemesKey::ImportFormatPawshToml,
            Self::PawshJson => crate::i18n::ThemesKey::ImportFormatPawshJson,
            Self::Iterm2 => crate::i18n::ThemesKey::ImportFormatIterm2,
            Self::AlacrittyToml => crate::i18n::ThemesKey::ImportFormatAlacritty,
            Self::KittyConf => crate::i18n::ThemesKey::ImportFormatKitty,
            Self::Base16Yaml => crate::i18n::ThemesKey::ImportFormatBase16,
            Self::WindowsTerminalJson => crate::i18n::ThemesKey::ImportFormatWindowsTerminal,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub const fn extension_hint(self) -> &'static str {
        match self {
            Self::Auto => ".itermcolors, .toml, .conf, .yaml, .json",
            Self::PawshToml | Self::AlacrittyToml => ".toml",
            Self::PawshJson | Self::WindowsTerminalJson => ".json",
            Self::Iterm2 => ".itermcolors",
            Self::KittyConf => ".conf",
            Self::Base16Yaml => ".yaml / .yml",
        }
    }

    /// Infers an import format hint from a file extension when `Auto` is selected.
    pub fn from_extension(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "itermcolors" | "plist" => Some(Self::Iterm2),
            "conf" | "kitty" => Some(Self::KittyConf),
            "yaml" | "yml" => Some(Self::Base16Yaml),
            _ => None,
        }
    }
}

/// Structured WCAG contrast warning raised during theme import.
#[derive(Clone, Debug, PartialEq)]
pub enum ContrastWarningKind {
    /// Imported terminal foreground/background contrast is below WCAG 2.1 AA (`4.5:1`).
    LowTerminalContrast { ratio: f32 },
    /// Imported UI text/background contrast is below WCAG 2.1 AA (`4.5:1`).
    LowUiContrast { ratio: f32 },
}

/// Detailed result returned by community/native theme parsing & import.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeImportReport {
    pub palette: ThemePalette,
    pub detected_format: ThemeImportFormat,
    /// Names of derived UI chrome slots automatically adjusted to meet WCAG 2.1 AA (`>= 4.5:1`).
    pub adjusted_slots: Vec<&'static str>,
    /// Structured contrast warnings for bilingual UI rendering.
    pub warnings: Vec<ContrastWarningKind>,
    /// Human-readable English summary of contrast warnings.
    pub contrast_warnings: Vec<String>,
    /// Measured terminal foreground/background WCAG 2.1 contrast ratio.
    pub terminal_contrast: f32,
    /// Measured UI text/background WCAG 2.1 contrast ratio.
    pub ui_contrast: f32,
}

#[derive(Default)]
struct ImportedRawScheme {
    name: Option<String>,
    term_bg: Option<RgbColor>,
    term_fg: Option<RgbColor>,
    cursor: Option<RgbColor>,
    cursor_text: Option<RgbColor>,
    selection_bg: Option<RgbColor>,
    selection_fg: Option<RgbColor>,
    ansi: [Option<RgbColor>; 16],
    surface_hint: Option<RgbColor>,
    elevated_hint: Option<RgbColor>,
    muted_hint: Option<RgbColor>,
    accent_hint: Option<RgbColor>,
    success_hint: Option<RgbColor>,
    warning_hint: Option<RgbColor>,
    danger_hint: Option<RgbColor>,
}

/// Detects the theme format of `input` without modifying any state.
pub fn detect_theme_format(input: &str) -> Option<ThemeImportFormat> {
    let trimmed = strip_bom_and_trim(input);
    if trimmed.is_empty() {
        return None;
    }

    // 1. iTerm2 Apple XML plist
    if trimmed.starts_with("<?xml")
        || trimmed.starts_with("<!DOCTYPE plist")
        || trimmed.starts_with("<plist")
        || (trimmed.contains("<plist") && trimmed.contains("<dict>"))
    {
        return Some(ThemeImportFormat::Iterm2);
    }

    // 2. JSON: Pawsh JSON vs Windows Terminal JSON
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(json) = serde_json::from_str::<JsonValue>(trimmed) {
            if let Some(obj) = json.as_object() {
                if obj.get("colors").is_some_and(JsonValue::is_object)
                    && obj.get("ansi").is_some_and(JsonValue::is_object)
                {
                    return Some(ThemeImportFormat::PawshJson);
                }
                if obj.get("schemes").is_some_and(JsonValue::is_array)
                    || (obj.contains_key("background") && obj.contains_key("foreground"))
                {
                    return Some(ThemeImportFormat::WindowsTerminalJson);
                }
            } else if json.as_array().is_some_and(|arr| {
                arr.first()
                    .and_then(JsonValue::as_object)
                    .is_some_and(|o| o.contains_key("background") && o.contains_key("foreground"))
            }) {
                return Some(ThemeImportFormat::WindowsTerminalJson);
            }
        }
        return Some(ThemeImportFormat::PawshJson);
    }

    // 3. Base16 YAML (`base00:` .. `base0F:`)
    if looks_like_base16_yaml(trimmed) {
        return Some(ThemeImportFormat::Base16Yaml);
    }

    // 4. Alacritty TOML vs Pawsh TOML
    if let Ok(toml_val) = toml::from_str::<toml::Value>(trimmed)
        && let Some(table) = toml_val.as_table()
    {
        let is_alacritty = table
            .get("colors")
            .and_then(toml::Value::as_table)
            .is_some_and(|c| {
                c.get("primary").is_some_and(toml::Value::is_table)
                    || c.get("normal").is_some_and(toml::Value::is_table)
                    || c.get("bright").is_some_and(toml::Value::is_table)
            })
            || (table.get("primary").is_some_and(toml::Value::is_table)
                && table.get("normal").is_some_and(toml::Value::is_table));
        if is_alacritty {
            return Some(ThemeImportFormat::AlacrittyToml);
        }
        if table.contains_key("colors") || table.contains_key("ansi") {
            return Some(ThemeImportFormat::PawshToml);
        }
    }

    // 5. Kitty `.conf` (`foreground #...`, `background #...`, `color0 #...`)
    if looks_like_kitty_conf(trimmed) {
        return Some(ThemeImportFormat::KittyConf);
    }

    // Fallback to Pawsh TOML so native TOML parse errors are surfaced cleanly.
    Some(ThemeImportFormat::PawshToml)
}

/// Parses `input` using an explicit or auto-detected [`ThemeImportFormat`] and returns a
/// full [`ThemeImportReport`] with WCAG 2.1 contrast analysis.
pub fn parse_theme_with_report(
    input: &str,
    format: ThemeImportFormat,
    fallback_name: Option<&str>,
) -> Result<ThemeImportReport, ThemeError> {
    let trimmed = strip_bom_and_trim(input);
    if trimmed.is_empty() {
        return Err(ThemeError::Validation("theme input is empty".to_string()));
    }

    let resolved = match format {
        ThemeImportFormat::Auto => detect_theme_format(trimmed)
            .ok_or_else(|| ThemeError::Validation("unable to detect theme format".to_string()))?,
        explicit => explicit,
    };

    match resolved {
        ThemeImportFormat::Auto => unreachable!(),
        ThemeImportFormat::PawshToml => {
            let mut theme: ThemePalette = toml::from_str(trimmed)?;
            finalize_native_theme(&mut theme, fallback_name)?;
            Ok(build_native_report(theme, ThemeImportFormat::PawshToml))
        }
        ThemeImportFormat::PawshJson => {
            let mut theme: ThemePalette = serde_json::from_str(trimmed)?;
            finalize_native_theme(&mut theme, fallback_name)?;
            Ok(build_native_report(theme, ThemeImportFormat::PawshJson))
        }
        ThemeImportFormat::Iterm2 => {
            let raw = parse_iterm2_plist(trimmed)?;
            build_community_report(&raw, ThemeImportFormat::Iterm2, fallback_name)
        }
        ThemeImportFormat::AlacrittyToml => {
            let raw = parse_alacritty_toml(trimmed)?;
            build_community_report(&raw, ThemeImportFormat::AlacrittyToml, fallback_name)
        }
        ThemeImportFormat::KittyConf => {
            let raw = parse_kitty_conf(trimmed)?;
            build_community_report(&raw, ThemeImportFormat::KittyConf, fallback_name)
        }
        ThemeImportFormat::Base16Yaml => {
            let raw = parse_base16_yaml(trimmed)?;
            build_community_report(&raw, ThemeImportFormat::Base16Yaml, fallback_name)
        }
        ThemeImportFormat::WindowsTerminalJson => {
            let raw = parse_windows_terminal_json(trimmed)?;
            build_community_report(&raw, ThemeImportFormat::WindowsTerminalJson, fallback_name)
        }
    }
}

fn strip_bom_and_trim(input: &str) -> &str {
    input.trim().trim_start_matches('\u{feff}').trim()
}

fn finalize_native_theme(
    theme: &mut ThemePalette,
    fallback_name: Option<&str>,
) -> Result<(), ThemeError> {
    theme.name = theme.name.trim().to_string();
    if theme.name.is_empty()
        && let Some(fallback) = fallback_name.map(str::trim).filter(|s| !s.is_empty())
    {
        theme.name = fallback.to_string();
    }
    if theme.id.trim().is_empty() && !theme.name.is_empty() {
        theme.id = slugify_theme_id(&theme.name);
    } else {
        theme.id = theme.id.trim().to_string();
    }
    theme.builtin = false;
    theme.validate().map_err(ThemeError::Validation)?;
    *theme = theme.clamped();
    Ok(())
}

fn build_native_report(
    palette: ThemePalette,
    detected_format: ThemeImportFormat,
) -> ThemeImportReport {
    let terminal_contrast = palette.terminal_contrast_ratio();
    let ui_contrast = palette.ui_contrast_ratio();
    let mut warnings = Vec::new();
    let mut contrast_warnings = Vec::new();
    if terminal_contrast < WCAG_AA_MIN_RATIO {
        warnings.push(ContrastWarningKind::LowTerminalContrast {
            ratio: terminal_contrast,
        });
        contrast_warnings.push(format!(
            "Terminal contrast {terminal_contrast:.1}:1 is below WCAG AA (4.5:1)"
        ));
    }
    if ui_contrast < WCAG_AA_MIN_RATIO {
        warnings.push(ContrastWarningKind::LowUiContrast { ratio: ui_contrast });
        contrast_warnings.push(format!(
            "UI text contrast {ui_contrast:.1}:1 is below WCAG AA (4.5:1)"
        ));
    }
    ThemeImportReport {
        palette,
        detected_format,
        adjusted_slots: Vec::new(),
        warnings,
        contrast_warnings,
        terminal_contrast,
        ui_contrast,
    }
}

/// Parses a community hex color (`#RRGGBB`, `RRGGBB`, `#RGB`, `0xRRGGBB`, `#RRGGBBAA`).
pub fn parse_community_color(raw: &str) -> Option<RgbColor> {
    let mut s = raw.trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s = s[1..s.len() - 1].trim();
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return parse_hex_6_or_8(hex);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_6_or_8(hex).or_else(|| RgbColor::from_hex(s).ok());
    }
    if let Some(rest) = s.strip_prefix("rgb:").or_else(|| s.strip_prefix("RGB:")) {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 3 {
            let r = parse_x11_channel(parts[0])?;
            let g = parse_x11_channel(parts[1])?;
            let b = parse_x11_channel(parts[2])?;
            return Some(RgbColor::new(r, g, b));
        }
    }
    parse_hex_6_or_8(s).or_else(|| RgbColor::from_hex(s).ok())
}

fn parse_hex_6_or_8(hex: &str) -> Option<RgbColor> {
    match hex.len() {
        3 | 6 => RgbColor::from_hex(hex).ok(),
        8 => RgbColor::from_hex(&hex[..6]).ok(),
        _ => None,
    }
}

fn parse_x11_channel(part: &str) -> Option<u8> {
    match part.len() {
        2 => u8::from_str_radix(part, 16).ok(),
        4 => u8::from_str_radix(&part[..2], 16).ok(),
        _ => None,
    }
}

// ============================================================================
// 1. iTerm2 `.itermcolors` (Apple XML plist, pure Rust)
// ============================================================================

fn parse_iterm2_plist(input: &str) -> Result<ImportedRawScheme, ThemeError> {
    let mut cursor = XmlCursor::new(input);
    let mut scheme = ImportedRawScheme::default();

    // Advance to first `<dict>` inside `<plist>` (or root `<dict>`).
    let mut found_root_dict = false;
    while let Some(tok) = cursor.next_token() {
        if let XmlToken::OpenTag(name) = tok
            && name.eq_ignore_ascii_case("dict")
        {
            found_root_dict = true;
            break;
        }
    }
    if !found_root_dict {
        return Err(ThemeError::Validation(
            "iTerm2 plist is missing root <dict> element".to_string(),
        ));
    }

    let mut pending_key: Option<String> = None;
    let mut color_count = 0usize;
    while let Some(tok) = cursor.next_token() {
        match tok {
            XmlToken::CloseTag(name) if name.eq_ignore_ascii_case("dict") => break,
            XmlToken::OpenTag(name) if name.eq_ignore_ascii_case("key") => {
                let key = cursor.read_element_text("key");
                pending_key = Some(unescape_xml(&key).trim().to_string());
            }
            XmlToken::OpenTag(name) if name.eq_ignore_ascii_case("dict") => {
                let rgb = parse_iterm2_color_dict(&mut cursor)?;
                if let Some(key) = pending_key.take()
                    && let Some(color) = rgb
                {
                    apply_iterm2_key(&mut scheme, &key, color);
                    color_count += 1;
                }
            }
            XmlToken::OpenTag(name) => {
                // Skip scalar or array values attached to unrecognized plist keys.
                let _ = cursor.skip_element(&name);
                pending_key = None;
            }
            _ => {}
        }
    }

    if color_count == 0 || scheme.term_bg.is_none() || scheme.term_fg.is_none() {
        return Err(ThemeError::Validation(
            "iTerm2 .itermcolors must define Background Color and Foreground Color".to_string(),
        ));
    }

    Ok(scheme)
}

fn parse_iterm2_color_dict(cursor: &mut XmlCursor<'_>) -> Result<Option<RgbColor>, ThemeError> {
    let mut r: Option<f64> = None;
    let mut g: Option<f64> = None;
    let mut b: Option<f64> = None;
    let mut pending_key: Option<String> = None;

    while let Some(tok) = cursor.next_token() {
        match tok {
            XmlToken::CloseTag(name) if name.eq_ignore_ascii_case("dict") => break,
            XmlToken::OpenTag(name) if name.eq_ignore_ascii_case("key") => {
                let key = cursor.read_element_text("key");
                pending_key = Some(unescape_xml(&key).trim().to_string());
            }
            XmlToken::OpenTag(name)
                if name.eq_ignore_ascii_case("real")
                    || name.eq_ignore_ascii_case("integer")
                    || name.eq_ignore_ascii_case("string") =>
            {
                let text = cursor.read_element_text(&name);
                if let Some(key) = pending_key.take() {
                    let lower = key.to_ascii_lowercase();
                    if lower == "red component"
                        || lower == "green component"
                        || lower == "blue component"
                    {
                        let parsed = text.trim().parse::<f64>().map_err(|_| {
                            ThemeError::Validation(format!(
                                "invalid numeric color component '{text}' in iTerm2 plist"
                            ))
                        })?;
                        if !parsed.is_finite() {
                            return Err(ThemeError::Validation(
                                "non-finite color component in iTerm2 plist".to_string(),
                            ));
                        }
                        if lower.starts_with("red") {
                            r = Some(parsed);
                        } else if lower.starts_with("green") {
                            g = Some(parsed);
                        } else {
                            b = Some(parsed);
                        }
                    }
                }
            }
            XmlToken::OpenTag(name) => {
                let _ = cursor.skip_element(&name);
                pending_key = None;
            }
            _ => {}
        }
    }

    match (r, g, b) {
        (Some(rv), Some(gv), Some(bv)) => Ok(Some(RgbColor::new(
            unit_f64_to_u8(rv),
            unit_f64_to_u8(gv),
            unit_f64_to_u8(bv),
        ))),
        _ => Ok(None),
    }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0.0..=1.0 so (v * 255.0).round() is within 0..=255"
)]
fn unit_f64_to_u8(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn apply_iterm2_key(scheme: &mut ImportedRawScheme, key: &str, color: RgbColor) {
    let lower = key.trim().to_ascii_lowercase();
    match lower.as_str() {
        "background color" => scheme.term_bg = Some(color),
        "foreground color" => scheme.term_fg = Some(color),
        "cursor color" => scheme.cursor = Some(color),
        "cursor text color" => scheme.cursor_text = Some(color),
        "selection color" => scheme.selection_bg = Some(color),
        "selected text color" => scheme.selection_fg = Some(color),
        "link color" | "badge color" => {
            if scheme.accent_hint.is_none() {
                scheme.accent_hint = Some(color);
            }
        }
        other => {
            if let Some(rest) = other.strip_prefix("ansi ")
                && let Some(idx_str) = rest.strip_suffix(" color")
                && let Ok(idx) = idx_str.trim().parse::<usize>()
                && idx < 16
            {
                scheme.ansi[idx] = Some(color);
            }
        }
    }
}

enum XmlToken {
    OpenTag(String),
    CloseTag(String),
    SelfClosing,
}

struct XmlCursor<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn remaining(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn next_token(&mut self) -> Option<XmlToken> {
        loop {
            let rem = self.remaining();
            let lt = rem.find('<')?;
            self.pos += lt;
            let after_lt = self.remaining();

            if after_lt.starts_with("<!--") {
                if let Some(end) = after_lt.find("-->") {
                    self.pos += end + 3;
                    continue;
                }
                self.pos = self.src.len();
                return None;
            }
            if after_lt.starts_with("<?") {
                if let Some(end) = after_lt.find("?>") {
                    self.pos += end + 2;
                    continue;
                }
                self.pos = self.src.len();
                return None;
            }
            if after_lt.starts_with("<!") {
                if let Some(end) = after_lt.find('>') {
                    self.pos += end + 1;
                    continue;
                }
                self.pos = self.src.len();
                return None;
            }

            let gt = after_lt.find('>')?;
            let inside = after_lt[1..gt].trim();
            self.pos += gt + 1;

            if let Some(close_name) = inside.strip_prefix('/') {
                let tag = close_name.split_whitespace().next().unwrap_or("");
                return Some(XmlToken::CloseTag(tag.to_string()));
            }
            if inside.ends_with('/') {
                return Some(XmlToken::SelfClosing);
            }
            let tag = inside.split_whitespace().next().unwrap_or("");
            if !tag.is_empty() {
                return Some(XmlToken::OpenTag(tag.to_string()));
            }
        }
    }

    fn read_element_text(&mut self, tag_name: &str) -> String {
        let start = self.pos;
        let rem = self.remaining();
        let needle = format!("</{tag_name}");
        // Case-insensitive search for matching closing tag.
        let lower_rem = rem.to_ascii_lowercase();
        let lower_needle = needle.to_ascii_lowercase();
        if let Some(idx) = lower_rem.find(&lower_needle) {
            let text = rem[..idx].to_string();
            let after_close = &rem[idx..];
            if let Some(gt) = after_close.find('>') {
                self.pos = start + idx + gt + 1;
            } else {
                self.pos = self.src.len();
            }
            text
        } else {
            self.pos = self.src.len();
            rem.to_string()
        }
    }

    fn skip_element(&mut self, tag_name: &str) -> usize {
        let mut depth = 1usize;
        let mut skipped = 0usize;
        while let Some(tok) = self.next_token() {
            skipped += 1;
            match tok {
                XmlToken::OpenTag(name) if name.eq_ignore_ascii_case(tag_name) => depth += 1,
                XmlToken::CloseTag(name) if name.eq_ignore_ascii_case(tag_name) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                XmlToken::SelfClosing | XmlToken::OpenTag(_) | XmlToken::CloseTag(_) => {}
            }
        }
        skipped
    }
}

fn unescape_xml(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

// ============================================================================
// 2. Alacritty TOML
// ============================================================================

fn parse_alacritty_toml(input: &str) -> Result<ImportedRawScheme, ThemeError> {
    const ANSI_NAMES: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];

    let parsed: toml::Value = toml::from_str(input)?;
    let root = parsed
        .as_table()
        .ok_or_else(|| ThemeError::Validation("Alacritty TOML root must be a table".to_string()))?;

    let mut scheme = ImportedRawScheme {
        name: root
            .get("name")
            .and_then(toml::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| extract_comment_name(input)),
        ..ImportedRawScheme::default()
    };

    let colors = root
        .get("colors")
        .and_then(toml::Value::as_table)
        .unwrap_or(root);

    if let Some(primary) = colors.get("primary").and_then(toml::Value::as_table) {
        if let Some(bg) = primary.get("background").and_then(toml::Value::as_str) {
            scheme.term_bg = Some(parse_community_color(bg).ok_or_else(|| {
                ThemeError::Validation(format!("invalid Alacritty primary.background '{bg}'"))
            })?);
        }
        if let Some(fg) = primary.get("foreground").and_then(toml::Value::as_str) {
            scheme.term_fg = Some(parse_community_color(fg).ok_or_else(|| {
                ThemeError::Validation(format!("invalid Alacritty primary.foreground '{fg}'"))
            })?);
        }
        if let Some(dim) = primary.get("dim_foreground").and_then(toml::Value::as_str) {
            scheme.muted_hint = parse_community_color(dim);
        }
    }

    let term_bg = scheme.term_bg.ok_or_else(|| {
        ThemeError::Validation("Alacritty TOML missing [colors.primary].background".to_string())
    })?;
    let term_fg = scheme.term_fg.ok_or_else(|| {
        ThemeError::Validation("Alacritty TOML missing [colors.primary].foreground".to_string())
    })?;

    let resolve_cell_or_color = |raw: &str| -> Option<RgbColor> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("cellbackground") {
            Some(term_bg)
        } else if trimmed.eq_ignore_ascii_case("cellforeground") {
            Some(term_fg)
        } else {
            parse_community_color(trimmed)
        }
    };

    if let Some(cursor) = colors.get("cursor").and_then(toml::Value::as_table) {
        if let Some(c) = cursor.get("cursor").and_then(toml::Value::as_str) {
            scheme.cursor = resolve_cell_or_color(c);
        }
        if let Some(t) = cursor.get("text").and_then(toml::Value::as_str) {
            scheme.cursor_text = resolve_cell_or_color(t);
        }
    }

    if let Some(selection) = colors.get("selection").and_then(toml::Value::as_table) {
        if let Some(bg) = selection.get("background").and_then(toml::Value::as_str) {
            scheme.selection_bg = resolve_cell_or_color(bg);
        }
        if let Some(fg) = selection.get("text").and_then(toml::Value::as_str) {
            scheme.selection_fg = resolve_cell_or_color(fg);
        }
    }

    if let Some(normal) = colors.get("normal").and_then(toml::Value::as_table) {
        for (idx, name) in ANSI_NAMES.iter().enumerate() {
            if let Some(raw) = normal.get(*name).and_then(toml::Value::as_str) {
                scheme.ansi[idx] = Some(parse_community_color(raw).ok_or_else(|| {
                    ThemeError::Validation(format!("invalid Alacritty normal.{name} '{raw}'"))
                })?);
            }
        }
    }

    if let Some(bright) = colors.get("bright").and_then(toml::Value::as_table) {
        for (idx, name) in ANSI_NAMES.iter().enumerate() {
            if let Some(raw) = bright.get(*name).and_then(toml::Value::as_str) {
                scheme.ansi[idx + 8] = Some(parse_community_color(raw).ok_or_else(|| {
                    ThemeError::Validation(format!("invalid Alacritty bright.{name} '{raw}'"))
                })?);
            }
        }
    }

    Ok(scheme)
}

// ============================================================================
// 3. Kitty `.conf`
// ============================================================================

fn looks_like_kitty_conf(input: &str) -> bool {
    let mut hits = 0usize;
    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(val) = parts.next() else {
            continue;
        };
        if key.contains('=') || key.ends_with(':') || val == "=" {
            continue;
        }
        let lower = key.to_ascii_lowercase();
        let is_kitty_key = matches!(
            lower.as_str(),
            "foreground"
                | "background"
                | "cursor"
                | "cursor_text_color"
                | "selection_foreground"
                | "selection_background"
                | "active_tab_background"
                | "url_color"
        ) || lower
            .strip_prefix("color")
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| n < 16);
        if is_kitty_key {
            hits += 1;
            if hits >= 2 {
                return true;
            }
        }
    }
    false
}

fn parse_kitty_conf(input: &str) -> Result<ImportedRawScheme, ThemeError> {
    let mut scheme = ImportedRawScheme {
        name: extract_comment_name(input),
        ..ImportedRawScheme::default()
    };
    let mut cursor_text_is_bg = false;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(val) = parts.next() else {
            continue;
        };
        if key.contains('=') || val == "=" {
            continue;
        }
        let lower_key = key.to_ascii_lowercase();
        match lower_key.as_str() {
            "background" => {
                scheme.term_bg = Some(parse_community_color(val).ok_or_else(|| {
                    ThemeError::Validation(format!("invalid Kitty background '{val}'"))
                })?);
            }
            "foreground" => {
                scheme.term_fg = Some(parse_community_color(val).ok_or_else(|| {
                    ThemeError::Validation(format!("invalid Kitty foreground '{val}'"))
                })?);
            }
            "cursor" => {
                if !val.eq_ignore_ascii_case("none") {
                    scheme.cursor = parse_community_color(val);
                }
            }
            "cursor_text_color" => {
                if val.eq_ignore_ascii_case("background") {
                    cursor_text_is_bg = true;
                } else if !val.eq_ignore_ascii_case("none") {
                    scheme.cursor_text = parse_community_color(val);
                }
            }
            "selection_background" => {
                if !val.eq_ignore_ascii_case("none") {
                    scheme.selection_bg = parse_community_color(val);
                }
            }
            "selection_foreground" => {
                if !val.eq_ignore_ascii_case("none") {
                    scheme.selection_fg = parse_community_color(val);
                }
            }
            "url_color" | "active_tab_background" => {
                if scheme.accent_hint.is_none() {
                    scheme.accent_hint = parse_community_color(val);
                }
            }
            other => {
                if let Some(idx_str) = other.strip_prefix("color")
                    && let Ok(idx) = idx_str.parse::<usize>()
                    && idx < 16
                {
                    scheme.ansi[idx] = Some(parse_community_color(val).ok_or_else(|| {
                        ThemeError::Validation(format!("invalid Kitty {other} '{val}'"))
                    })?);
                }
            }
        }
    }

    if cursor_text_is_bg {
        scheme.cursor_text = scheme.term_bg;
    }

    if scheme.term_bg.is_none() || scheme.term_fg.is_none() {
        return Err(ThemeError::Validation(
            "Kitty .conf must define foreground and background colors".to_string(),
        ));
    }

    Ok(scheme)
}

// ============================================================================
// 4. Base16 YAML (pure Rust line parser)
// ============================================================================

fn looks_like_base16_yaml(input: &str) -> bool {
    let mut base_keys = 0usize;
    for raw_line in input.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, _)) = trimmed.split_once(':') {
            let key = k.trim().trim_matches(|c| c == '"' || c == '\'');
            if parse_base16_slot_index(key).is_some() {
                base_keys += 1;
                if base_keys >= 2 {
                    return true;
                }
            }
        }
    }
    false
}

fn parse_base16_slot_index(key: &str) -> Option<usize> {
    let lower = key.to_ascii_lowercase();
    let hex = lower.strip_prefix("base")?;
    if hex.len() != 2 {
        return None;
    }
    let idx = usize::from_str_radix(hex, 16).ok()?;
    (idx < 16).then_some(idx)
}

fn parse_yaml_scalar_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Quoted value: extract up to matching closing quote, ignoring trailing `# comments`.
    let first = trimmed.as_bytes()[0];
    if first == b'"' || first == b'\'' {
        let quote = first as char;
        let mut out = String::new();
        let mut escaped = false;
        for ch in trimmed[1..].chars() {
            if escaped {
                out.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' && quote == '"' {
                escaped = true;
                continue;
            }
            if ch == quote {
                break;
            }
            out.push(ch);
        }
        return out.trim().to_string();
    }

    // Unquoted value: strip inline comment only when `#` follows whitespace
    // (preserving leading `#RRGGBB` hex colors!).
    let mut prev_ws = false;
    let mut cut = trimmed.len();
    for (idx, ch) in trimmed.char_indices() {
        if ch == '#' && prev_ws {
            cut = idx;
            break;
        }
        prev_ws = ch.is_whitespace();
    }
    trimmed[..cut].trim().to_string()
}

fn parse_base16_yaml(input: &str) -> Result<ImportedRawScheme, ThemeError> {
    let mut name: Option<String> = None;
    let mut slots: [Option<RgbColor>; 16] = [None; 16];

    for raw_line in input.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let Some((raw_k, raw_v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_k
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_ascii_lowercase();
        let val = parse_yaml_scalar_value(raw_v);
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "scheme" | "name" => {
                if name.is_none() {
                    name = Some(val);
                }
            }
            other => {
                if let Some(idx) = parse_base16_slot_index(other) {
                    let color = parse_community_color(&val).ok_or_else(|| {
                        ThemeError::Validation(format!("invalid Base16 {other} hex '{val}'"))
                    })?;
                    slots[idx] = Some(color);
                }
            }
        }
    }

    let base00 = slots[0x00].ok_or_else(|| {
        ThemeError::Validation("Base16 YAML is missing required base00 color".to_string())
    })?;
    let base05 = slots[0x05].ok_or_else(|| {
        ThemeError::Validation("Base16 YAML is missing required base05 color".to_string())
    })?;

    let base01 = slots[0x01];
    let base02 = slots[0x02];
    let base03 = slots[0x03];
    let base04 = slots[0x04];
    let base07 = slots[0x07].or(slots[0x06]).or(Some(base05));
    let base08 = slots[0x08];
    let base09 = slots[0x09];
    let base0a = slots[0x0A];
    let base0b = slots[0x0B];
    let base0c = slots[0x0C];
    let base0d = slots[0x0D];
    let base0e = slots[0x0E];

    let mut scheme = ImportedRawScheme {
        name,
        term_bg: Some(base00),
        term_fg: Some(base05),
        cursor: Some(base05),
        cursor_text: Some(base00),
        selection_bg: base02,
        selection_fg: Some(base05),
        surface_hint: base01,
        elevated_hint: base02,
        muted_hint: base04.or(base03),
        accent_hint: base0d,
        success_hint: base0b,
        warning_hint: base0a.or(base09),
        danger_hint: base08,
        ansi: [None; 16],
    };

    // Standard Base16 16-color ANSI terminal mapping.
    scheme.ansi[0] = Some(base00);
    scheme.ansi[1] = base08;
    scheme.ansi[2] = base0b;
    scheme.ansi[3] = base0a;
    scheme.ansi[4] = base0d;
    scheme.ansi[5] = base0e;
    scheme.ansi[6] = base0c;
    scheme.ansi[7] = Some(base05);
    scheme.ansi[8] = base03.or(base02);
    scheme.ansi[9] = base08;
    scheme.ansi[10] = base0b;
    scheme.ansi[11] = base0a;
    scheme.ansi[12] = base0d;
    scheme.ansi[13] = base0e;
    scheme.ansi[14] = base0c;
    scheme.ansi[15] = base07;

    Ok(scheme)
}

// ============================================================================
// 5. Windows Terminal JSON
// ============================================================================

fn parse_windows_terminal_json(input: &str) -> Result<ImportedRawScheme, ThemeError> {
    let root: JsonValue = serde_json::from_str(input)?;
    let obj = if let Some(arr) = root.as_array() {
        arr.first().and_then(JsonValue::as_object)
    } else if let Some(map) = root.as_object() {
        if let Some(schemes) = map.get("schemes").and_then(JsonValue::as_array) {
            schemes.first().and_then(JsonValue::as_object)
        } else {
            Some(map)
        }
    } else {
        None
    }
    .ok_or_else(|| {
        ThemeError::Validation(
            "Windows Terminal JSON must contain a color scheme object".to_string(),
        )
    })?;

    // Case-insensitive lookup map for resilience against camelCase/snake_case variants.
    let lower_map: HashMap<String, &str> = obj
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.to_ascii_lowercase(), s)))
        .collect();

    let parse_opt = |keys: &[&str]| -> Result<Option<RgbColor>, ThemeError> {
        for &k in keys {
            if let Some(&raw) = lower_map.get(k) {
                let color = parse_community_color(raw).ok_or_else(|| {
                    ThemeError::Validation(format!(
                        "invalid Windows Terminal color '{raw}' for '{k}'"
                    ))
                })?;
                return Ok(Some(color));
            }
        }
        Ok(None)
    };

    let mut scheme = ImportedRawScheme {
        name: lower_map
            .get("name")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        term_bg: parse_opt(&["background"])?,
        term_fg: parse_opt(&["foreground"])?,
        cursor: parse_opt(&["cursorcolor", "cursor_color", "cursor"])?,
        selection_bg: parse_opt(&["selectionbackground", "selection_background"])?,
        ..ImportedRawScheme::default()
    };

    if scheme.term_bg.is_none() || scheme.term_fg.is_none() {
        return Err(ThemeError::Validation(
            "Windows Terminal JSON must define 'background' and 'foreground'".to_string(),
        ));
    }

    let ansi_keys: [&[&str]; 16] = [
        &["black"],
        &["red"],
        &["green"],
        &["yellow"],
        &["blue"],
        &["purple", "magenta"],
        &["cyan"],
        &["white"],
        &["brightblack", "bright_black"],
        &["brightred", "bright_red"],
        &["brightgreen", "bright_green"],
        &["brightyellow", "bright_yellow"],
        &["brightblue", "bright_blue"],
        &[
            "brightpurple",
            "brightmagenta",
            "bright_purple",
            "bright_magenta",
        ],
        &["brightcyan", "bright_cyan"],
        &["brightwhite", "bright_white"],
    ];

    for (idx, keys) in ansi_keys.iter().enumerate() {
        scheme.ansi[idx] = parse_opt(keys)?;
    }

    Ok(scheme)
}

fn extract_comment_name(input: &str) -> Option<String> {
    for line in input.lines().take(12) {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('#') else {
            continue;
        };
        let rest = rest.trim_start_matches('#').trim();
        if let Some((k, v)) = rest.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            if matches!(kl.as_str(), "name" | "theme" | "scheme" | "title") {
                let cleaned = v.trim().trim_matches(|c| c == '"' || c == '\'');
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
        }
    }
    None
}

// ============================================================================
// Harmonious UI Chrome Derivation & WCAG 2.1 Contrast Verification / Adjustment
// ============================================================================

fn build_community_report(
    raw: &ImportedRawScheme,
    detected_format: ThemeImportFormat,
    fallback_name: Option<&str>,
) -> Result<ThemeImportReport, ThemeError> {
    let term_bg = raw.term_bg.ok_or_else(|| {
        ThemeError::Validation("imported theme is missing background color".to_string())
    })?;
    let term_fg = raw.term_fg.ok_or_else(|| {
        ThemeError::Validation("imported theme is missing foreground color".to_string())
    })?;

    let is_light = term_bg.relative_luminance() > 0.40;
    let defaults = if is_light {
        ThemePalette::core_light_default()
    } else {
        ThemePalette::core_default()
    };
    let default_ansi = defaults.ansi.as_array();

    let mut ansi_arr = [RgbColor::BLACK; 16];
    for idx in 0..16 {
        ansi_arr[idx] = raw.ansi[idx].unwrap_or(default_ansi[idx]);
    }
    let ansi = AnsiPalette::from_array(ansi_arr);

    let bg = term_bg;
    let surface = derive_surface(bg, raw.surface_hint, is_light);
    let elevated = derive_elevated(bg, surface, raw.elevated_hint, is_light);
    let border = derive_border(surface, term_fg, is_light);

    let mut adjusted_slots = Vec::new();
    let chrome_bgs = [bg, surface, elevated];
    let primary_bgs = [bg, surface];

    let (text, text_adj) = ensure_wcag_contrast(term_fg, &chrome_bgs, WCAG_AA_MIN_RATIO, is_light);
    if text_adj {
        adjusted_slots.push("text");
    }

    let muted_seed = raw
        .muted_hint
        .unwrap_or_else(|| surface.lerp(text, if is_light { 0.62 } else { 0.60 }));
    let (text_muted, muted_adj) =
        ensure_wcag_contrast(muted_seed, &primary_bgs, WCAG_AA_MIN_RATIO, is_light);
    if muted_adj {
        adjusted_slots.push("text_muted");
    }

    let accent_seed = raw
        .accent_hint
        .or_else(|| pick_vibrant_accent(&ansi))
        .unwrap_or(defaults.colors.accent);
    let (accent, accent_adj) =
        ensure_wcag_contrast(accent_seed, &primary_bgs, WCAG_AA_MIN_RATIO, is_light);
    if accent_adj {
        adjusted_slots.push("accent");
    }

    let success_seed = raw.success_hint.unwrap_or(ansi.green);
    let (success, success_adj) =
        ensure_wcag_contrast(success_seed, &primary_bgs, WCAG_AA_MIN_RATIO, is_light);
    if success_adj {
        adjusted_slots.push("success");
    }

    let warning_seed = raw.warning_hint.unwrap_or(ansi.yellow);
    let (warning, warning_adj) =
        ensure_wcag_contrast(warning_seed, &primary_bgs, WCAG_AA_MIN_RATIO, is_light);
    if warning_adj {
        adjusted_slots.push("warning");
    }

    let danger_seed = raw.danger_hint.unwrap_or(ansi.red);
    let (danger, danger_adj) =
        ensure_wcag_contrast(danger_seed, &primary_bgs, WCAG_AA_MIN_RATIO, is_light);
    if danger_adj {
        adjusted_slots.push("danger");
    }

    let cursor = raw.cursor.unwrap_or(term_fg);
    let cursor_text = raw.cursor_text.unwrap_or_else(|| {
        if contrast_ratio(term_bg, cursor) >= WCAG_AA_MIN_RATIO {
            term_bg
        } else {
            best_contrast_text(cursor)
        }
    });

    let selection_bg = match raw.selection_bg {
        Some(sel) if sel != term_bg => sel,
        _ => term_bg.lerp(accent, if is_light { 0.24 } else { 0.30 }),
    };
    let selection_fg = match raw.selection_fg {
        Some(fg) if contrast_ratio(fg, selection_bg) >= WCAG_AA_MIN_RATIO => fg,
        _ => {
            if contrast_ratio(term_fg, selection_bg) >= WCAG_AA_MIN_RATIO {
                term_fg
            } else {
                best_contrast_text(selection_bg)
            }
        }
    };

    let display_name = raw
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| fallback_name.map(str::trim).filter(|s| !s.is_empty()))
        .map_or_else(
            || format!("Imported {}", detected_format.short_label()),
            ToString::to_string,
        );
    let id = slugify_theme_id(&display_name);

    let palette = ThemePalette {
        id,
        name: display_name,
        is_light,
        high_contrast: false,
        builtin: false,
        default_window_opacity: if is_light { 0.88 } else { 0.84 },
        default_chrome_opacity: if is_light { 0.86 } else { 0.80 },
        colors: ThemeColors {
            bg,
            surface,
            elevated,
            border,
            text,
            text_muted,
            accent,
            success,
            warning,
            danger,
            term_bg,
            term_fg,
            cursor,
            cursor_text,
            selection_bg,
            selection_fg,
        },
        ansi,
    }
    .clamped();

    palette.validate().map_err(ThemeError::Validation)?;

    let terminal_contrast = palette.terminal_contrast_ratio();
    let ui_contrast = palette.ui_contrast_ratio();
    let mut warnings = Vec::new();
    let mut contrast_warnings = Vec::new();

    if terminal_contrast < WCAG_AA_MIN_RATIO {
        warnings.push(ContrastWarningKind::LowTerminalContrast {
            ratio: terminal_contrast,
        });
        contrast_warnings.push(format!(
            "Terminal foreground/background contrast ({terminal_contrast:.1}:1) is below WCAG 2.1 AA (4.5:1)"
        ));
    }
    if ui_contrast < WCAG_AA_MIN_RATIO {
        warnings.push(ContrastWarningKind::LowUiContrast { ratio: ui_contrast });
        contrast_warnings.push(format!(
            "UI text contrast ({ui_contrast:.1}:1) is below WCAG 2.1 AA (4.5:1)"
        ));
    }

    Ok(ThemeImportReport {
        palette,
        detected_format,
        adjusted_slots,
        warnings,
        contrast_warnings,
        terminal_contrast,
        ui_contrast,
    })
}

fn derive_surface(bg: RgbColor, hint: Option<RgbColor>, is_light: bool) -> RgbColor {
    if let Some(h) = hint {
        let same_polarity = (h.relative_luminance() > 0.40) == is_light;
        if same_polarity && h != bg && contrast_ratio(h, bg) < 2.2 {
            return h;
        }
    }
    let (h, s, l) = rgb_to_hsl(bg);
    if is_light {
        let next_l = (l - 0.035).clamp(0.76, 0.94);
        hsl_to_rgb(h, (s * 0.9).clamp(0.0, 0.45), next_l)
    } else {
        let next_l = (l + 0.035).clamp(0.045, 0.24);
        hsl_to_rgb(h, (s * 0.95).clamp(0.0, 0.55), next_l)
    }
}

fn derive_elevated(
    bg: RgbColor,
    surface: RgbColor,
    hint: Option<RgbColor>,
    is_light: bool,
) -> RgbColor {
    if let Some(h) = hint {
        let same_polarity = (h.relative_luminance() > 0.40) == is_light;
        if same_polarity && h != bg && h != surface && contrast_ratio(h, bg) < 2.6 {
            return h;
        }
    }
    let (h, s, l) = rgb_to_hsl(surface);
    if is_light {
        if bg.relative_luminance() > 0.92 {
            let next_l = (l - 0.03).clamp(0.72, 0.91);
            hsl_to_rgb(h, (s * 0.85).clamp(0.0, 0.40), next_l)
        } else {
            surface.lerp(RgbColor::WHITE, 0.65)
        }
    } else {
        let next_l = (l + 0.055).clamp(0.09, 0.30);
        hsl_to_rgb(h, (s * 0.9).clamp(0.0, 0.55), next_l)
    }
}

fn derive_border(surface: RgbColor, fg: RgbColor, is_light: bool) -> RgbColor {
    let mut t = if is_light { 0.18 } else { 0.22 };
    let mut candidate = surface.lerp(fg, t);
    while contrast_ratio(candidate, surface) < BORDER_MIN_CONTRAST && t < 0.55 {
        t += 0.06;
        candidate = surface.lerp(fg, t);
    }
    candidate
}

fn pick_vibrant_accent(ansi: &AnsiPalette) -> Option<RgbColor> {
    let candidates = [
        ansi.blue,
        ansi.bright_blue,
        ansi.cyan,
        ansi.magenta,
        ansi.green,
    ];
    candidates.into_iter().find(|&c| {
        let (_, s, _) = rgb_to_hsl(c);
        s >= 0.20
    })
}

/// Ensures `color` meets at least `min_ratio` WCAG 2.1 contrast against every background in
/// `backgrounds` by adjusting HSL lightness (preserving hue) and falling back to high-contrast
/// ink blending only if hue-preserving adjustment cannot reach the threshold.
///
/// Returns `(color, was_adjusted)`.
pub fn ensure_wcag_contrast(
    color: RgbColor,
    backgrounds: &[RgbColor],
    min_ratio: f32,
    is_light: bool,
) -> (RgbColor, bool) {
    let meets = |c: RgbColor| {
        backgrounds
            .iter()
            .all(|&bg| contrast_ratio(c, bg) >= min_ratio)
    };
    if meets(color) {
        return (color, false);
    }

    let (h, s, l) = rgb_to_hsl(color);
    let target_l = if is_light { 0.0_f32 } else { 1.0_f32 };

    // Try progressively preserving saturation while moving lightness toward the contrasting pole.
    for sat_scale in [1.0_f32, 0.75, 0.45, 0.15, 0.0] {
        let try_s = (s * sat_scale).clamp(0.0, 1.0);
        let pole = hsl_to_rgb(h, try_s, target_l);
        if !meets(pole) {
            continue;
        }
        // Binary search between original `l` and `target_l` for minimal perceptual shift.
        let mut lo = l;
        let mut hi = target_l;
        for _ in 0..22 {
            let mid = f32::midpoint(lo, hi);
            let cand = hsl_to_rgb(h, try_s, mid);
            if meets(cand) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let best = hsl_to_rgb(h, try_s, hi);
        if meets(best) {
            return (best, true);
        }
    }

    let fallback = if is_light {
        RgbColor::BLACK
    } else {
        RgbColor::WHITE
    };
    (fallback, true)
}
