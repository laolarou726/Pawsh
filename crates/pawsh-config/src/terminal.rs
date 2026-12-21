use pawsh_core::{CursorBlinkStyle, CursorShape};
use serde::{Deserialize, Deserializer, Serialize};

/// Cursor rendering style configured in [`TerminalSettings`].
pub type CursorStyle = CursorShape;

/// Action taken when right-clicking inside a terminal pane (when terminal mouse reporting
/// is inactive or bypassed by holding `Shift`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightClickAction {
    /// Show the terminal context menu (Copy, Paste, Select All, Find, Clear).
    #[default]
    ContextMenu,
    /// Copy active selection (and clear it) when non-empty; otherwise paste clipboard.
    QuickCopyPaste,
    /// Always paste clipboard on right-click.
    Paste,
}

/// Core terminal typography, cursor, scrollback, and emulation preferences.
///
/// Always active in Core even when every plugin is disabled.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TerminalSettings {
    /// Primary font family (index `0` of [`Self::font_chain`]).
    pub font_family: String,
    /// Ordered secondary fallback fonts checked after [`Self::font_family`].
    pub font_fallbacks: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_style: CursorStyle,
    /// Legacy boolean blink toggle kept automatically synchronized with [`Self::cursor_blink_style`].
    pub cursor_blink: bool,
    /// Configurable cursor animation curve (`solid`, `step_blink`, `smooth_fade`, `pulse`).
    pub cursor_blink_style: CursorBlinkStyle,
    /// Cursor blink half-period in milliseconds (`200..=1500`, default `530`).
    pub cursor_blink_rate_ms: u32,
    pub scrollback_lines: usize,
    pub default_shell: Option<String>,
    pub default_profile: Option<String>,
    pub copy_on_select: bool,
    /// On Windows/Linux, `Ctrl+C` copies & clears selection when text is selected, and sends
    /// `SIGINT` (`0x03`) when no text is selected.
    pub smart_ctrl_c: bool,
    /// On Windows/Linux, `Ctrl+V` pastes clipboard when not in alternate-screen mode
    /// (preserving `Ctrl+V` visual-block mode inside TUIs such as `vim`/`nvim`).
    pub ctrl_v_paste: bool,
    /// Behavior when right-clicking inside a terminal pane.
    pub right_click_action: RightClickAction,
    /// Paste clipboard on middle-click when terminal mouse reporting is inactive.
    pub middle_click_paste: bool,
    /// Allow terminal applications (e.g. `tmux`, `vim` over local PTY or SSH) to write the
    /// system clipboard via OSC 52 sequences.
    pub osc52_clipboard: bool,
    /// Show the currently executing foreground command in tab, pane, and window titles.
    pub show_running_command_in_title: bool,
    pub visual_bell: bool,
    pub bold_as_bright: bool,
}

