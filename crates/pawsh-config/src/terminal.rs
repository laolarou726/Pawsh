use pawsh_core::{CursorBlinkStyle, CursorShape};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use std::path::{Path, PathBuf};

/// Cursor rendering style configured in [`TerminalSettings`].
pub type CursorStyle = CursorShape;

/// Security policy governing OSC 52 clipboard read queries (`OSC 52 ; c ; ?`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardReadPolicy {
    /// Never respond to OSC 52 clipboard read requests (safe-by-default).
    #[default]
    Disabled,
    /// Prompt the user for explicit approval before sending clipboard contents back to the PTY.
    Prompt,
    /// Allow terminal applications to read the system clipboard via OSC 52 automatically.
    Allow,
}

/// Audible bell feedback played when a terminal receives BEL (`0x07`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioBellMode {
    /// Disable audio bell (default).
    #[default]
    Off,
    /// Play the operating system's standard alert sound.
    System,
    /// Play a custom audio file from disk.
    Custom(PathBuf),
}

impl AudioBellMode {
    /// Returns a sanitized copy (blank custom paths fall back to [`Self::Off`]).
    pub fn sanitized(&self) -> Self {
        match self {
            Self::Off => Self::Off,
            Self::System => Self::System,
            Self::Custom(path) => {
                if path.as_os_str().is_empty() || path.to_str().is_some_and(|s| s.trim().is_empty())
                {
                    Self::Off
                } else {
                    Self::Custom(path.clone())
                }
            }
        }
    }
}

const fn default_confirm_multiline() -> bool {
    true
}

const fn default_multiline_threshold() -> usize {
    PasteSafetySettings::DEFAULT_MULTILINE_THRESHOLD
}

const fn default_always_confirm_in_protected_env() -> bool {
    true
}

/// Multi-line paste safety confirmation settings persisted under `[terminal.paste_safety]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PasteSafetySettings {
    /// Prompt before pasting text that spans at least [`Self::multiline_threshold`] lines
    /// (default `true`).
    #[serde(default = "default_confirm_multiline")]
    pub confirm_multiline: bool,
    /// Minimum line count (1-based; `2` means any paste containing a newline) that triggers
    /// confirmation (`2..=1000`, default `2`).
    #[serde(default = "default_multiline_threshold")]
    pub multiline_threshold: usize,
    /// Skip confirmation when DECSET 2004 bracketed paste mode is active in the target PTY
    /// (default `false`).
    #[serde(default)]
    pub skip_when_bracketed_paste: bool,
    /// Always confirm multi-line pastes in protected environments (e.g. `prod`/`staging`),
    /// overriding [`Self::skip_when_bracketed_paste`] (default `true`).
    #[serde(default = "default_always_confirm_in_protected_env")]
    pub always_confirm_in_protected_env: bool,
}

impl Default for PasteSafetySettings {
    fn default() -> Self {
        Self {
            confirm_multiline: default_confirm_multiline(),
            multiline_threshold: Self::DEFAULT_MULTILINE_THRESHOLD,
            skip_when_bracketed_paste: false,
            always_confirm_in_protected_env: default_always_confirm_in_protected_env(),
        }
    }
}

impl PasteSafetySettings {
    pub const MIN_MULTILINE_THRESHOLD: usize = 2;
    pub const MAX_MULTILINE_THRESHOLD: usize = 1000;
    pub const DEFAULT_MULTILINE_THRESHOLD: usize = 2;

    /// Returns a clamped copy with `multiline_threshold` bounded to `2..=1000`.
    pub fn clamped(&self) -> Self {
        Self {
            confirm_multiline: self.confirm_multiline,
            multiline_threshold: self
                .multiline_threshold
                .clamp(Self::MIN_MULTILINE_THRESHOLD, Self::MAX_MULTILINE_THRESHOLD),
            skip_when_bracketed_paste: self.skip_when_bracketed_paste,
            always_confirm_in_protected_env: self.always_confirm_in_protected_env,
        }
    }

    /// Counts logical terminal lines in `text` (treating `\r\n`, `\n`, and standalone `\r`
    /// as line breaks, since carriage returns execute shell lines).
    pub fn count_paste_lines(text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        let bytes = text.as_bytes();
        let mut breaks = 0usize;
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    breaks += 1;
                    if bytes.get(i + 1) == Some(&b'\n') {
                        i += 1;
                    }
                }
                b'\n' => {
                    breaks += 1;
                }
                _ => {}
            }
            i += 1;
        }
        breaks + 1
    }

    /// Evaluates whether pasting `text` requires a safety confirmation prompt.
    pub fn should_confirm(
        &self,
        text: &str,
        bracketed_paste_active: bool,
        protected_env: bool,
    ) -> bool {
        let threshold = self
            .multiline_threshold
            .clamp(Self::MIN_MULTILINE_THRESHOLD, Self::MAX_MULTILINE_THRESHOLD);
        let lines = Self::count_paste_lines(text);
        if lines < threshold {
            return false;
        }
        if protected_env && self.always_confirm_in_protected_env {
            return true;
        }
        if !self.confirm_multiline {
            return false;
        }
        !(bracketed_paste_active && self.skip_when_bracketed_paste)
    }
}

/// Action taken when right-clicking inside a terminal pane (when terminal mouse reporting
/// is inactive or bypassed by holding `Shift`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// Action taken when middle-clicking inside a terminal pane (when terminal mouse reporting
/// is inactive or bypassed by holding `Shift`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MiddleClickAction {
    /// Do nothing on middle-click.
    Off,
    /// Paste clipboard on middle-click (default, matching legacy `middle_click_paste = true`).
    #[default]
    Paste,
    /// Show the terminal context menu (Copy, Paste, Select All, Find, Clear).
    ContextMenu,
}

impl MiddleClickAction {
    pub const ALL: [Self; 3] = [Self::Off, Self::Paste, Self::ContextMenu];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Paste => 1,
            Self::ContextMenu => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Off,
            2 => Self::ContextMenu,
            _ => Self::Paste,
        }
    }

    #[inline]
    pub const fn is_paste(self) -> bool {
        matches!(self, Self::Paste)
    }
}

