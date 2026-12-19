//! State model, color slot identifiers, keyboard input handling, and action API
//! for the Live Theme & Color Settings slide-over panel and quick status-bar popovers.

use super::color_math::{HslColor, hsl_to_rgb, parse_hex_lenient, rgb_to_hsl};
use gpui::{App, Keystroke, Window};
use pawsh_config::{BackdropMode, Theme};
use pawsh_core::{CursorShape, RgbColor};
use std::rc::Rc;

/// Callback invoked whenever a user interacts with any control in the Settings panel
/// or quick status-bar popovers.
pub type SettingsCallback = Rc<dyn Fn(SettingsAction, &mut Window, &mut App)>;

/// Top-level navigation tabs inside the 420px Settings slide-over panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    #[default]
    Themes,
    Colors,
    Acrylic,
    Terminal,
}

impl SettingsTab {
    pub const ALL: [Self; 4] = [Self::Themes, Self::Colors, Self::Acrylic, Self::Terminal];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Themes => "Themes",
            Self::Colors => "Colors",
            Self::Acrylic => "Acrylic",
            Self::Terminal => "Terminal",
        }
    }
}

/// Filter category for the `Themes` preset card grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeFilter {
    #[default]
    All,
    Dark,
    Light,
    Custom,
}

impl ThemeFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Dark, Self::Light, Self::Custom];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Custom => "Custom",
        }
    }

    pub fn matches(self, theme: &Theme) -> bool {
        match self {
            Self::All => true,
            Self::Dark => !theme.is_light,
            Self::Light => theme.is_light,
            Self::Custom => !theme.builtin,
        }
    }
}

/// Channel slider mode inside the inline Live Color Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorSliderMode {
    #[default]
    Rgb,
    Hsl,
}

/// Which inline text field inside the Settings panel currently receives keystrokes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsInputFocus {
    #[default]
    None,
    HexColor,
    CustomFontFamily,
}

/// Active compact popover anchored above the bottom status bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatusPopover {
    #[default]
    None,
    ThemeSwitcher,
    AcrylicQuick,
}

/// Identifies any editable color token inside a [`Theme`] (10 UI chrome + terminal core + 16 ANSI).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorSlotId {
    // 10 UI Chrome tokens
    Bg,
    Surface,
    Elevated,
    Border,
    Text,
    TextMuted,
    Accent,
    Success,
    Warning,
    Danger,

    // Terminal core tokens
    TermBg,
    TermFg,
    Cursor,
    CursorText,
    SelectionBg,
    SelectionFg,

    // 16 ANSI colors (0..=15)
    Ansi(u8),
}

impl ColorSlotId {
    pub const UI_CHROME: [Self; 10] = [
        Self::Bg,
        Self::Surface,
        Self::Elevated,
        Self::Border,
        Self::Text,
        Self::TextMuted,
        Self::Accent,
        Self::Success,
        Self::Warning,
        Self::Danger,
    ];

    pub const TERMINAL_CORE: [Self; 6] = [
        Self::TermBg,
        Self::TermFg,
        Self::Cursor,
        Self::SelectionBg,
        Self::CursorText,
        Self::SelectionFg,
    ];

    pub const ANSI_NORMAL: [Self; 8] = [
        Self::Ansi(0),
        Self::Ansi(1),
        Self::Ansi(2),
        Self::Ansi(3),
        Self::Ansi(4),
        Self::Ansi(5),
        Self::Ansi(6),
        Self::Ansi(7),
    ];

    pub const ANSI_BRIGHT: [Self; 8] = [
        Self::Ansi(8),
        Self::Ansi(9),
        Self::Ansi(10),
        Self::Ansi(11),
        Self::Ansi(12),
        Self::Ansi(13),
        Self::Ansi(14),
        Self::Ansi(15),
    ];

