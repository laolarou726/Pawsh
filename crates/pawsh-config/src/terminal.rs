use pawsh_core::CursorShape;
use serde::{Deserialize, Serialize};

/// Cursor rendering style configured in [`TerminalSettings`].
pub type CursorStyle = CursorShape;

/// Core terminal typography, cursor, scrollback, and emulation preferences.
///
/// Always active in Core even when every plugin is disabled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    /// Primary font family (index `0` of [`Self::font_chain`]).
    pub font_family: String,
    /// Ordered secondary fallback fonts checked after [`Self::font_family`].
    #[serde(default = "default_font_fallbacks")]
    pub font_fallbacks: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub scrollback_lines: usize,
    pub default_shell: Option<String>,
    pub copy_on_select: bool,
    pub visual_bell: bool,
    pub bold_as_bright: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: default_font_family(),
            font_fallbacks: default_font_fallbacks(),
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            scrollback_lines: Self::DEFAULT_SCROLLBACK_LINES,
            default_shell: None,
            copy_on_select: false,
            visual_bell: true,
            bold_as_bright: true,
        }
    }
}

impl TerminalSettings {
    pub const MIN_FONT_SIZE: f32 = 9.0;
    pub const MAX_FONT_SIZE: f32 = 32.0;
    pub const DEFAULT_FONT_SIZE: f32 = 13.5;

    pub const MIN_LINE_HEIGHT: f32 = 1.00;
    pub const MAX_LINE_HEIGHT: f32 = 1.80;
    pub const DEFAULT_LINE_HEIGHT: f32 = 1.28;

    pub const MIN_SCROLLBACK_LINES: usize = 500;
    pub const MAX_SCROLLBACK_LINES: usize = 250_000;
    pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;

    /// Curated icon / Nerd Font presets for glyph-rich terminal prompts.
    pub const ICON_FONT_PRESETS: &'static [&'static str] = &[
        "Symbols Nerd Font Mono",
        "JetBrainsMono Nerd Font",
        "MesloLGS NF",
        "FiraCode Nerd Font",
        "Hack Nerd Font",
    ];

    /// Curated English / Latin monospace font presets.
    pub const ENGLISH_MONO_PRESETS: &'static [&'static str] = &[
        "JetBrains Mono",
        "SF Mono",
        "Menlo",
        "Fira Code",
        "Cascadia Code",
        "Geist Mono",
        "IBM Plex Mono",
        "Consolas",
    ];

    /// Curated Chinese / CJK fallback font presets.
    pub const CJK_FONT_PRESETS: &'static [&'static str] = &[
        "PingFang SC",
        "Hiragino Sans GB",
        "Sarasa Mono SC",
        "Noto Sans Mono CJK SC",
        "Microsoft YaHei",
        "LXGW WenKai Mono",
    ];

    /// Curated monospace font choices presented in the Terminal settings tab.
    pub const RECOMMENDED_FONTS: &'static [&'static str] = &[
        "JetBrains Mono",
        "SF Mono",
        "Cascadia Mono",
        "Fira Code",
        "Menlo",
        "Consolas",
    ];

    pub fn default_font_family() -> String {
        default_font_family()
    }

    pub fn default_font_fallbacks() -> Vec<String> {
        default_font_fallbacks()
    }

    /// Returns the ordered, trimmed, case-insensitively deduplicated font priority chain
    /// `[font_family, ...font_fallbacks]`. Always contains at least one font.
    pub fn font_chain(&self) -> Vec<String> {
        let mut raw = Vec::with_capacity(1 + self.font_fallbacks.len());
        raw.push(self.font_family.clone());
        raw.extend(self.font_fallbacks.iter().cloned());
        let cleaned = normalize_font_list(raw);
        if cleaned.is_empty() {
            vec![default_font_family()]
        } else {
            cleaned
        }
    }

    /// Replaces the entire ordered font priority chain (`index 0` becomes `font_family`).
    pub fn set_font_chain(&mut self, chain: Vec<String>) {
        let cleaned = normalize_font_list(chain);
        let mut iter = cleaned.into_iter();
        if let Some(primary) = iter.next() {
            self.font_family = primary;
            self.font_fallbacks = iter.collect();
        } else {
            self.font_family = default_font_family();
            self.font_fallbacks.clear();
        }
    }

    pub fn add_font_fallback(&mut self, family: impl Into<String>) -> bool {
        let trimmed = family.into().trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        let mut chain = self.font_chain();
        if chain
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&trimmed))
        {
            return false;
        }
        chain.push(trimmed);
        self.set_font_chain(chain);
        true
    }

    pub fn insert_font_at(&mut self, index: usize, family: impl Into<String>) -> bool {
        let trimmed = family.into().trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        let mut chain = self.font_chain();
        if chain
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&trimmed))
        {
            return false;
        }
        let pos = index.min(chain.len());
        chain.insert(pos, trimmed);
        self.set_font_chain(chain);
        true
    }

    pub fn remove_font_at(&mut self, index: usize) -> bool {
        let mut chain = self.font_chain();
        if chain.len() <= 1 || index >= chain.len() {
            return false;
        }
        chain.remove(index);
        self.set_font_chain(chain);
        true
    }

    pub fn move_font(&mut self, from: usize, to: usize) -> bool {
        let mut chain = self.font_chain();
        if from >= chain.len() || to >= chain.len() || from == to {
            return false;
        }
        let item = chain.remove(from);
        chain.insert(to, item);
        self.set_font_chain(chain);
        true
    }

    pub fn reset_font_chain(&mut self) {
        self.font_family = default_font_family();
        self.font_fallbacks = default_font_fallbacks();
    }

    pub fn clamped(&self) -> Self {
        let chain = self.font_chain();
        let mut chain_iter = chain.into_iter();
        let font_family = chain_iter.next().unwrap_or_else(default_font_family);
        let font_fallbacks: Vec<String> = chain_iter.collect();
        let default_shell = self
            .default_shell
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        Self {
            font_family,
            font_fallbacks,
            font_size: clamp_finite(
                self.font_size,
                Self::DEFAULT_FONT_SIZE,
                Self::MIN_FONT_SIZE,
                Self::MAX_FONT_SIZE,
            ),
            line_height: clamp_finite(
                self.line_height,
                Self::DEFAULT_LINE_HEIGHT,
                Self::MIN_LINE_HEIGHT,
                Self::MAX_LINE_HEIGHT,
            ),
            cursor_style: self.cursor_style,
            cursor_blink: self.cursor_blink,
            scrollback_lines: self
                .scrollback_lines
                .clamp(Self::MIN_SCROLLBACK_LINES, Self::MAX_SCROLLBACK_LINES),
            default_shell,
            copy_on_select: self.copy_on_select,
            visual_bell: self.visual_bell,
            bold_as_bright: self.bold_as_bright,
        }
    }
}