/// Controls how mouse clicks move the terminal cursor along the active command line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClickToMoveCursorMode {
    /// Disable click-to-move cursor.
    Off,
    /// Move the cursor when `Alt+Click` (`Option+Click` on macOS) is released without dragging.
    AltClick,
    /// Move the cursor when a plain left-click (or `Alt+Click`) on the active command line is
    /// released without dragging (default).
    #[default]
    Click,
}

impl ClickToMoveCursorMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::AltClick, Self::Click];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::AltClick => 1,
            Self::Click => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Off,
            1 => Self::AltClick,
            _ => Self::Click,
        }
    }
}

/// Controls how the macOS `Option` (`⌥`) key is interpreted in terminal sessions.
///
/// On macOS, `Option` normally composes layout-specific characters (`@`, `€`, `{`, `}`, `[`, `]`,
/// `\`, `|`, `~`, dead-key accents) on non-US keyboard layouts. Setting `option_as_alt` to `left`,
/// `right`, or `both` sends Meta/Alt escape sequences (`ESC + key` or Kitty CSI u Alt modifiers)
/// for the selected key(s) while letting unselected Option key(s) compose characters normally.
///
/// Serialized and preserved in `config.toml` on all platforms, and gracefully ignored on Windows
/// and Linux where `Alt` always acts as Alt (with AltGr handled via OS character composition).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OptionAsAlt {
    /// Never treat Option as Alt; always emit OS-composed characters (default).
    #[default]
    None,
    /// Treat only the left Option key as Alt; right Option composes layout characters.
    Left,
    /// Treat only the right Option key as Alt; left Option composes layout characters.
    Right,
    /// Treat both left and right Option keys as Alt/Meta.
    Both,
}

impl OptionAsAlt {
    pub const ALL: [Self; 4] = [Self::None, Self::Left, Self::Right, Self::Both];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Left => 1,
            Self::Right => 2,
            Self::Both => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Left,
            2 => Self::Right,
            3 => Self::Both,
            _ => Self::None,
        }
    }

    /// Cycles to the next mode (`None -> Left -> Right -> Both -> None`).
    #[inline]
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::None => Self::Left,
            Self::Left => Self::Right,
            Self::Right => Self::Both,
            Self::Both => Self::None,
        }
    }

    /// Canonical TOML/serde string representation (`"none"`, `"left"`, `"right"`, `"both"`).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Left => "left",
            Self::Right => "right",
            Self::Both => "both",
        }
    }
}

/// Controls how Pawsh injects OSC 133 semantic prompt marks, OSC 7 CWD reporting,
/// and OSC 1337 user-variable helpers into local interactive shells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShellIntegrationMode {
    /// Automatically inject shell integration at PTY spawn time without modifying user rc files (default).
    #[default]
    Auto,
    /// Skip automatic PTY injection and rely on manual user rc-file configuration.
    Manual,
    /// Disable automatic shell-integration injection completely.
    Off,
}

impl ShellIntegrationMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Manual, Self::Off];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Manual => 1,
            Self::Off => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Manual,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }

    /// Canonical TOML/serde string representation (`"auto"`, `"manual"`, `"off"`).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }

    /// Returns `true` when zero-rc-edit automatic PTY spawn injection is enabled.
    #[inline]
    pub const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }
}

/// Strategy controlling the starting working folder when creating a new local terminal session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NewSessionWorkingDirMode {
    /// Use the selected terminal profile's starting directory or shell default (default).
    #[default]
    ProfileDefault,
    /// Reuse the currently active local terminal tab's working directory when available,
    /// falling back to the profile/shell default otherwise.
    ReuseCurrent,
    /// Always launch new local terminal sessions in [`TerminalSettings::default_working_dir`],
    /// falling back to the profile/shell default if unset or missing.
    Custom,
    /// Prompt with the native OS folder picker before creating each new local terminal session.
    AskEveryTime,
}

impl NewSessionWorkingDirMode {
    pub const ALL: [Self; 4] = [
        Self::ProfileDefault,
        Self::ReuseCurrent,
        Self::Custom,
        Self::AskEveryTime,
    ];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::ProfileDefault => 0,
            Self::ReuseCurrent => 1,
            Self::Custom => 2,
            Self::AskEveryTime => 3,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::ReuseCurrent,
            2 => Self::Custom,
            3 => Self::AskEveryTime,
            _ => Self::ProfileDefault,
        }
    }
}

fn normalize_working_dir_path(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    match path.to_str() {
        Some(raw) => TerminalSettings::normalize_working_dir(raw),
        None => Some(path.to_path_buf()),
    }
}

use pawsh_core::{
    AmbiguousWidth, MINIMUM_CONTRAST_DISABLED, MINIMUM_CONTRAST_MAX, clamp_finite,
    expand_tilde_with_home,
};