    /// Human-readable display label for the token.
    pub fn label(self) -> &'static str {
        match self {
            Self::Bg => "Window Base",
            Self::Surface => "Chrome Glass",
            Self::Elevated => "Elevated Surface",
            Self::Border => "Border",
            Self::Text => "Primary Text",
            Self::TextMuted => "Muted Text",
            Self::Accent => "Accent",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Danger => "Danger",
            Self::TermBg => "Terminal Bg",
            Self::TermFg => "Terminal Fg",
            Self::Cursor => "Cursor",
            Self::CursorText => "Cursor Text",
            Self::SelectionBg => "Selection Bg",
            Self::SelectionFg => "Selection Fg",
            Self::Ansi(0) => "ANSI 0 · Black",
            Self::Ansi(1) => "ANSI 1 · Red",
            Self::Ansi(2) => "ANSI 2 · Green",
            Self::Ansi(3) => "ANSI 3 · Yellow",
            Self::Ansi(4) => "ANSI 4 · Blue",
            Self::Ansi(5) => "ANSI 5 · Magenta",
            Self::Ansi(6) => "ANSI 6 · Cyan",
            Self::Ansi(7) => "ANSI 7 · White",
            Self::Ansi(8) => "ANSI 8 · Br.Black",
            Self::Ansi(9) => "ANSI 9 · Br.Red",
            Self::Ansi(10) => "ANSI 10 · Br.Green",
            Self::Ansi(11) => "ANSI 11 · Br.Yellow",
            Self::Ansi(12) => "ANSI 12 · Br.Blue",
            Self::Ansi(13) => "ANSI 13 · Br.Magenta",
            Self::Ansi(14) => "ANSI 14 · Br.Cyan",
            Self::Ansi(15) => "ANSI 15 · Br.White",
            Self::Ansi(_) => "ANSI Color",
        }
    }

    /// Compact identifier suitable for GPUI element IDs.
    pub fn id_slug(self) -> String {
        match self {
            Self::Bg => "ui-bg".to_string(),
            Self::Surface => "ui-surface".to_string(),
            Self::Elevated => "ui-elevated".to_string(),
            Self::Border => "ui-border".to_string(),
            Self::Text => "ui-text".to_string(),
            Self::TextMuted => "ui-text-muted".to_string(),
            Self::Accent => "ui-accent".to_string(),
            Self::Success => "ui-success".to_string(),
            Self::Warning => "ui-warning".to_string(),
            Self::Danger => "ui-danger".to_string(),
            Self::TermBg => "term-bg".to_string(),
            Self::TermFg => "term-fg".to_string(),
            Self::Cursor => "term-cursor".to_string(),
            Self::CursorText => "term-cursor-text".to_string(),
            Self::SelectionBg => "term-selection-bg".to_string(),
            Self::SelectionFg => "term-selection-fg".to_string(),
            Self::Ansi(i) => format!("ansi-{i}"),
        }
    }

    /// Reads this color slot's current [`RgbColor`] from a [`Theme`].
    pub fn read_from(self, theme: &Theme) -> RgbColor {
        let c = &theme.colors;
        match self {
            Self::Bg => c.bg,
            Self::Surface => c.surface,
            Self::Elevated => c.elevated,
            Self::Border => c.border,
            Self::Text => c.text,
            Self::TextMuted => c.text_muted,
            Self::Accent => c.accent,
            Self::Success => c.success,
            Self::Warning => c.warning,
            Self::Danger => c.danger,
            Self::TermBg => c.term_bg,
            Self::TermFg => c.term_fg,
            Self::Cursor => c.cursor,
            Self::CursorText => c.cursor_text,
            Self::SelectionBg => c.selection_bg,
            Self::SelectionFg => c.selection_fg,
            Self::Ansi(idx) => theme.ansi.get(idx).unwrap_or(RgbColor::BLACK),
        }
    }

    /// Writes a new [`RgbColor`] into this slot on a mutable [`Theme`].
    pub fn apply_to(self, theme: &mut Theme, color: RgbColor) {
        let c = &mut theme.colors;
        match self {
            Self::Bg => c.bg = color,
            Self::Surface => c.surface = color,
            Self::Elevated => c.elevated = color,
            Self::Border => c.border = color,
            Self::Text => c.text = color,
            Self::TextMuted => c.text_muted = color,
            Self::Accent => c.accent = color,
            Self::Success => c.success = color,
            Self::Warning => c.warning = color,
            Self::Danger => c.danger = color,
            Self::TermBg => c.term_bg = color,
            Self::TermFg => c.term_fg = color,
            Self::Cursor => c.cursor = color,
            Self::CursorText => c.cursor_text = color,
            Self::SelectionBg => c.selection_bg = color,
            Self::SelectionFg => c.selection_fg = color,
            Self::Ansi(idx) => {
                theme.ansi.set(idx, color);
            }
        }
    }

    /// Returns a paired background color for displaying a WCAG contrast badge when relevant.
    pub fn contrast_background(self, theme: &Theme) -> Option<RgbColor> {
        match self {
            Self::Text
            | Self::TextMuted
            | Self::Accent
            | Self::Success
            | Self::Warning
            | Self::Danger => Some(theme.colors.surface),
            Self::TermFg | Self::Ansi(_) => Some(theme.colors.term_bg),
            Self::SelectionFg => Some(theme.colors.selection_bg),
            Self::CursorText => Some(theme.colors.cursor),
            _ => None,
        }
    }
}