/// Platform-appropriate primary monospace font family.
pub fn default_font_family() -> String {
    #[cfg(target_os = "macos")]
    {
        "JetBrains Mono".to_string()
    }
    #[cfg(target_os = "windows")]
    {
        "Cascadia Code".to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "JetBrains Mono".to_string()
    }
}

/// Platform-appropriate ordered secondary fallback font chain covering Nerd/Icon,
/// system monospace, CJK, and color emoji glyphs.
pub fn default_font_fallbacks() -> Vec<String> {
    #[cfg(target_os = "macos")]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "SF Mono",
        "Menlo",
        "PingFang SC",
        "Hiragino Sans GB",
        "Apple Color Emoji",
    ];
    #[cfg(target_os = "windows")]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "Consolas",
        "Microsoft YaHei",
        "Segoe UI Emoji",
    ];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "DejaVu Sans Mono",
        "Noto Sans Mono CJK SC",
        "Noto Color Emoji",
    ];
    defaults.iter().map(|s| (*s).to_string()).collect()
}

fn normalize_font_list(entries: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(entries.len());
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[inline]
fn clamp_finite(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_chain_operations_dedup_reorder_and_protect_last_font() {
        let mut settings = TerminalSettings::default();
        settings.set_font_chain(vec![
            "Symbols Nerd Font Mono".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        assert_eq!(settings.font_family, "Symbols Nerd Font Mono");
        assert!(!settings.add_font_fallback("jetbrains mono"));
        assert!(settings.move_font(2, 1));
        assert_eq!(
            settings.font_chain(),
            vec![
                "Symbols Nerd Font Mono".to_string(),
                "PingFang SC".to_string(),
                "JetBrains Mono".to_string(),
            ]
        );
        assert!(settings.remove_font_at(0));
        assert!(settings.remove_font_at(0));
        assert!(!settings.remove_font_at(0)); // protects last remaining font
    }
}