/// Core terminal typography, cursor, scrollback, and emulation preferences.
///
/// Always active in Core even when every plugin is disabled.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[schemars(default)]
pub struct TerminalSettings {
    /// Primary font family (index `0` of [`Self::font_chain`]).
    pub font_family: String,
    /// Ordered secondary fallback fonts checked after [`Self::font_family`].
    pub font_fallbacks: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    #[schemars(with = "crate::schema::CursorShapeSchema")]
    pub cursor_style: CursorStyle,
    /// Legacy boolean blink toggle kept automatically synchronized with [`Self::cursor_blink_style`].
    pub cursor_blink: bool,
    /// Configurable cursor animation curve (`solid`, `step_blink`, `smooth_fade`, `pulse`).
    #[schemars(with = "crate::schema::CursorBlinkStyleSchema")]
    pub cursor_blink_style: CursorBlinkStyle,
    /// Cursor blink half-period in milliseconds (`200..=1500`, default `530`).
    pub cursor_blink_rate_ms: u32,
    pub scrollback_lines: usize,
    pub default_shell: Option<String>,
    pub default_profile: Option<String>,
    /// Automatic shell-integration injection mode (`auto`, `manual`, or `off`; default `auto`).
    #[serde(default)]
    pub shell_integration: ShellIntegrationMode,
    /// Strategy controlling the working folder when creating a new local terminal session.
    pub new_session_working_dir_mode: NewSessionWorkingDirMode,
    /// Optional custom starting working folder used when `new_session_working_dir_mode` is
    /// [`NewSessionWorkingDirMode::Custom`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_working_dir: Option<PathBuf>,
    pub copy_on_select: bool,
    /// On Windows/Linux, `Ctrl+C` copies & clears selection when text is selected, and sends
    /// `SIGINT` (`0x03`) when no text is selected.
    pub smart_ctrl_c: bool,
    /// On Windows/Linux, `Ctrl+V` pastes clipboard when not in alternate-screen mode
    /// (preserving `Ctrl+V` visual-block mode inside TUIs such as `vim`/`nvim`).
    pub ctrl_v_paste: bool,
    /// Behavior when right-clicking inside a terminal pane.
    pub right_click_action: RightClickAction,
    /// Legacy boolean toggle kept automatically synchronized with [`Self::middle_click_action`].
    pub middle_click_paste: bool,
    /// Behavior when middle-clicking inside a terminal pane.
    pub middle_click_action: MiddleClickAction,
    /// Move the terminal cursor to the clicked character along the active command line.
    pub click_to_move_cursor: ClickToMoveCursorMode,
    /// On macOS, controls whether the left, right, or both `Option` keys send Meta/Alt escape
    /// sequences instead of OS-composed layout characters (`none`, `left`, `right`, `both`).
    #[serde(default)]
    pub option_as_alt: OptionAsAlt,
    /// Automatically switch the OS input method (IME) to English / ASCII mode whenever focus
    /// enters the terminal area (default `false`).
    #[serde(default)]
    pub auto_switch_ime_to_english: bool,
    /// Allow terminal applications (e.g. `tmux`, `vim` over local PTY or SSH) to write the
    /// system clipboard via OSC 52 sequences.
    pub osc52_clipboard: bool,
    /// Security policy governing OSC 52 clipboard read queries (`disabled`, `prompt`, `allow`).
    pub clipboard_read_policy: ClipboardReadPolicy,
    /// Enable OpenType programming font ligatures (`calt`/`liga`) when supported by the active font.
    pub font_ligatures: bool,
    /// Explicit OpenType font feature tags (e.g. `["calt", "liga", "ss01", "zero"]`).
    pub font_features: Vec<String>,
    /// Show the currently executing foreground command in tab, pane, and window titles.
    pub show_running_command_in_title: bool,
    /// Flash a brief, motion-aware perimeter highlight on the terminal pane receiving BEL (`0x07`).
    /// Respects reduced motion (static non-flickering border) and High-Contrast WCAG AAA themes.
    pub visual_bell: bool,
    pub bold_as_bright: bool,
    /// Configurable `TERM` value advertised to local PTYs and SSH sessions (default `"xterm-256color"`).
    /// Set to `"pawsh"` to advertise Pawsh's embedded terminfo capabilities (`Tc`, `Smulx`, `Setulc`, `Sync`, `Ms`).
    #[serde(default = "default_term")]
    pub term: String,
    /// Characters treated as word boundaries during double-click semantic selection.
    #[serde(default = "default_word_separators")]
    pub word_separators: String,
    /// Column width for Unicode East Asian Ambiguous characters (`"narrow"` or `"wide"`, default `"narrow"`).
    #[serde(default)]
    #[schemars(with = "crate::schema::AmbiguousWidthSchema")]
    pub ambiguous_width: AmbiguousWidth,
    /// Minimum WCAG 2.1 luminance contrast ratio between cell foreground and background (`1.0..=21.0`,
    /// where `1.0` disables automatic contrast adjustment, `4.5` = AA, `7.0` = AAA).
    #[serde(default = "default_minimum_contrast")]
    pub minimum_contrast: f32,
    /// Opt-in experimental per-row Unicode Bidi (UAX #9) visual reordering for RTL scripts (default `false`).
    #[serde(default)]
    pub experimental_bidi: bool,
    /// Show per-line local output timestamps (`[HH:MM:SS]`) in a left gutter beside primary-screen
    /// terminal output for both local and remote sessions (automatically hidden in alternate-screen TUIs;
    /// default `false`).
    #[serde(default)]
    pub show_line_timestamps: bool,
    /// Audible bell mode (`off`, `system`, or `{ custom = "<path>" }`).
    ///
    /// Placed after scalar fields so TOML table serialization stays valid when `Custom` is set.
    pub audio_bell: AudioBellMode,
    /// Multi-line paste safety confirmation guards (`[terminal.paste_safety]`).
    pub paste_safety: PasteSafetySettings,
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
            shell_integration: ShellIntegrationMode,
            new_session_working_dir_mode: NewSessionWorkingDirMode,
            default_working_dir: Option<PathBuf>,
            copy_on_select: bool,
            smart_ctrl_c: bool,
            ctrl_v_paste: bool,
            right_click_action: RightClickAction,
            middle_click_paste: Option<bool>,
            middle_click_action: Option<MiddleClickAction>,
            click_to_move_cursor: ClickToMoveCursorMode,
            option_as_alt: OptionAsAlt,
            auto_switch_ime_to_english: bool,
            osc52_clipboard: bool,
            clipboard_read_policy: ClipboardReadPolicy,
            font_ligatures: bool,
            font_features: Vec<String>,
            show_running_command_in_title: bool,
            visual_bell: bool,
            bold_as_bright: bool,
            term: String,
            word_separators: String,
            ambiguous_width: AmbiguousWidth,
            minimum_contrast: f32,
            experimental_bidi: bool,
            show_line_timestamps: bool,
            audio_bell: AudioBellMode,
            paste_safety: PasteSafetySettings,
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
                    shell_integration: d.shell_integration,
                    new_session_working_dir_mode: d.new_session_working_dir_mode,
                    default_working_dir: d.default_working_dir,
                    copy_on_select: d.copy_on_select,
                    smart_ctrl_c: d.smart_ctrl_c,
                    ctrl_v_paste: d.ctrl_v_paste,
                    right_click_action: d.right_click_action,
                    middle_click_paste: None,
                    middle_click_action: None,
                    click_to_move_cursor: d.click_to_move_cursor,
                    option_as_alt: d.option_as_alt,
                    auto_switch_ime_to_english: d.auto_switch_ime_to_english,
                    osc52_clipboard: d.osc52_clipboard,
                    clipboard_read_policy: d.clipboard_read_policy,
                    font_ligatures: d.font_ligatures,
                    font_features: d.font_features,
                    show_running_command_in_title: d.show_running_command_in_title,
                    visual_bell: d.visual_bell,
                    bold_as_bright: d.bold_as_bright,
                    term: d.term,
                    word_separators: d.word_separators,
                    ambiguous_width: d.ambiguous_width,
                    minimum_contrast: d.minimum_contrast,
                    experimental_bidi: d.experimental_bidi,
                    show_line_timestamps: d.show_line_timestamps,
                    audio_bell: d.audio_bell,
                    paste_safety: d.paste_safety,
                }
            }
        }

        let raw = RawTerminalSettings::deserialize(deserializer)?;
        let (cursor_blink, cursor_blink_style) = match (raw.cursor_blink, raw.cursor_blink_style) {
            (_, Some(style)) => (style.is_blinking(), style),
            (Some(false), None) => (false, CursorBlinkStyle::Solid),
            (Some(true) | None, None) => (true, CursorBlinkStyle::StepBlink),
        };
        let (middle_click_paste, middle_click_action) =
            match (raw.middle_click_paste, raw.middle_click_action) {
                (_, Some(action)) => (action.is_paste(), action),
                (Some(false), None) => (false, MiddleClickAction::Off),
                (Some(true) | None, None) => (true, MiddleClickAction::Paste),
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
            shell_integration: raw.shell_integration,
            new_session_working_dir_mode: raw.new_session_working_dir_mode,
            default_working_dir: raw
                .default_working_dir
                .as_deref()
                .and_then(normalize_working_dir_path),
            copy_on_select: raw.copy_on_select,
            smart_ctrl_c: raw.smart_ctrl_c,
            ctrl_v_paste: raw.ctrl_v_paste,
            right_click_action: raw.right_click_action,
            middle_click_paste,
            middle_click_action,
            click_to_move_cursor: raw.click_to_move_cursor,
            option_as_alt: raw.option_as_alt,
            auto_switch_ime_to_english: raw.auto_switch_ime_to_english,
            osc52_clipboard: raw.osc52_clipboard,
            clipboard_read_policy: raw.clipboard_read_policy,
            font_ligatures: raw.font_ligatures,
            font_features: raw.font_features,
            show_running_command_in_title: raw.show_running_command_in_title,
            visual_bell: raw.visual_bell,
            bold_as_bright: raw.bold_as_bright,
            term: TerminalSettings::sanitize_term(&raw.term),
            word_separators: raw.word_separators,
            ambiguous_width: raw.ambiguous_width,
            minimum_contrast: clamp_finite(
                raw.minimum_contrast,
                TerminalSettings::DEFAULT_MINIMUM_CONTRAST,
                TerminalSettings::MIN_CONTRAST,
                TerminalSettings::MAX_CONTRAST,
            ),
            experimental_bidi: raw.experimental_bidi,
            show_line_timestamps: raw.show_line_timestamps,
            audio_bell: raw.audio_bell.sanitized(),
            paste_safety: raw.paste_safety.clamped(),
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
            shell_integration: ShellIntegrationMode::default(),
            new_session_working_dir_mode: NewSessionWorkingDirMode::default(),
            default_working_dir: None,
            copy_on_select: false,
            smart_ctrl_c: true,
            ctrl_v_paste: true,
            right_click_action: RightClickAction::ContextMenu,
            middle_click_paste: true,
            middle_click_action: MiddleClickAction::Paste,
            click_to_move_cursor: ClickToMoveCursorMode::default(),
            option_as_alt: OptionAsAlt::default(),
            auto_switch_ime_to_english: false,
            osc52_clipboard: true,
            clipboard_read_policy: ClipboardReadPolicy::Disabled,
            font_ligatures: false,
            font_features: Vec::new(),
            show_running_command_in_title: true,
            visual_bell: true,
            bold_as_bright: true,
            term: default_term(),
            word_separators: default_word_separators(),
            ambiguous_width: AmbiguousWidth::default(),
            minimum_contrast: Self::DEFAULT_MINIMUM_CONTRAST,
            experimental_bidi: false,
            show_line_timestamps: false,
            audio_bell: AudioBellMode::Off,
            paste_safety: PasteSafetySettings::default(),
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

    /// Safe default `TERM` advertised for maximum compatibility across local & remote hosts.
    pub const DEFAULT_TERM: &'static str = "xterm-256color";
    /// Curated `TERM` presets offered in Preferences → Terminal.
    pub const TERM_PRESETS: [&'static str; 3] = ["xterm-256color", "pawsh", "xterm-direct"];
    /// Default double-click word separator characters (matching standard terminal conventions).
    pub const DEFAULT_WORD_SEPARATORS: &'static str = ",│`|:\"' ()[]{}<>\t";

    pub const MIN_CONTRAST: f32 = MINIMUM_CONTRAST_DISABLED;
    pub const MAX_CONTRAST: f32 = MINIMUM_CONTRAST_MAX;
    pub const DEFAULT_MINIMUM_CONTRAST: f32 = MINIMUM_CONTRAST_DISABLED;
    /// Quick minimum-contrast presets (`1.0` = Off, `4.5` = WCAG AA, `7.0` = WCAG AAA).
    pub const MINIMUM_CONTRAST_PRESETS: [f32; 3] = [1.0, 4.5, 7.0];

    /// Sanitizes a configured `TERM` value (trimming whitespace and rejecting control/whitespace
    /// or overly long values), falling back to [`Self::DEFAULT_TERM`].
    pub fn sanitize_term(raw: &str) -> String {
        let trimmed = raw.trim();
        let valid = !trimmed.is_empty()
            && trimmed.len() <= 64
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'/' && b != b'\\');
        if valid {
            trimmed.to_string()
        } else {
            Self::DEFAULT_TERM.to_string()
        }
    }

    /// Returns the sanitized effective `TERM` value.
    pub fn effective_term(&self) -> String {
        Self::sanitize_term(&self.term)
    }

    /// Returns the clamped effective minimum-contrast ratio (`1.0..=21.0`).
    #[inline]
    pub fn effective_minimum_contrast(&self) -> f32 {
        clamp_finite(
            self.minimum_contrast,
            Self::DEFAULT_MINIMUM_CONTRAST,
            Self::MIN_CONTRAST,
            Self::MAX_CONTRAST,
        )
    }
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

    /// Normalizes a raw user-entered working folder string, trimming surrounding whitespace
    /// and rejecting empty or control-character strings.
    pub fn normalize_working_dir(raw: &str) -> Option<PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
            return None;
        }
        Some(PathBuf::from(trimmed))
    }

    /// Returns the sanitized custom starting working folder override, if any.
    pub fn normalized_default_working_dir(&self) -> Option<PathBuf> {
        self.default_working_dir
            .as_deref()
            .and_then(normalize_working_dir_path)
    }

    /// Resolves a user-entered working folder path, expanding leading `~` against `home_dir`.
    pub fn expand_working_dir_with_home(raw: &Path, home_dir: Option<&Path>) -> PathBuf {
        expand_tilde_with_home(raw, home_dir)
    }

    /// Resolves [`Self::default_working_dir`] by expanding leading `~` against the user's home
    /// directory.
    pub fn resolve_custom_working_dir(&self) -> Option<PathBuf> {
        let home = dirs::home_dir();
        self.resolve_custom_working_dir_with_home(home.as_deref())
    }

    /// Resolves [`Self::default_working_dir`] using an explicit `home_dir` for `~` expansion.
    pub fn resolve_custom_working_dir_with_home(&self, home_dir: Option<&Path>) -> Option<PathBuf> {
        let custom = self.normalized_default_working_dir()?;
        Some(expand_tilde_with_home(&custom, home_dir))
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
        let default_working_dir = self.normalized_default_working_dir();

        let (cursor_blink, cursor_blink_style) =
            if !self.cursor_blink || self.cursor_blink_style == CursorBlinkStyle::Solid {
                (false, CursorBlinkStyle::Solid)
            } else {
                (true, self.cursor_blink_style)
            };
        let (middle_click_paste, middle_click_action) = match self.middle_click_action {
            MiddleClickAction::Paste if !self.middle_click_paste => (false, MiddleClickAction::Off),
            action => (action.is_paste(), action),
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
            shell_integration: self.shell_integration,
            new_session_working_dir_mode: self.new_session_working_dir_mode,
            default_working_dir,
            copy_on_select: self.copy_on_select,
            smart_ctrl_c: self.smart_ctrl_c,
            ctrl_v_paste: self.ctrl_v_paste,
            right_click_action: self.right_click_action,
            middle_click_paste,
            middle_click_action,
            click_to_move_cursor: self.click_to_move_cursor,
            option_as_alt: self.option_as_alt,
            auto_switch_ime_to_english: self.auto_switch_ime_to_english,
            osc52_clipboard: self.osc52_clipboard,
            clipboard_read_policy: self.clipboard_read_policy,
            font_ligatures: self.font_ligatures,
            font_features: normalize_font_list(self.font_features.clone()),
            show_running_command_in_title: self.show_running_command_in_title,
            visual_bell: self.visual_bell,
            bold_as_bright: self.bold_as_bright,
            term: Self::sanitize_term(&self.term),
            word_separators: self.word_separators.clone(),
            ambiguous_width: self.ambiguous_width,
            minimum_contrast: self.effective_minimum_contrast(),
            experimental_bidi: self.experimental_bidi,
            show_line_timestamps: self.show_line_timestamps,
            audio_bell: self.audio_bell.sanitized(),
            paste_safety: self.paste_safety.clamped(),
        }
    }
}