impl<'de> Deserialize<'de> for TerminalSettings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default)]
        struct RawTerminalSettings {
            font_family: String,
            #[serde(default = "default_font_fallbacks")]
            font_fallbacks: Vec<String>,
            font_size: f32,
            line_height: f32,
            cursor_style: CursorStyle,
            cursor_blink: Option<bool>,
            cursor_blink_style: Option<CursorBlinkStyle>,
            cursor_blink_rate_ms: u32,
            scrollback_lines: usize,
            default_shell: Option<String>,
            default_profile: Option<String>,
            copy_on_select: bool,
            smart_ctrl_c: bool,
            ctrl_v_paste: bool,
            right_click_action: RightClickAction,
            middle_click_paste: bool,
            osc52_clipboard: bool,
            show_running_command_in_title: bool,
            visual_bell: bool,
            bold_as_bright: bool,
        }

        impl Default for RawTerminalSettings {
            fn default() -> Self {
                let d = TerminalSettings::default();
                Self {
                    font_family: d.font_family,
                    font_fallbacks: d.font_fallbacks,
                    font_size: d.font_size,
                    line_height: d.line_height,
                    cursor_style: d.cursor_style,
                    cursor_blink: None,
                    cursor_blink_style: None,
                    cursor_blink_rate_ms: d.cursor_blink_rate_ms,
                    scrollback_lines: d.scrollback_lines,
                    default_shell: d.default_shell,
                    default_profile: d.default_profile,
                    copy_on_select: d.copy_on_select,
                    smart_ctrl_c: d.smart_ctrl_c,
                    ctrl_v_paste: d.ctrl_v_paste,
                    right_click_action: d.right_click_action,
                    middle_click_paste: d.middle_click_paste,
                    osc52_clipboard: d.osc52_clipboard,
                    show_running_command_in_title: d.show_running_command_in_title,
                    visual_bell: d.visual_bell,
                    bold_as_bright: d.bold_as_bright,
                }
            }
        }

        let raw = RawTerminalSettings::deserialize(deserializer)?;
        let (cursor_blink, cursor_blink_style) = match (raw.cursor_blink, raw.cursor_blink_style) {
            (_, Some(style)) => (style.is_blinking(), style),
            (Some(false), None) => (false, CursorBlinkStyle::Solid),
            (Some(true) | None, None) => (true, CursorBlinkStyle::StepBlink),
        };

        Ok(Self {
            font_family: raw.font_family,
            font_fallbacks: raw.font_fallbacks,
            font_size: raw.font_size,
            line_height: raw.line_height,
            cursor_style: raw.cursor_style,
            cursor_blink,
            cursor_blink_style,
            cursor_blink_rate_ms: raw.cursor_blink_rate_ms.clamp(
                TerminalSettings::MIN_CURSOR_BLINK_RATE_MS,
                TerminalSettings::MAX_CURSOR_BLINK_RATE_MS,
            ),
            scrollback_lines: raw.scrollback_lines,
            default_shell: raw.default_shell,
            default_profile: raw.default_profile,
            copy_on_select: raw.copy_on_select,
            smart_ctrl_c: raw.smart_ctrl_c,
            ctrl_v_paste: raw.ctrl_v_paste,
            right_click_action: raw.right_click_action,
            middle_click_paste: raw.middle_click_paste,
            osc52_clipboard: raw.osc52_clipboard,
            show_running_command_in_title: raw.show_running_command_in_title,
            visual_bell: raw.visual_bell,
            bold_as_bright: raw.bold_as_bright,
        })
    }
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
            cursor_blink_style: CursorBlinkStyle::StepBlink,
            cursor_blink_rate_ms: Self::DEFAULT_CURSOR_BLINK_RATE_MS,
            scrollback_lines: Self::DEFAULT_SCROLLBACK_LINES,
            default_shell: None,
            default_profile: None,
            copy_on_select: false,
            smart_ctrl_c: true,
            ctrl_v_paste: true,
            right_click_action: RightClickAction::ContextMenu,
            middle_click_paste: true,
            osc52_clipboard: true,
            show_running_command_in_title: true,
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

    pub const MIN_CURSOR_BLINK_RATE_MS: u32 = CursorBlinkStyle::MIN_PERIOD_MS;
    pub const MAX_CURSOR_BLINK_RATE_MS: u32 = CursorBlinkStyle::MAX_PERIOD_MS;
    pub const DEFAULT_CURSOR_BLINK_RATE_MS: u32 = CursorBlinkStyle::DEFAULT_PERIOD_MS;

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

    /// Updates `cursor_blink` and keeps `cursor_blink_style` synchronized.
    pub fn set_cursor_blink(&mut self, enabled: bool) {
        self.cursor_blink = enabled;
        if !enabled {
            self.cursor_blink_style = CursorBlinkStyle::Solid;
        } else if self.cursor_blink_style == CursorBlinkStyle::Solid {
            self.cursor_blink_style = CursorBlinkStyle::StepBlink;
        }
    }

    /// Updates `cursor_blink_style` and keeps legacy `cursor_blink` synchronized.
    pub fn set_cursor_blink_style(&mut self, style: CursorBlinkStyle) {
        self.cursor_blink_style = style;
        self.cursor_blink = style.is_blinking();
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
        let default_profile = self
            .default_profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let (cursor_blink, cursor_blink_style) =
            if !self.cursor_blink || self.cursor_blink_style == CursorBlinkStyle::Solid {
                (false, CursorBlinkStyle::Solid)
            } else {
                (true, self.cursor_blink_style)
            };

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
            cursor_blink,
            cursor_blink_style,
            cursor_blink_rate_ms: self.cursor_blink_rate_ms.clamp(
                Self::MIN_CURSOR_BLINK_RATE_MS,
                Self::MAX_CURSOR_BLINK_RATE_MS,
            ),
            scrollback_lines: self
                .scrollback_lines
                .clamp(Self::MIN_SCROLLBACK_LINES, Self::MAX_SCROLLBACK_LINES),
            default_shell,
            default_profile,
            copy_on_select: self.copy_on_select,
            smart_ctrl_c: self.smart_ctrl_c,
            ctrl_v_paste: self.ctrl_v_paste,
            right_click_action: self.right_click_action,
            middle_click_paste: self.middle_click_paste,
            osc52_clipboard: self.osc52_clipboard,
            show_running_command_in_title: self.show_running_command_in_title,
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
        "Sarasa Mono SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei Mono",
        "WenQuanYi Micro Hei",
        "Noto Sans Mono CJK SC",
        "Noto Sans CJK SC",
        "Droid Sans Fallback",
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

    #[test]
    fn cursor_blink_style_serde_preserves_legacy_configs_and_clamps_rate() {
        // Legacy config with only `cursor_blink = false` maps cleanly to Solid
        let legacy_off: TerminalSettings = toml::from_str("cursor_blink = false\n").unwrap();
        assert!(!legacy_off.cursor_blink);
        assert_eq!(legacy_off.cursor_blink_style, CursorBlinkStyle::Solid);
        assert_eq!(legacy_off.cursor_blink_rate_ms, 530);

        // Explicit new `cursor_blink_style = "smooth_fade"` syncs `cursor_blink = true`
        let fade: TerminalSettings = toml::from_str(
            r#"
cursor_blink = false
cursor_blink_style = "smooth_fade"
cursor_blink_rate_ms = 50
"#,
        )
        .unwrap();
        assert!(fade.cursor_blink);
        assert_eq!(fade.cursor_blink_style, CursorBlinkStyle::SmoothFade);
        assert_eq!(
            fade.cursor_blink_rate_ms,
            TerminalSettings::MIN_CURSOR_BLINK_RATE_MS
        );

        // Explicit Solid syncs `cursor_blink = false`
        let solid: TerminalSettings = toml::from_str(
            r#"
cursor_blink = true
cursor_blink_style = "solid"
cursor_blink_rate_ms = 9999
"#,
        )
        .unwrap();
        assert!(!solid.cursor_blink);
        assert_eq!(solid.cursor_blink_style, CursorBlinkStyle::Solid);
        assert_eq!(
            solid.cursor_blink_rate_ms,
            TerminalSettings::MAX_CURSOR_BLINK_RATE_MS
        );
    }

    #[test]
    fn default_profile_roundtrips_and_defaults_none_for_legacy_configs() {
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert_eq!(legacy.default_profile, None);

        let settings = TerminalSettings {
            default_profile: Some("  {61c54bbd-c2c6-5271-96e7-009a87ff44bf}  ".to_string()),
            ..Default::default()
        };
        let clamped = settings.clamped();
        assert_eq!(
            clamped.default_profile.as_deref(),
            Some("{61c54bbd-c2c6-5271-96e7-009a87ff44bf}")
        );

        let serialized = toml::to_string(&clamped).unwrap();
        let reloaded: TerminalSettings = toml::from_str(&serialized).unwrap();
        assert_eq!(reloaded.default_profile, clamped.default_profile);

        let blank = TerminalSettings {
            default_profile: Some("   ".to_string()),
            ..Default::default()
        };
        assert_eq!(blank.clamped().default_profile, None);
    }

    #[test]
    fn clipboard_settings_defaults_backward_compat_and_roundtrip() {
        // Legacy configs missing all new clipboard keys populate sensible defaults.
        let legacy: TerminalSettings = toml::from_str("copy_on_select = true\n").unwrap();
        assert!(legacy.copy_on_select);
        assert!(legacy.smart_ctrl_c);
        assert!(legacy.ctrl_v_paste);
        assert_eq!(legacy.right_click_action, RightClickAction::ContextMenu);
        assert!(legacy.middle_click_paste);
        assert!(legacy.osc52_clipboard);
        assert!(legacy.show_running_command_in_title);

        for action in [
            RightClickAction::ContextMenu,
            RightClickAction::QuickCopyPaste,
            RightClickAction::Paste,
        ] {
            let custom = TerminalSettings {
                copy_on_select: true,
                smart_ctrl_c: false,
                ctrl_v_paste: false,
                right_click_action: action,
                middle_click_paste: false,
                osc52_clipboard: false,
                show_running_command_in_title: false,
                ..Default::default()
            };
            let clamped = custom.clamped();
            let serialized = toml::to_string(&clamped).unwrap();
            let reloaded: TerminalSettings = toml::from_str(&serialized).unwrap();
            assert_eq!(reloaded, clamped);
        }
    }
}