/// Complete action set emitted by the Live Settings Panel and Status Bar Popovers.
///
/// Phase 3 Integrator first calls `settings_ui.apply_local_action(&action, &active_theme)`
/// to update local UI view state (active tab, selected slot, slider mode, input focus), then
/// matches the remaining config-mutating variants to update `PawshState` + `ResolvedTheme` live.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum SettingsAction {
    /// Close the Settings slide-over panel.
    Close,
    /// Open the Settings slide-over panel directly to a specific tab (e.g. from a popover).
    OpenPanelTab(SettingsTab),
    /// Switch active tab inside the Settings panel.
    SwitchTab(SettingsTab),
    /// Change theme category filter in the Themes tab.
    SetThemeFilter(ThemeFilter),
    /// Select a color token to edit in the Colors tab inline editor.
    SelectColorSlot(ColorSlotId),
    /// Switch inline color editor between RGB and HSL sliders.
    SetColorSliderMode(ColorSliderMode),
    /// Focus or blur an inline text input (Hex color or Custom Font Family).
    SetInputFocus(SettingsInputFocus),
    /// Close any open status-bar popover.
    ClosePopover,

    // --- Theme management ---
    SelectTheme(String),
    DuplicateTheme(String),
    ResetTheme(String),
    ExportActiveTheme,
    ImportThemeFromClipboard,

    // --- Live color editing (all 10 UI + terminal core + 16 ANSI) ---
    SetThemeColor {
        slot: ColorSlotId,
        color: RgbColor,
    },

    // --- Acrylic & Appearance ---
    SetBackdropMode(BackdropMode),
    SetWindowOpacity(f32),
    SetChromeOpacity(f32),
    SetTerminalPadding(f32),
    SetFocusGlow(bool),
    SetDimUnfocusedPanes(bool),
    SetShowStatusBar(bool),

    // --- Typography, Multi-Font Fallback Chain & Terminal ---
    SetFontFamily(String),
    /// Appends a font family to the ordered fallback chain (no-op if empty or duplicate).
    AddFontFallback(String),
    /// Removes the font family at `index` in `TerminalSettings::font_chain()` (protects last entry).
    RemoveFontAt(usize),
    /// Moves a font family from `from` to `to` in `TerminalSettings::font_chain()`.
    MoveFont {
        from: usize,
        to: usize,
    },
    /// Resets `font_family` + `font_fallbacks` to OS-appropriate multi-script defaults.
    ResetFontChain,
    SetFontSize(f32),
    SetLineHeight(f32),
    SetCursorStyle(CursorShape),
    SetCursorBlink(bool),
    SetScrollbackLines(usize),
    SetBoldAsBright(bool),
}