/// Default `TERM` value (`"xterm-256color"`).
pub fn default_term() -> String {
    TerminalSettings::DEFAULT_TERM.to_string()
}

/// Default word separator string for double-click semantic selection.
pub fn default_word_separators() -> String {
    TerminalSettings::DEFAULT_WORD_SEPARATORS.to_string()
}

/// Default minimum-contrast ratio (`1.0` = disabled).
pub const fn default_minimum_contrast() -> f32 {
    TerminalSettings::DEFAULT_MINIMUM_CONTRAST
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
        assert_eq!(legacy.middle_click_action, MiddleClickAction::Paste);
        assert_eq!(legacy.click_to_move_cursor, ClickToMoveCursorMode::Click);
        assert!(legacy.osc52_clipboard);
        assert!(legacy.show_running_command_in_title);

        let legacy_middle_off: TerminalSettings =
            toml::from_str("middle_click_paste = false\n").unwrap();
        assert!(!legacy_middle_off.middle_click_paste);
        assert_eq!(
            legacy_middle_off.middle_click_action,
            MiddleClickAction::Off
        );

        let legacy_middle_on: TerminalSettings =
            toml::from_str("middle_click_paste = true\n").unwrap();
        assert!(legacy_middle_on.middle_click_paste);
        assert_eq!(
            legacy_middle_on.middle_click_action,
            MiddleClickAction::Paste
        );

        let ctx_menu_override: TerminalSettings =
            toml::from_str("middle_click_paste = true\nmiddle_click_action = \"context_menu\"\n")
                .unwrap();
        assert!(!ctx_menu_override.middle_click_paste);
        assert_eq!(
            ctx_menu_override.middle_click_action,
            MiddleClickAction::ContextMenu
        );

        for (action, middle_action) in [
            (RightClickAction::ContextMenu, MiddleClickAction::Off),
            (RightClickAction::QuickCopyPaste, MiddleClickAction::Paste),
            (RightClickAction::Paste, MiddleClickAction::ContextMenu),
        ] {
            let custom = TerminalSettings {
                copy_on_select: true,
                smart_ctrl_c: false,
                ctrl_v_paste: false,
                right_click_action: action,
                middle_click_paste: middle_action.is_paste(),
                middle_click_action: middle_action,
                osc52_clipboard: false,
                show_running_command_in_title: false,
                ..Default::default()
            };
            let clamped = custom.clamped();
            assert_eq!(clamped.middle_click_action, middle_action);
            assert_eq!(clamped.middle_click_paste, middle_action.is_paste());
            let serialized = toml::to_string(&clamped).unwrap();
            let reloaded: TerminalSettings = toml::from_str(&serialized).unwrap();
            assert_eq!(reloaded, clamped);
        }
    }

    #[test]
    fn new_terminal_settings_defaults_clamping_and_toml_pretty_roundtrip() {
        // Legacy configs missing P0.3/P0.4/P0.5/P2.6 keys use safe defaults.
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert_eq!(legacy.clipboard_read_policy, ClipboardReadPolicy::Disabled);
        assert!(!legacy.font_ligatures);
        assert_eq!(legacy.font_features, Vec::<String>::new());
        assert_eq!(legacy.audio_bell, AudioBellMode::Off);
        assert_eq!(legacy.paste_safety, PasteSafetySettings::default());
        assert!(legacy.paste_safety.confirm_multiline);
        assert_eq!(legacy.paste_safety.multiline_threshold, 2);
        assert!(!legacy.paste_safety.skip_when_bracketed_paste);
        assert!(legacy.paste_safety.always_confirm_in_protected_env);

        for bell in [
            AudioBellMode::Off,
            AudioBellMode::System,
            AudioBellMode::Custom(PathBuf::from("/usr/share/sounds/bell.wav")),
        ] {
            let custom = TerminalSettings {
                clipboard_read_policy: ClipboardReadPolicy::Prompt,
                font_ligatures: true,
                font_features: vec![
                    " calt ".to_string(),
                    "liga".to_string(),
                    "CALT".to_string(),
                    "ss01".to_string(),
                    String::new(),
                ],
                audio_bell: bell,
                paste_safety: PasteSafetySettings {
                    confirm_multiline: true,
                    multiline_threshold: 5,
                    skip_when_bracketed_paste: true,
                    always_confirm_in_protected_env: true,
                },
                ..Default::default()
            }
            .clamped();
            assert_eq!(
                custom.font_features,
                vec!["calt".to_string(), "liga".to_string(), "ss01".to_string()]
            );

            let app = crate::AppConfig {
                terminal: custom.clone(),
                ..crate::AppConfig::default()
            };
            let pretty = toml::to_string_pretty(&app).unwrap();
            let decoded: crate::AppConfig = toml::from_str(&pretty).unwrap();
            assert_eq!(decoded.terminal, custom);
        }

        // Blank custom audio bell path sanitizes to Off.
        assert_eq!(
            AudioBellMode::Custom(PathBuf::from("   ")).sanitized(),
            AudioBellMode::Off
        );
    }

    #[test]
    fn paste_safety_evaluates_line_counts_bracketed_paste_and_protected_env() {
        let safety = PasteSafetySettings::default();
        assert_eq!(PasteSafetySettings::count_paste_lines(""), 0);
        assert_eq!(PasteSafetySettings::count_paste_lines("ls -la"), 1);
        assert_eq!(PasteSafetySettings::count_paste_lines("ls -la\n"), 2);
        assert_eq!(PasteSafetySettings::count_paste_lines("a\r\nb\r\nc"), 3);
        assert_eq!(PasteSafetySettings::count_paste_lines("a\rb"), 2);

        // Single line never triggers multiline confirmation.
        assert!(!safety.should_confirm("echo hello", false, true));
        // Multi-line triggers by default even with bracketed paste on.
        assert!(safety.should_confirm("echo a\necho b", false, false));
        assert!(safety.should_confirm("echo a\necho b", true, false));

        // When skip_when_bracketed_paste = true, skips in non-protected env only.
        let skip_bp = PasteSafetySettings {
            skip_when_bracketed_paste: true,
            ..PasteSafetySettings::default()
        };
        assert!(!skip_bp.should_confirm("echo a\necho b", true, false));
        assert!(skip_bp.should_confirm("echo a\necho b", false, false));
        assert!(skip_bp.should_confirm("echo a\necho b", true, true));

        // Threshold clamping works cleanly.
        let low = PasteSafetySettings {
            multiline_threshold: 0,
            ..PasteSafetySettings::default()
        }
        .clamped();
        assert_eq!(
            low.multiline_threshold,
            PasteSafetySettings::MIN_MULTILINE_THRESHOLD
        );
    }

    #[test]
    fn click_to_move_cursor_mode_serde_and_index_roundtrip() {
        for mode in ClickToMoveCursorMode::ALL {
            assert_eq!(ClickToMoveCursorMode::from_index(mode.to_index()), mode);
            let cfg = crate::AppConfig {
                terminal: TerminalSettings {
                    click_to_move_cursor: mode,
                    ..TerminalSettings::default()
                },
                ..crate::AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.terminal.click_to_move_cursor, mode);
        }
    }

    #[test]
    fn new_session_working_dir_settings_compat_expansion_and_toml_roundtrip() {
        // Legacy config missing both fields defaults cleanly to ProfileDefault + None.
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert_eq!(
            legacy.new_session_working_dir_mode,
            NewSessionWorkingDirMode::ProfileDefault
        );
        assert_eq!(legacy.default_working_dir, None);

        // Whitespace and control characters normalize to None.
        assert_eq!(TerminalSettings::normalize_working_dir("   "), None);
        assert_eq!(TerminalSettings::normalize_working_dir("bad\0dir"), None);
        assert_eq!(
            TerminalSettings::normalize_working_dir("  ~/projects  "),
            Some(PathBuf::from("~/projects"))
        );

        // Tilde expansion resolves against explicit home directory cleanly.
        let home = Path::new("/Users/alice");
        let with_tilde = TerminalSettings {
            new_session_working_dir_mode: NewSessionWorkingDirMode::Custom,
            default_working_dir: Some(PathBuf::from("  ~/workspace/pawsh  ")),
            ..TerminalSettings::default()
        }
        .clamped();
        assert_eq!(
            with_tilde.default_working_dir,
            Some(PathBuf::from("~/workspace/pawsh"))
        );
        assert_eq!(
            with_tilde.resolve_custom_working_dir_with_home(Some(home)),
            Some(home.join("workspace/pawsh"))
        );

        let home_only = TerminalSettings {
            default_working_dir: Some(PathBuf::from("~")),
            ..TerminalSettings::default()
        };
        assert_eq!(
            home_only.resolve_custom_working_dir_with_home(Some(home)),
            Some(home.to_path_buf())
        );

        // All modes + default_working_dir roundtrip cleanly alongside AudioBellMode::Custom
        // (verifying scalar fields stay placed before TOML table fields).
        for mode in NewSessionWorkingDirMode::ALL {
            assert_eq!(NewSessionWorkingDirMode::from_index(mode.to_index()), mode);
            let cfg = crate::AppConfig {
                terminal: TerminalSettings {
                    new_session_working_dir_mode: mode,
                    default_working_dir: Some(PathBuf::from("/workspace/projects")),
                    audio_bell: AudioBellMode::Custom(PathBuf::from("/sounds/bell.wav")),
                    ..TerminalSettings::default()
                },
                ..crate::AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.terminal.new_session_working_dir_mode, mode);
            assert_eq!(
                decoded.terminal.default_working_dir,
                Some(PathBuf::from("/workspace/projects"))
            );
        }
    }

    #[test]
    fn option_as_alt_defaults_backward_compat_cycling_and_toml_roundtrip() {
        // Legacy configs missing `option_as_alt` default cleanly to `none`.
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert_eq!(legacy.option_as_alt, OptionAsAlt::None);
        assert_eq!(TerminalSettings::default().option_as_alt, OptionAsAlt::None);

        // Cycle order covers all 4 modes cleanly.
        assert_eq!(OptionAsAlt::None.next(), OptionAsAlt::Left);
        assert_eq!(OptionAsAlt::Left.next(), OptionAsAlt::Right);
        assert_eq!(OptionAsAlt::Right.next(), OptionAsAlt::Both);
        assert_eq!(OptionAsAlt::Both.next(), OptionAsAlt::None);

        // Explicit TOML string values & full AppConfig pretty-TOML roundtrip (including table
        // fields like `audio_bell = { custom = ... }` placed after scalar fields).
        let expected_strings = [
            (OptionAsAlt::None, "none"),
            (OptionAsAlt::Left, "left"),
            (OptionAsAlt::Right, "right"),
            (OptionAsAlt::Both, "both"),
        ];
        for (mode, expected) in expected_strings {
            assert_eq!(OptionAsAlt::from_index(mode.to_index()), mode);
            assert_eq!(mode.as_str(), expected);

            let parsed: TerminalSettings =
                toml::from_str(&format!("option_as_alt = \"{expected}\"\n")).unwrap();
            assert_eq!(parsed.option_as_alt, mode);

            let cfg = crate::AppConfig {
                terminal: TerminalSettings {
                    option_as_alt: mode,
                    audio_bell: AudioBellMode::Custom(PathBuf::from("/sounds/bell.wav")),
                    ..TerminalSettings::default()
                },
                ..crate::AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            assert!(
                encoded.contains(&format!("option_as_alt = \"{expected}\"")),
                "expected serialized TOML to contain option_as_alt = \"{expected}\", got:\n{encoded}"
            );
            let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.terminal.option_as_alt, mode);
            assert_eq!(decoded.terminal.clamped().option_as_alt, mode);
        }
    }

    #[test]
    fn visual_bell_defaults_roundtrip_and_unknown_legacy_keys_ignored() {
        // Default & omitted TOML both default to `visual_bell = true`.
        assert!(TerminalSettings::default().visual_bell);
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert!(legacy.visual_bell);

        // Explicit false/true round-trip cleanly alongside table fields like AudioBellMode::Custom.
        for enabled in [false, true] {
            let cfg = crate::AppConfig {
                terminal: TerminalSettings {
                    visual_bell: enabled,
                    audio_bell: AudioBellMode::Custom(PathBuf::from("/sounds/bell.wav")),
                    ..TerminalSettings::default()
                },
                ..crate::AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.terminal.visual_bell, enabled);
        }

        // Unknown / removed legacy keys inside [terminal] or top-level AppConfig are ignored
        // gracefully without erroring on existing user config.toml files.
        let with_unknown: crate::AppConfig = toml::from_str(
            r#"
obsolete_top_level_key = "legacy"

[terminal]
font_size = 15.0
visual_bell = false
obsolete_terminal_flag = true
"#,
        )
        .unwrap();
        assert!(!with_unknown.terminal.visual_bell);
        assert!((with_unknown.terminal.font_size - 15.0).abs() < f32::EPSILON);
    }

    #[test]
    fn shell_integration_mode_defaults_backward_compat_and_toml_roundtrip() {
        // Legacy configs missing `shell_integration` default cleanly to `auto`.
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert_eq!(legacy.shell_integration, ShellIntegrationMode::Auto);
        assert_eq!(
            TerminalSettings::default().shell_integration,
            ShellIntegrationMode::Auto
        );
        assert!(ShellIntegrationMode::Auto.is_auto());
        assert!(!ShellIntegrationMode::Manual.is_auto());
        assert!(!ShellIntegrationMode::Off.is_auto());

        let expected = [
            (ShellIntegrationMode::Auto, "auto"),
            (ShellIntegrationMode::Manual, "manual"),
            (ShellIntegrationMode::Off, "off"),
        ];
        for (mode, slug) in expected {
            assert_eq!(ShellIntegrationMode::from_index(mode.to_index()), mode);
            assert_eq!(mode.as_str(), slug);

            let parsed: TerminalSettings =
                toml::from_str(&format!("shell_integration = \"{slug}\"\n")).unwrap();
            assert_eq!(parsed.shell_integration, mode);

            let cfg = crate::AppConfig {
                terminal: TerminalSettings {
                    shell_integration: mode,
                    audio_bell: AudioBellMode::Custom(PathBuf::from("/sounds/bell.wav")),
                    ..TerminalSettings::default()
                },
                ..crate::AppConfig::default()
            };
            let encoded = toml::to_string_pretty(&cfg).unwrap();
            assert!(
                encoded.contains(&format!("shell_integration = \"{slug}\"")),
                "expected serialized TOML to contain shell_integration = \"{slug}\", got:\n{encoded}"
            );
            let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.terminal.shell_integration, mode);
            assert_eq!(decoded.terminal.clamped().shell_integration, mode);
        }
    }

    #[test]
    fn p25_terminal_emulation_settings_defaults_clamping_and_toml_roundtrip() {
        let legacy: TerminalSettings = toml::from_str("font_size = 13.0\n").unwrap();
        assert_eq!(legacy.term, "xterm-256color");
        assert_eq!(
            legacy.word_separators,
            TerminalSettings::DEFAULT_WORD_SEPARATORS
        );
        assert_eq!(legacy.ambiguous_width, AmbiguousWidth::Narrow);
        assert!((legacy.minimum_contrast - 1.0).abs() < 1e-6);
        assert!(!legacy.experimental_bidi);

        // Sanitization & clamping of invalid values
        let dirty: TerminalSettings = toml::from_str(
            r#"
            term = "bad term / with spaces"
            word_separators = " /:"
            ambiguous_width = "wide"
            minimum_contrast = 99.0
            experimental_bidi = true
            "#,
        )
        .unwrap();
        assert_eq!(dirty.term, "xterm-256color");
        assert_eq!(dirty.word_separators, " /:");
        assert_eq!(dirty.ambiguous_width, AmbiguousWidth::Wide);
        assert!((dirty.minimum_contrast - 21.0).abs() < 1e-6);
        assert!(dirty.experimental_bidi);

        let too_low = TerminalSettings {
            minimum_contrast: 0.2,
            term: "  pawsh  ".to_string(),
            ..TerminalSettings::default()
        }
        .clamped();
        assert_eq!(too_low.term, "pawsh");
        assert!((too_low.minimum_contrast - 1.0).abs() < 1e-6);

        let full_cfg = crate::AppConfig {
            terminal: TerminalSettings {
                term: "pawsh".to_string(),
                word_separators: " \t/\\()\"'-.,:;<>~!@#$%^&*|+=[]{}".to_string(),
                ambiguous_width: AmbiguousWidth::Wide,
                minimum_contrast: 4.5,
                experimental_bidi: true,
                audio_bell: AudioBellMode::Custom(PathBuf::from("/tmp/bell.wav")),
                ..TerminalSettings::default()
            },
            ..crate::AppConfig::default()
        };
        let encoded = toml::to_string_pretty(&full_cfg).unwrap();
        let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.terminal.term, "pawsh");
        assert_eq!(decoded.terminal.ambiguous_width, AmbiguousWidth::Wide);
        assert!((decoded.terminal.minimum_contrast - 4.5).abs() < 1e-5);
        assert!(decoded.terminal.experimental_bidi);
    }

    #[test]
    fn show_line_timestamps_defaults_false_and_roundtrips_toml() {
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert!(!legacy.show_line_timestamps);
        assert!(!TerminalSettings::default().show_line_timestamps);

        let enabled: TerminalSettings = toml::from_str("show_line_timestamps = true\n").unwrap();
        assert!(enabled.show_line_timestamps);
        assert!(enabled.clamped().show_line_timestamps);

        let full_cfg = crate::AppConfig {
            terminal: TerminalSettings {
                show_line_timestamps: true,
                ..TerminalSettings::default()
            },
            ..crate::AppConfig::default()
        };
        let encoded = toml::to_string_pretty(&full_cfg).unwrap();
        let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
        assert!(decoded.terminal.show_line_timestamps);
    }

    #[test]
    fn auto_switch_ime_to_english_defaults_false_and_roundtrips_toml() {
        let legacy: TerminalSettings = toml::from_str("font_size = 14.0\n").unwrap();
        assert!(!legacy.auto_switch_ime_to_english);
        assert!(!TerminalSettings::default().auto_switch_ime_to_english);

        let enabled: TerminalSettings =
            toml::from_str("auto_switch_ime_to_english = true\n").unwrap();
        assert!(enabled.auto_switch_ime_to_english);
        assert!(enabled.clamped().auto_switch_ime_to_english);

        let full_cfg = crate::AppConfig {
            terminal: TerminalSettings {
                auto_switch_ime_to_english: true,
                ..TerminalSettings::default()
            },
            ..crate::AppConfig::default()
        };
        let encoded = toml::to_string_pretty(&full_cfg).unwrap();
        assert!(
            encoded.contains("auto_switch_ime_to_english = true"),
            "expected serialized TOML to contain auto_switch_ime_to_english = true, got:\n{encoded}"
        );
        let decoded: crate::AppConfig = toml::from_str(&encoded).unwrap();
        assert!(decoded.terminal.auto_switch_ime_to_english);
    }
}