/// Transient UI state owned by the root app for the Live Settings panel and status popovers.
#[derive(Clone, Debug)]
pub struct SettingsUiState {
    pub active_tab: SettingsTab,
    pub theme_filter: ThemeFilter,
    pub selected_slot: ColorSlotId,
    pub slider_mode: ColorSliderMode,
    pub input_focus: SettingsInputFocus,
    /// Live hex text buffer (e.g. `"#60A5FA"`).
    pub hex_input: String,
    /// Whether the current `hex_input` fails hex validation.
    pub hex_invalid: bool,
    /// Snapshot of the selected slot's color when editing began (for live Before/After preview & Revert).
    pub original_slot_color: Option<RgbColor>,
    /// Cached HSL coordinates so hue doesn't jump to 0 when saturation/lightness hits 0% or 100%.
    pub cached_hsl: HslColor,
    /// Editable custom font family text buffer in the Terminal tab (for adding to font fallback chain).
    pub font_input: String,
    /// Local toggle mirror for `bold_as_bright` (applied via `SettingsAction::SetBoldAsBright`).
    pub bold_as_bright: bool,
    /// Optional status feedback message (e.g. `"Copied Pawsh Obsidian TOML"` or import error).
    pub toast_message: Option<(String, bool)>,
    /// Currently open status-bar quick popover.
    pub active_popover: StatusPopover,
}

impl Default for SettingsUiState {
    fn default() -> Self {
        let default_color = RgbColor::from_u32(0x60A5FA);
        Self {
            active_tab: SettingsTab::Themes,
            theme_filter: ThemeFilter::All,
            selected_slot: ColorSlotId::Accent,
            slider_mode: ColorSliderMode::Rgb,
            input_focus: SettingsInputFocus::None,
            hex_input: default_color.to_hex(),
            hex_invalid: false,
            original_slot_color: Some(default_color),
            cached_hsl: rgb_to_hsl(default_color),
            font_input: String::new(),
            bold_as_bright: true,
            toast_message: None,
            active_popover: StatusPopover::None,
        }
    }
}

impl SettingsUiState {
    /// Creates a new [`SettingsUiState`] synchronized with the active theme and font family.
    pub fn synced_with(theme: &Theme, _font_family: &str) -> Self {
        let mut state = Self::default();
        state.sync_selected_slot(theme, true);
        state
    }

    /// Synchronizes `hex_input`, `cached_hsl`, and optional `original_slot_color` with `theme`.
    pub fn sync_selected_slot(&mut self, theme: &Theme, reset_original: bool) {
        let color = self.selected_slot.read_from(theme);
        self.hex_input = color.to_hex();
        self.hex_invalid = false;
        self.cached_hsl = rgb_to_hsl(color);
        if reset_original || self.original_slot_color.is_none() {
            self.original_slot_color = Some(color);
        }
    }

    /// Sets an informational or error toast message shown inside the Settings panel.
    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast_message = Some((message.into(), is_error));
    }

    /// Clears any active toast message.
    pub fn clear_toast(&mut self) {
        self.toast_message = None;
    }

    /// Applies local UI-only transitions from a [`SettingsAction`] and returns `true`
    /// if the action was purely internal UI state (already fully handled).
    pub fn apply_local_action(&mut self, action: &SettingsAction, active_theme: &Theme) -> bool {
        match action {
            SettingsAction::SwitchTab(tab) => {
                self.active_tab = *tab;
                self.input_focus = SettingsInputFocus::None;
                if *tab == SettingsTab::Colors {
                    self.sync_selected_slot(active_theme, true);
                }
                true
            }
            SettingsAction::OpenPanelTab(tab) => {
                self.active_tab = *tab;
                self.active_popover = StatusPopover::None;
                self.input_focus = SettingsInputFocus::None;
                if *tab == SettingsTab::Colors {
                    self.sync_selected_slot(active_theme, true);
                }
                false // Caller should also open ActiveModal::Settings
            }
            SettingsAction::SetThemeFilter(filter) => {
                self.theme_filter = *filter;
                true
            }
            SettingsAction::SelectColorSlot(slot) => {
                self.selected_slot = *slot;
                self.input_focus = SettingsInputFocus::None;
                self.sync_selected_slot(active_theme, true);
                true
            }
            SettingsAction::SetColorSliderMode(mode) => {
                self.slider_mode = *mode;
                let color = self.selected_slot.read_from(active_theme);
                self.cached_hsl = rgb_to_hsl(color);
                true
            }
            SettingsAction::SetInputFocus(focus) => {
                self.input_focus = *focus;
                true
            }
            SettingsAction::ClosePopover => {
                self.active_popover = StatusPopover::None;
                true
            }
            SettingsAction::SetThemeColor { slot, color } => {
                if *slot == self.selected_slot {
                    self.hex_input = color.to_hex();
                    self.hex_invalid = false;
                    self.cached_hsl = rgb_to_hsl(*color);
                }
                false
            }
            SettingsAction::SelectTheme(_) => {
                self.input_focus = SettingsInputFocus::None;
                self.active_popover = StatusPopover::None;
                false
            }
            SettingsAction::SetFontFamily(_) => false,
            SettingsAction::AddFontFallback(_) => {
                self.font_input.clear();
                self.input_focus = SettingsInputFocus::None;
                false
            }
            SettingsAction::SetBoldAsBright(val) => {
                self.bold_as_bright = *val;
                false
            }
            SettingsAction::Close => {
                self.input_focus = SettingsInputFocus::None;
                false
            }
            _ => false,
        }
    }

    /// Updates a single HSL channel while keeping hue stable when saturation/lightness hits extremes.
    #[allow(dead_code)]
    pub fn preview_hsl_update(&mut self, h: Option<f32>, s: Option<f32>, l: Option<f32>) -> RgbColor {
        if let Some(nh) = h {
            self.cached_hsl.h = nh.rem_euclid(360.0);
        }
        if let Some(ns) = s {
            self.cached_hsl.s = ns.clamp(0.0, 100.0);
        }
        if let Some(nl) = l {
            self.cached_hsl.l = nl.clamp(0.0, 100.0);
        }
        let rgb = hsl_to_rgb(self.cached_hsl);
        self.hex_input = rgb.to_hex();
        self.hex_invalid = false;
        rgb
    }

    /// Routes GPUI keyboard events to the focused Hex Color or Custom Font Family input.
    ///
    /// Returns `Some(SettingsAction)` whenever a valid color or font edit should be applied live.
    pub fn handle_key_down(&mut self, keystroke: &Keystroke) -> Option<SettingsAction> {
        match self.input_focus {
            SettingsInputFocus::None => None,
            SettingsInputFocus::HexColor => self.handle_hex_key(keystroke),
            SettingsInputFocus::CustomFontFamily => self.handle_font_key(keystroke),
        }
    }

    fn handle_hex_key(&mut self, keystroke: &Keystroke) -> Option<SettingsAction> {
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                self.input_focus = SettingsInputFocus::None;
                return None;
            }
            "enter" => {
                if let Some(color) = parse_hex_lenient(&self.hex_input) {
                    self.hex_input = color.to_hex();
                    self.hex_invalid = false;
                    self.cached_hsl = rgb_to_hsl(color);
                    self.input_focus = SettingsInputFocus::None;
                    return Some(SettingsAction::SetThemeColor {
                        slot: self.selected_slot,
                        color,
                    });
                } else {
                    self.hex_invalid = true;
                    return None;
                }
            }
            "backspace" => {
                self.hex_input.pop();
                if self.hex_input.is_empty() {
                    self.hex_input.push('#');
                }
            }
            _ => {
                if keystroke.modifiers.control || keystroke.modifiers.platform {
                    return None;
                }
                if let Some(text) = keystroke.key_char.as_deref() {
                    for ch in text.chars() {
                        if ch == '#' && self.hex_input.is_empty() {
                            self.hex_input.push('#');
                        } else if ch.is_ascii_hexdigit() {
                            if !self.hex_input.starts_with('#') {
                                self.hex_input.insert(0, '#');
                            }
                            if self.hex_input.len() < 7 {
                                self.hex_input.push(ch.to_ascii_uppercase());
                            }
                        }
                    }
                }
            }
        }

        // Apply immediately on valid 6-digit hex (#RRGGBB) for 0ms live preview!
        if self.hex_input.len() == 7
            && let Some(color) = parse_hex_lenient(&self.hex_input)
        {
            self.hex_invalid = false;
            self.cached_hsl = rgb_to_hsl(color);
            return Some(SettingsAction::SetThemeColor {
                slot: self.selected_slot,
                color,
            });
        }
        self.hex_invalid =
            self.hex_input.len() > 1 && parse_hex_lenient(&self.hex_input).is_none();
        None
    }

    fn handle_font_key(&mut self, keystroke: &Keystroke) -> Option<SettingsAction> {
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                self.input_focus = SettingsInputFocus::None;
                None
            }
            "enter" => {
                self.input_focus = SettingsInputFocus::None;
                let trimmed = self.font_input.trim().to_string();
                if !trimmed.is_empty() {
                    self.font_input.clear();
                    Some(SettingsAction::AddFontFallback(trimmed))
                } else {
                    None
                }
            }
            "backspace" => {
                self.font_input.pop();
                None
            }
            _ => {
                if keystroke.modifiers.control || keystroke.modifiers.platform {
                    return None;
                }
                if let Some(text) = keystroke.key_char.as_deref() {
                    for ch in text.chars() {
                        if !ch.is_control() && self.font_input.len() < 64 {
                            self.font_input.push(ch);
                        }
                    }
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    #[test]
    fn color_slot_roundtrip_all_32_slots() {
        let mut theme = Theme::pawsh_obsidian();
        let test_rgb = RgbColor::new(0x12, 0x34, 0x56);

        for slot in ColorSlotId::UI_CHROME
            .into_iter()
            .chain(ColorSlotId::TERMINAL_CORE)
            .chain(ColorSlotId::ANSI_NORMAL)
            .chain(ColorSlotId::ANSI_BRIGHT)
        {
            slot.apply_to(&mut theme, test_rgb);
            assert_eq!(slot.read_from(&theme), test_rgb, "slot {:?} failed", slot);
        }
    }

    #[test]
    fn hex_key_typing_emits_live_color_action() {
        let mut state = SettingsUiState {
            selected_slot: ColorSlotId::Accent,
            input_focus: SettingsInputFocus::HexColor,
            hex_input: "#".to_string(),
            ..Default::default()
        };

        let chars = ['F', 'F', '8', '8', '0', '0'];
        let mut last = None;
        for ch in chars {
            let ks = Keystroke {
                modifiers: Modifiers::default(),
                key: ch.to_ascii_lowercase().to_string(),
                key_char: Some(ch.to_string()),
            };
            last = state.handle_key_down(&ks);
        }

        assert_eq!(
            last,
            Some(SettingsAction::SetThemeColor {
                slot: ColorSlotId::Accent,
                color: RgbColor::from_u32(0xFF8800),
            })
        );
        assert!(!state.hex_invalid);
    }

    #[test]
    fn custom_font_enter_emits_add_font_fallback_and_clears_buffer() {
        let mut state = SettingsUiState {
            input_focus: SettingsInputFocus::CustomFontFamily,
            font_input: "Sarasa Mono SC".to_string(),
            ..Default::default()
        };

        let enter = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_string(),
            key_char: None,
        };
        let action = state.handle_key_down(&enter);
        assert_eq!(
            action,
            Some(SettingsAction::AddFontFallback(
                "Sarasa Mono SC".to_string()
            ))
        );
        assert!(state.font_input.is_empty());
        assert_eq!(state.input_focus, SettingsInputFocus::None);
    }
}
