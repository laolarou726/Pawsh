//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

use crate::i18n::AppSettingsKey;
use crate::terminal_pane::font_plan::{
    build_effective_font_plan, build_font_features, font_from_plan_with_features,
    parse_font_features_list,
};
use gpui_kit::{
    AnyElement, App, BorrowAppContext, Bounds, Font, FontWeight, Global, InteractiveElement,
    IntoElement, ParentElement, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Window, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, IconButton, NumericStepper, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextEditState, TextInput,
    ToggleRow, Tone,
};
use pawsh_config::{
    AudioBellMode, ClickToMoveCursorMode, ClipboardReadPolicy, CtrlRMode, HistorySettings,
    LogConfig, MiddleClickAction, NewSessionWorkingDirMode, OptionAsAlt, PasteSafetySettings,
    RightClickAction, ShellIntegrationMode, TerminalSettings, UiSettings, WindowCloseBehavior,
};
use pawsh_core::{
    AmbiguousWidth, CoreKey, CursorBlinkStyle, CursorShape, I18nSnapshot, Locale, LogLevel,
};
use pawsh_motion::{MotionPolicy, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_term::{
    LegacyRcRemovalReport, LegacyRcScanReport, LocalProfileCatalog, LocalProfileKind,
};
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::ui_rem;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Interactive actions emitted exclusively by Core's built-in `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub enum CoreTerminalAction {
    SetLocale(Option<Locale>),
    SetDefaultProfile(Option<String>),
    OpenProfileAppearanceEditor(String),
    RefreshLocalProfiles,
    SetShellIntegrationMode(ShellIntegrationMode),
    ScanLegacyRcPatches,
    RemoveLegacyRcPatches,
    SetNewSessionWorkingDirMode(NewSessionWorkingDirMode),
    SetDefaultWorkingDir(Option<PathBuf>),
    BrowseDefaultWorkingDir,
    ClearDefaultWorkingDir,
    SetWorkingDirInputFocus(bool),
    SetWorkingDirInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearWorkingDirInput,
    AddFontFallback(String),
    RemoveFontAt(usize),
    MoveFont {
        from: usize,
        to: usize,
    },
    ResetFontChain,
    SetFontSize(f32),
    SetLineHeight(f32),
    SetCursorStyle(CursorShape),
    SetCursorBlink(bool),
    SetCursorBlinkStyle(CursorBlinkStyle),
    SetCursorBlinkRate(u32),
    SetBoldAsBright(bool),
    SetCopyOnSelect(bool),
    SetSmartCtrlC(bool),
    SetCtrlVPaste(bool),
    SetRightClickAction(RightClickAction),
    SetMiddleClickAction(MiddleClickAction),
    SetClickToMoveCursor(ClickToMoveCursorMode),
    SetOptionAsAlt(OptionAsAlt),
    SetOsc52Clipboard(bool),
    SetWindowCloseBehavior(WindowCloseBehavior),
    SetShowRunningCommandInTitle(bool),
    SetScrollbackLines(usize),
    SetLoggingEnabled(bool),
    SetLogLevel(LogLevel),
    SetLogDir(Option<PathBuf>),
    BrowseLogDir,
    ResetLogDir,
    OpenLogsDirectory,
    SetLogDirInputFocus(bool),
    SetLogDirInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearLogDirInput,
    OpenSetupWizard,
    SetFontInputFocus(bool),
    SetFontInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearFontInput,
}

pub type CoreTerminalCallback = Rc<dyn Fn(CoreTerminalAction, &mut Window, &mut App)>;

/// Extended Wave 2 terminal settings actions (font ligatures/OpenType features, OSC 52
/// clipboard read policy, multi-line paste safety, visual bell, and audio bell mode).
///
/// Kept as a dedicated enum so existing exhaustive matches on [`CoreTerminalAction`] remain
/// 100% backward-compatible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalAdvancedAction {
    SetFontLigatures(bool),
    SetFontFeatures(Vec<String>),
    SetFontFeaturesInputFocus(bool),
    SetFontFeaturesInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearFontFeaturesInput,
    SetClipboardReadPolicy(ClipboardReadPolicy),
    SetPasteConfirmMultiline(bool),
    SetPasteMultilineThreshold(usize),
    SetPasteSkipWhenBracketedPaste(bool),
    SetPasteAlwaysConfirmInProtectedEnv(bool),
    SetVisualBell(bool),
    SetAudioBellMode(AudioBellMode),
    SetAudioBellPathInputFocus(bool),
    SetAudioBellPathInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearAudioBellPathInput,
    SetHistoryEnabled(bool),
    SetHistoryGhostTextEnabled(bool),
    SetHistoryCtrlRMode(CtrlRMode),
    SetHistoryIgnoreSpacePrefix(bool),
    SetHistoryMaxEntries(usize),
    AddHistoryExcludePattern(String),
    RemoveHistoryExcludePattern(usize),
    SetHistoryExcludeInputFocus(bool),
    SetHistoryExcludeInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearHistoryExcludeInput,
    RequestClearHistory,
    SetTerm(String),
    SetTermInputFocus(bool),
    SetTermInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearTermInput,
    SetWordSeparators(String),
    ResetWordSeparators,
    SetWordSeparatorsInputFocus(bool),
    SetWordSeparatorsInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearWordSeparatorsInput,
    SetAmbiguousWidth(AmbiguousWidth),
    SetMinimumContrastTenths(u16),
    SetExperimentalBidi(bool),
}

/// Optional GPUI [`Global`] handler registered by the workbench to handle
/// [`TerminalAdvancedAction`] updates synchronously in-memory and push appearance to all panes.
#[derive(Clone)]
pub struct TerminalAdvancedActionHandler(
    pub Rc<dyn Fn(TerminalAdvancedAction, &mut Window, &mut App)>,
);

impl Global for TerminalAdvancedActionHandler {}

/// Applies a [`TerminalAdvancedAction`] directly to a [`TerminalSettings`] instance.
///
/// Returns `true` when any persisted setting value changed.
pub fn apply_terminal_advanced_action(
    settings: &mut TerminalSettings,
    action: &TerminalAdvancedAction,
) -> bool {
    match action {
        TerminalAdvancedAction::SetFontLigatures(enabled) => {
            if settings.font_ligatures == *enabled {
                return false;
            }
            settings.font_ligatures = *enabled;
            true
        }
        TerminalAdvancedAction::SetFontFeatures(features) => {
            let normalized: Vec<String> = parse_font_features_list(&features.join(", "));
            if settings.font_features == normalized {
                return false;
            }
            settings.font_features = normalized;
            true
        }
        TerminalAdvancedAction::SetClipboardReadPolicy(policy) => {
            if settings.clipboard_read_policy == *policy {
                return false;
            }
            settings.clipboard_read_policy = *policy;
            true
        }
        TerminalAdvancedAction::SetPasteConfirmMultiline(enabled) => {
            if settings.paste_safety.confirm_multiline == *enabled {
                return false;
            }
            settings.paste_safety.confirm_multiline = *enabled;
            true
        }
        TerminalAdvancedAction::SetPasteMultilineThreshold(threshold) => {
            let clamped = (*threshold).clamp(
                PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
                PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
            );
            if settings.paste_safety.multiline_threshold == clamped {
                return false;
            }
            settings.paste_safety.multiline_threshold = clamped;
            true
        }
        TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(enabled) => {
            if settings.paste_safety.skip_when_bracketed_paste == *enabled {
                return false;
            }
            settings.paste_safety.skip_when_bracketed_paste = *enabled;
            true
        }
        TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(enabled) => {
            if settings.paste_safety.always_confirm_in_protected_env == *enabled {
                return false;
            }
            settings.paste_safety.always_confirm_in_protected_env = *enabled;
            true
        }
        TerminalAdvancedAction::SetVisualBell(enabled) => {
            if settings.visual_bell == *enabled {
                return false;
            }
            settings.visual_bell = *enabled;
            true
        }
        TerminalAdvancedAction::SetAudioBellMode(mode) => {
            let sanitized = mode.sanitized();
            if settings.audio_bell == sanitized {
                return false;
            }
            settings.audio_bell = sanitized;
            true
        }
        TerminalAdvancedAction::SetFontFeaturesInputFocus(_)
        | TerminalAdvancedAction::SetFontFeaturesInputSelection { .. }
        | TerminalAdvancedAction::ClearFontFeaturesInput
        | TerminalAdvancedAction::SetAudioBellPathInputFocus(_)
        | TerminalAdvancedAction::SetAudioBellPathInputSelection { .. }
        | TerminalAdvancedAction::ClearAudioBellPathInput
        | TerminalAdvancedAction::SetHistoryEnabled(_)
        | TerminalAdvancedAction::SetHistoryGhostTextEnabled(_)
        | TerminalAdvancedAction::SetHistoryCtrlRMode(_)
        | TerminalAdvancedAction::SetHistoryIgnoreSpacePrefix(_)
        | TerminalAdvancedAction::SetHistoryMaxEntries(_)
        | TerminalAdvancedAction::AddHistoryExcludePattern(_)
        | TerminalAdvancedAction::RemoveHistoryExcludePattern(_)
        | TerminalAdvancedAction::SetHistoryExcludeInputFocus(_)
        | TerminalAdvancedAction::SetHistoryExcludeInputSelection { .. }
        | TerminalAdvancedAction::ClearHistoryExcludeInput
        | TerminalAdvancedAction::RequestClearHistory
        | TerminalAdvancedAction::SetTermInputFocus(_)
        | TerminalAdvancedAction::SetTermInputSelection { .. }
        | TerminalAdvancedAction::ClearTermInput
        | TerminalAdvancedAction::SetWordSeparatorsInputFocus(_)
        | TerminalAdvancedAction::SetWordSeparatorsInputSelection { .. }
        | TerminalAdvancedAction::ClearWordSeparatorsInput => false,
        TerminalAdvancedAction::SetTerm(raw) => {
            let next = TerminalSettings::sanitize_term(raw);
            if settings.term == next {
                return false;
            }
            settings.term = next;
            true
        }
        TerminalAdvancedAction::SetWordSeparators(seps) => {
            if settings.word_separators == *seps {
                return false;
            }
            settings.word_separators.clone_from(seps);
            true
        }
        TerminalAdvancedAction::ResetWordSeparators => {
            let default_seps = pawsh_config::default_word_separators();
            if settings.word_separators == default_seps {
                return false;
            }
            settings.word_separators = default_seps;
            true
        }
        TerminalAdvancedAction::SetAmbiguousWidth(width) => {
            if settings.ambiguous_width == *width {
                return false;
            }
            settings.ambiguous_width = *width;
            true
        }
        TerminalAdvancedAction::SetMinimumContrastTenths(tenths) => {
            let next = (f32::from(*tenths) / 10.0).clamp(
                pawsh_core::MINIMUM_CONTRAST_DISABLED,
                pawsh_core::MINIMUM_CONTRAST_MAX,
            );
            if (settings.minimum_contrast - next).abs() < 0.01 {
                return false;
            }
            settings.minimum_contrast = next;
            true
        }
        TerminalAdvancedAction::SetExperimentalBidi(enabled) => {
            if settings.experimental_bidi == *enabled {
                return false;
            }
            settings.experimental_bidi = *enabled;
            true
        }
    }
}

pub(crate) fn dispatch_advanced_action(
    action: TerminalAdvancedAction,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(handler) = cx.try_global::<TerminalAdvancedActionHandler>().cloned() {
        (handler.0)(action, window, cx);
        return;
    }

    // Fallback when no explicit workbench handler is installed: persist cleanly via
    // `AppSharedContext::config_store` so external hot-reload / next load picks it up.
    if let Some(store) = cx
        .try_global::<crate::workspace_hub::AppSharedContext>()
        .map(|s| s.config_store.clone())
        && let Ok(mut cfg) = store.load_config()
        && apply_terminal_advanced_action(&mut cfg.terminal, &action)
    {
        if let Err(err) = store.save_config(&cfg) {
            tracing::warn!(error = %err, "failed to persist advanced terminal setting");
        } else if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
            cx.update_global::<crate::workspace_hub::AppSharedContext, _>(|shared, _| {
                shared.bump_ui_revision();
            });
        }
    }
}

/// Curated OpenType programming-font feature tags displayed as quick-toggle chips.
const OPENTYPE_FEATURE_CHIPS: &[(&str, AppSettingsKey)] = &[
    ("calt", AppSettingsKey::FontFeatureCalt),
    ("liga", AppSettingsKey::FontFeatureLiga),
    ("ss01", AppSettingsKey::FontFeatureSs01),
    ("ss02", AppSettingsKey::FontFeatureSs02),
    ("zero", AppSettingsKey::FontFeatureZero),
    ("cv01", AppSettingsKey::FontFeatureCv01),
    ("dlig", AppSettingsKey::FontFeatureDlig),
];

/// Transient UI input state owned by Core's `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub struct CoreTerminalUiState {
    pub font_input: TextEditState,
    pub font_input_focused: bool,
    pub bold_as_bright: bool,
    pub font_features_input: TextEditState,
    pub font_features_focused: bool,
    pub audio_bell_path_input: TextEditState,
    pub audio_bell_path_focused: bool,
    pub term_input: TextEditState,
    pub term_focused: bool,
    pub word_separators_input: TextEditState,
    pub word_separators_focused: bool,
    pub log_dir_input: TextEditState,
    pub log_dir_focused: bool,
    pub log_dir_dirty: bool,
    pub log_dir_error: Option<String>,
    pub log_dir_status: Option<String>,
    pub default_log_dir: Option<PathBuf>,
    pub working_dir_input: TextEditState,
    pub working_dir_focused: bool,
    pub working_dir_dirty: bool,
    pub working_dir_error: Option<String>,
    pub working_dir_status: Option<String>,
    pub legacy_rc_scanning: bool,
    pub legacy_rc_removing: bool,
    pub legacy_rc_scan_report: Option<LegacyRcScanReport>,
    pub legacy_rc_removal_report: Option<LegacyRcRemovalReport>,
    pub history_settings_snapshot: HistorySettings,
    pub history_exclude_input: TextEditState,
    pub history_exclude_focused: bool,
    pub history_exclude_error: Option<String>,
    pub history_entry_count: usize,
}

impl Default for CoreTerminalUiState {
    fn default() -> Self {
        Self {
            font_input: TextEditState::default(),
            font_input_focused: false,
            bold_as_bright: true,
            font_features_input: TextEditState::default(),
            font_features_focused: false,
            audio_bell_path_input: TextEditState::default(),
            audio_bell_path_focused: false,
            term_input: TextEditState::new(pawsh_config::default_term()),
            term_focused: false,
            word_separators_input: TextEditState::new(pawsh_config::default_word_separators()),
            word_separators_focused: false,
            log_dir_input: TextEditState::default(),
            log_dir_focused: false,
            log_dir_dirty: false,
            log_dir_error: None,
            log_dir_status: None,
            default_log_dir: None,
            working_dir_input: TextEditState::default(),
            working_dir_focused: false,
            working_dir_dirty: false,
            working_dir_error: None,
            working_dir_status: None,
            legacy_rc_scanning: false,
            legacy_rc_removing: false,
            legacy_rc_scan_report: None,
            legacy_rc_removal_report: None,
            history_settings_snapshot: HistorySettings::default(),
            history_exclude_input: TextEditState::default(),
            history_exclude_focused: false,
            history_exclude_error: None,
            history_entry_count: 0,
        }
    }
}

impl CoreTerminalUiState {
    /// Clears focus and collapses selection on all terminal settings text inputs.
    ///
    /// Returns `true` if any input had focus.
    pub fn clear_input_focus(&mut self) -> bool {
        let mut changed = false;
        if self.font_input_focused {
            self.font_input_focused = false;
            self.font_input.collapse_selection();
            changed = true;
        }
        if self.font_features_focused {
            self.font_features_focused = false;
            self.font_features_input.collapse_selection();
            changed = true;
        }
        if self.audio_bell_path_focused {
            self.audio_bell_path_focused = false;
            self.audio_bell_path_input.collapse_selection();
            changed = true;
        }
        if self.term_focused {
            self.term_focused = false;
            self.term_input.collapse_selection();
            changed = true;
        }
        if self.word_separators_focused {
            self.word_separators_focused = false;
            self.word_separators_input.collapse_selection();
            changed = true;
        }
        if self.log_dir_focused {
            self.log_dir_focused = false;
            self.log_dir_input.collapse_selection();
            changed = true;
        }
        if self.working_dir_focused {
            self.working_dir_focused = false;
            self.working_dir_input.collapse_selection();
            changed = true;
        }
        if self.history_exclude_focused {
            self.history_exclude_focused = false;
            self.history_exclude_input.collapse_selection();
            changed = true;
        }
        changed
    }

    /// Synchronizes unfocused terminal settings text inputs from `terminal`.
    pub fn sync_inputs_from_terminal(&mut self, terminal: &TerminalSettings) {
        if !self.font_features_focused {
            self.font_features_input = TextEditState::new(terminal.font_features.join(", "));
        }
        if !self.term_focused {
            self.term_input = TextEditState::new(terminal.effective_term());
        }
        if !self.word_separators_focused {
            self.word_separators_input = TextEditState::new(terminal.word_separators.clone());
        }
        if !self.audio_bell_path_focused {
            match &terminal.audio_bell {
                AudioBellMode::Custom(path) => {
                    self.audio_bell_path_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                }
                AudioBellMode::Off | AudioBellMode::System => {
                    self.audio_bell_path_input.clear();
                }
            }
        }
        if !self.working_dir_focused {
            match terminal.normalized_default_working_dir() {
                Some(path) => {
                    self.working_dir_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                }
                None => {
                    self.working_dir_input.clear();
                }
            }
            self.working_dir_dirty = false;
        }
    }

    /// Synchronizes unfocused custom log directory input from `logging`.
    pub fn sync_inputs_from_logging(&mut self, logging: &LogConfig) {
        if !self.log_dir_focused {
            match logging.normalized_log_dir() {
                Some(path) => {
                    self.log_dir_input = TextEditState::new(path.to_string_lossy().into_owned());
                }
                None => {
                    self.log_dir_input.clear();
                }
            }
            self.log_dir_dirty = false;
        }
    }
}

/// Renders Core's built-in `Terminal` preferences tab (localized in `en` & `zh-CN`).
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI terminal settings tab threads independent config slices, theme, and callback"
)]
pub fn render_terminal_tab(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    render_terminal_tab_with_highlight(
        ui,
        local_profiles,
        terminal,
        ui_settings,
        log_config,
        log_dir,
        i18n,
        theme,
        motion,
        on_action,
        None,
        None,
        None,
        None,
    )
}

/// Variant of [`render_terminal_tab`] supporting search-result section highlight & prepaint scroll.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI terminal settings tab threads independent config slices, theme, callback, and search highlight state"
)]
pub(crate) fn render_terminal_tab_with_highlight(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
    highlight_anchor: Option<&str>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
) -> AnyElement {
    let comp = &theme.components;
    let font_chain = terminal.font_chain();
    let wrap = |anchor: &'static str, el: AnyElement| {
        crate::core_settings::search::wrap_highlighted_section(
            anchor,
            highlight_anchor,
            content_scroll,
            viewport_bounds,
            pending_anchor_scroll,
            theme,
            el,
        )
    };

    let cb_bright = on_action.clone();
    let next_bright = !ui.bold_as_bright;
    let cursor_group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(render_cursor_style_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_cursor_blink_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(
            ToggleRow::new(
                "toggle-bold-as-bright",
                i18n.msg_shared(AppSettingsKey::ToggleBoldAsBright),
                ui.bold_as_bright,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_bright(CoreTerminalAction::SetBoldAsBright(next_bright), window, cx);
            }),
        );

    let typography_group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(render_font_size_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_line_height_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_font_ligatures_section(
            ui, terminal, i18n, theme, motion,
        ));

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(16.0))
        .child(wrap(
            "language",
            render_language_section(ui_settings, i18n, theme, motion, on_action),
        ))
        .child(wrap(
            "profiles",
            render_default_profile_section(
                terminal,
                local_profiles,
                i18n,
                theme,
                motion,
                on_action,
            ),
        ))
        .child(wrap(
            "working_dir",
            render_working_dir_section(ui, terminal, i18n, theme, motion, on_action),
        ))
        .child(wrap(
            "shell_integration",
            crate::core_settings::shell_integration_section::render_shell_integration_section(
                ui, terminal, i18n, theme, motion, on_action,
            ),
        ))
        .child(wrap(
            "fonts",
            render_font_fallback_section(ui, &font_chain, terminal, i18n, theme, motion, on_action),
        ))
        .child(wrap("typography", typography_group.into_any_element()))
        .child(wrap(
            "cursor",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    i18n.msg_shared(AppSettingsKey::CursorSection),
                    comp,
                ))
                .child(cursor_group)
                .into_any_element(),
        ));

    #[cfg(target_os = "macos")]
    {
        root = root.child(wrap(
            "keyboard",
            render_keyboard_section(terminal, i18n, theme, motion, on_action),
        ));
    }

    root.child(wrap(
        "clipboard",
        render_clipboard_section(terminal, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "paste_safety",
        render_paste_safety_section(terminal, i18n, theme, motion),
    ))
    .child(wrap(
        "audio_bell",
        render_audio_bell_section(ui, terminal, i18n, theme, motion),
    ))
    .child(wrap(
        "window_title",
        render_window_and_title_section(terminal, ui_settings, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "scrollback",
        render_scrollback_section(terminal, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "history",
        crate::core_settings::history_section::render_history_section(
            ui,
            &ui.history_settings_snapshot,
            i18n,
            theme,
            motion,
        ),
    ))
    .child(wrap(
        "emulation",
        crate::core_settings::terminal_emulation_section::render_emulation_section(
            ui, terminal, i18n, theme, motion,
        ),
    ))
    .child(wrap(
        "logging",
        render_logging_section(ui, log_config, log_dir, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "oobe",
        render_setup_wizard_section(i18n, theme, motion, on_action),
    ))
    .into_any_element()
}

#[cfg(target_os = "macos")]
fn render_keyboard_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mode = terminal.option_as_alt;

    let items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltLeft)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltRight)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltBoth)),
    ];
    let cb = on_action.clone();
    let segmented =
        SegmentedControl::new("term-option-as-alt-segmented", items, mode.to_index(), comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                cb(
                    CoreTerminalAction::SetOptionAsAlt(OptionAsAlt::from_index(idx)),
                    window,
                    cx,
                );
            });

    let desc_key = match mode {
        OptionAsAlt::None => AppSettingsKey::KeyboardOptionAsAltDescNone,
        OptionAsAlt::Left => AppSettingsKey::KeyboardOptionAsAltDescLeft,
        OptionAsAlt::Right => AppSettingsKey::KeyboardOptionAsAltDescRight,
        OptionAsAlt::Both => AppSettingsKey::KeyboardOptionAsAltDescBoth,
    };

    let group = SettingsGroup::new(comp).motion(*motion).child(
        SettingRow::new(
            "term-option-as-alt-row",
            i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltLabel),
            comp,
        )
        .subtitle(i18n.msg_shared(desc_key))
        .stacked(true)
        .control(segmented)
        .motion(*motion),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::KeyboardSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_clipboard_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let cb_copy = on_action.clone();
    let next_copy = !terminal.copy_on_select;
    let cb_smart_c = on_action.clone();
    let next_smart_c = !terminal.smart_ctrl_c;
    let cb_ctrl_v = on_action.clone();
    let next_ctrl_v = !terminal.ctrl_v_paste;
    let cb_osc52 = on_action.clone();
    let next_osc52 = !terminal.osc52_clipboard;

    let rc_choices = [
        RightClickAction::ContextMenu,
        RightClickAction::QuickCopyPaste,
        RightClickAction::Paste,
    ];
    let rc_idx = rc_choices
        .iter()
        .position(|&a| a == terminal.right_click_action)
        .unwrap_or(0);
    let rc_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickContextMenu)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickQuickCopyPaste)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickPaste)),
    ];
    let cb_rc = on_action.clone();
    let right_click_segmented =
        SegmentedControl::new("term-right-click-segmented", rc_items, rc_idx, comp)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = rc_choices.get(idx) {
                    cb_rc(CoreTerminalAction::SetRightClickAction(choice), window, cx);
                }
            });

    let mc_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickPaste)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickContextMenu)),
    ];
    let cb_mc = on_action.clone();
    let middle_click_segmented = SegmentedControl::new(
        "term-middle-click-segmented",
        mc_items,
        terminal.middle_click_action.to_index(),
        comp,
    )
    .size(ControlSize::Xs)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_mc(
            CoreTerminalAction::SetMiddleClickAction(MiddleClickAction::from_index(idx)),
            window,
            cx,
        );
    });

    let click_cursor_alt_key = if cfg!(target_os = "macos") {
        AppSettingsKey::ClipboardClickMoveCursorOption
    } else {
        AppSettingsKey::ClipboardClickMoveCursorAlt
    };
    let click_cursor_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorOff)),
        SegmentedItem::new(i18n.msg_shared(click_cursor_alt_key)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorClick)),
    ];
    let cb_click_cursor = on_action.clone();
    let click_cursor_segmented = SegmentedControl::new(
        "term-click-move-cursor-segmented",
        click_cursor_items,
        terminal.click_to_move_cursor.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_click_cursor(
            CoreTerminalAction::SetClickToMoveCursor(ClickToMoveCursorMode::from_index(idx)),
            window,
            cx,
        );
    });

    let mut group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-right-click-row",
                i18n.msg_shared(AppSettingsKey::ClipboardRightClickLabel),
                comp,
            )
            .stacked(true)
            .control(right_click_segmented)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "term-middle-click-row",
                i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickLabel),
                comp,
            )
            .stacked(true)
            .control(middle_click_segmented)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "term-click-move-cursor-row",
                i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorLabel),
                comp,
            )
            .stacked(true)
            .control(click_cursor_segmented)
            .motion(*motion),
        );

    group = group.child(
        ToggleRow::new(
            "toggle-copy-on-select",
            i18n.msg_shared(AppSettingsKey::ToggleCopyOnSelect),
            terminal.copy_on_select,
            comp,
        )
        .motion(*motion)
        .on_toggle(move |window, cx| {
            cb_copy(CoreTerminalAction::SetCopyOnSelect(next_copy), window, cx);
        }),
    );

    #[cfg(not(target_os = "macos"))]
    {
        group = group
            .child(
                ToggleRow::new(
                    "toggle-smart-ctrl-c",
                    i18n.msg_shared(AppSettingsKey::ToggleSmartCtrlC),
                    terminal.smart_ctrl_c,
                    comp,
                )
                .subtitle(i18n.msg_shared(AppSettingsKey::ToggleSmartCtrlCDesc))
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_smart_c(CoreTerminalAction::SetSmartCtrlC(next_smart_c), window, cx);
                }),
            )
            .child(
                ToggleRow::new(
                    "toggle-ctrl-v-paste",
                    i18n.msg_shared(AppSettingsKey::ToggleCtrlVPaste),
                    terminal.ctrl_v_paste,
                    comp,
                )
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_ctrl_v(CoreTerminalAction::SetCtrlVPaste(next_ctrl_v), window, cx);
                }),
            );
    }

    #[cfg(target_os = "macos")]
    let _ = (cb_smart_c, next_smart_c, cb_ctrl_v, next_ctrl_v);

    group = group.child(
        ToggleRow::new(
            "toggle-osc52-clipboard",
            i18n.msg_shared(AppSettingsKey::ToggleOsc52Clipboard),
            terminal.osc52_clipboard,
            comp,
        )
        .motion(*motion)
        .on_toggle(move |window, cx| {
            cb_osc52(
                CoreTerminalAction::SetOsc52Clipboard(next_osc52),
                window,
                cx,
            );
        }),
    );

    let policy_choices = [
        ClipboardReadPolicy::Disabled,
        ClipboardReadPolicy::Prompt,
        ClipboardReadPolicy::Allow,
    ];
    let policy_idx = policy_choices
        .iter()
        .position(|&p| p == terminal.clipboard_read_policy)
        .unwrap_or(0);
    let policy_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyDisabled)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyPrompt)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyAllow)),
    ];
    let osc52_read_segmented = SegmentedControl::new(
        "term-osc52-read-policy-segmented",
        policy_items,
        policy_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&choice) = policy_choices.get(idx) {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetClipboardReadPolicy(choice),
                window,
                cx,
            );
        }
    });

    group = group.child(
        SettingRow::new(
            "term-osc52-read-policy-row",
            i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyLabel),
            comp,
        )
        .control(osc52_read_segmented)
        .motion(*motion),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::ClipboardSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_font_ligatures_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let next_ligatures = !terminal.font_ligatures;

    let mut feature_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, &(tag, label_key)) in OPENTYPE_FEATURE_CHIPS.iter().enumerate() {
        let active = terminal.font_features.iter().any(|f| f == tag);
        let current_features = terminal.font_features.clone();
        feature_chips = feature_chips.child(
            Chip::new(("ot-feature-chip", idx), tag, comp)
                .size(ControlSize::Sm)
                .active(active)
                .disabled(!terminal.font_ligatures)
                .tooltip(i18n.msg_shared(label_key))
                .motion(*motion)
                .on_click(move |window, cx| {
                    let mut next = current_features.clone();
                    if let Some(pos) = next.iter().position(|f| f == tag) {
                        next.remove(pos);
                    } else {
                        next.push(tag.to_string());
                    }
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetFontFeatures(next),
                        window,
                        cx,
                    );
                }),
        );
    }

    let display_features = if ui.font_features_focused || !ui.font_features_input.is_empty() {
        ui.font_features_input.clone()
    } else {
        let mut seeded = TextEditState::default();
        seeded.set_text(terminal.font_features.join(", "));
        seeded
    };
    let pending_csv = display_features.text().to_string();

    let features_input = TextInput::from_state("font-features-input", &display_features, comp)
        .placeholder("calt, liga, ss01")
        .focused(ui.font_features_focused)
        .disabled(!terminal.font_ligatures)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputFocus(true),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            dispatch_advanced_action(TerminalAdvancedAction::ClearFontFeaturesInput, window, cx);
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeatures(Vec::new()),
                window,
                cx,
            );
        });

    let apply_features_btn = Button::new(
        "apply-font-features-btn",
        i18n.msg_shared(AppSettingsKey::ActionApply),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .disabled(!terminal.font_ligatures)
    .motion(*motion)
    .on_click(move |window, cx| {
        let parsed = parse_font_features_list(&pending_csv);
        dispatch_advanced_action(TerminalAdvancedAction::SetFontFeatures(parsed), window, cx);
    });

    let features_control = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(features_input))
                .child(div().flex_shrink_0().child(apply_features_btn)),
        )
        .child(feature_chips);

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            ToggleRow::new(
                "toggle-font-ligatures",
                i18n.msg_shared(AppSettingsKey::FontLigatures),
                terminal.font_ligatures,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetFontLigatures(next_ligatures),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div()
                .w_full()
                .border_t_1()
                .border_color(theme.divider_hairline)
                .child(
                    SettingRow::new(
                        "font-features-row",
                        i18n.msg_shared(AppSettingsKey::FontOpenTypeFeatures),
                        comp,
                    )
                    .indent(true)
                    .disabled(!terminal.font_ligatures)
                    .stacked(true)
                    .control(features_control)
                    .motion(*motion),
                ),
        )
        .into_any_element()
}

fn render_paste_safety_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let safety = &terminal.paste_safety;

    let next_confirm = !safety.confirm_multiline;
    let next_skip_bracketed = !safety.skip_when_bracketed_paste;
    let next_always_protected = !safety.always_confirm_in_protected_env;

    let threshold = safety.multiline_threshold.clamp(
        PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
        PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
    );
    let dec_val = threshold
        .saturating_sub(1)
        .max(PasteSafetySettings::MIN_MULTILINE_THRESHOLD);
    let inc_val = threshold
        .saturating_add(1)
        .min(PasteSafetySettings::MAX_MULTILINE_THRESHOLD);

    let threshold_disabled = !safety.confirm_multiline;
    let threshold_presets: [usize; 4] = [2, 3, 5, 10];
    let mut preset_chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, lines) in threshold_presets.into_iter().enumerate() {
        let label = i18n.fmt_shared(AppSettingsKey::paste_safety_lines(lines));
        preset_chips = preset_chips.child(
            Chip::new(("paste-threshold-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(threshold == lines && !threshold_disabled)
                .disabled(threshold_disabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetPasteMultilineThreshold(lines),
                        window,
                        cx,
                    );
                }),
        );
    }

    let threshold_display = i18n.fmt_shared(AppSettingsKey::paste_safety_lines(threshold));

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "toggle-paste-confirm-multiline",
                i18n.msg_shared(AppSettingsKey::PasteSafetyConfirmMultiline),
                safety.confirm_multiline,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteConfirmMultiline(next_confirm),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .pl(ui_rem(comp.metrics.row_indent_pl))
                .pr(ui_rem(comp.metrics.row_pad_x))
                .py(ui_rem(comp.metrics.row_pad_y))
                .flex()
                .flex_col()
                .gap(ui_rem(7.0))
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if threshold_disabled {
                                    comp.disabled_text()
                                } else {
                                    theme.text
                                })
                                .child(i18n.msg_shared(AppSettingsKey::PasteSafetyThresholdLabel)),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                NumericStepper::new(
                                    "paste-threshold-stepper",
                                    threshold_display,
                                    IconName::Minus,
                                    IconName::Plus,
                                    comp,
                                )
                                .tooltips(
                                    i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                                    i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                                )
                                .size(ControlSize::Sm)
                                .min_value_width(58.0)
                                .disabled(threshold_disabled)
                                .can_decrement(
                                    threshold > PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
                                )
                                .can_increment(
                                    threshold < PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
                                )
                                .motion(*motion)
                                .on_decrement(move |window, cx| {
                                    dispatch_advanced_action(
                                        TerminalAdvancedAction::SetPasteMultilineThreshold(dec_val),
                                        window,
                                        cx,
                                    );
                                })
                                .on_increment(move |window, cx| {
                                    dispatch_advanced_action(
                                        TerminalAdvancedAction::SetPasteMultilineThreshold(inc_val),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                        ),
                )
                .child(preset_chips),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-skip-bracketed",
                i18n.msg_shared(AppSettingsKey::PasteSafetySkipBracketed),
                safety.skip_when_bracketed_paste,
                comp,
            )
            .indent(true)
            .disabled(threshold_disabled)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(next_skip_bracketed),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-always-protected",
                i18n.msg_shared(AppSettingsKey::PasteSafetyAlwaysProtected),
                safety.always_confirm_in_protected_env,
                comp,
            )
            .indent(true)
            .disabled(threshold_disabled)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(
                        next_always_protected,
                    ),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::PasteSafetySection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_audio_bell_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;

    let (active_idx, current_custom_path) = match &terminal.audio_bell {
        AudioBellMode::Off => (0usize, String::new()),
        AudioBellMode::System => (1usize, String::new()),
        AudioBellMode::Custom(path) => (2usize, path.to_string_lossy().into_owned()),
    };

    let bell_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeSystem)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeCustom)),
    ];

    let saved_path_for_switch = if !ui.audio_bell_path_input.text().trim().is_empty() {
        ui.audio_bell_path_input.text().trim().to_string()
    } else if !current_custom_path.is_empty() {
        current_custom_path.clone()
    } else {
        "bell.wav".to_string()
    };

    let bell_segmented =
        SegmentedControl::new("term-audio-bell-segmented", bell_items, active_idx, comp)
            .size(ControlSize::Xs)
            .compact()
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                let next_mode = match idx {
                    0 => AudioBellMode::Off,
                    1 => AudioBellMode::System,
                    _ => AudioBellMode::Custom(PathBuf::from(saved_path_for_switch.clone())),
                };
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(next_mode),
                    window,
                    cx,
                );
            });

    let next_visual_bell = !terminal.visual_bell;
    let mut group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "term-visual-bell-toggle",
                i18n.msg_shared(AppSettingsKey::VisualBellTitle),
                terminal.visual_bell,
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::VisualBellSubtitle))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetVisualBell(next_visual_bell),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "term-audio-bell-row",
                i18n.msg_shared(AppSettingsKey::AudioBellModeLabel),
                comp,
            )
            .stacked(true)
            .control(bell_segmented)
            .motion(*motion),
        );

    if matches!(terminal.audio_bell, AudioBellMode::Custom(_)) {
        let display_path = if ui.audio_bell_path_focused || !ui.audio_bell_path_input.is_empty() {
            ui.audio_bell_path_input.clone()
        } else {
            let mut seeded = TextEditState::default();
            seeded.set_text(current_custom_path);
            seeded
        };
        let pending_path = display_path.text().trim().to_string();

        let path_input = TextInput::from_state("audio-bell-path-input", &display_path, comp)
            .placeholder(i18n.msg_shared(AppSettingsKey::AudioBellPathPlaceholder))
            .focused(ui.audio_bell_path_focused)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
            .motion(*motion)
            .on_focus(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputFocus(true),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::ClearAudioBellPathInput,
                    window,
                    cx,
                );
            });

        let apply_path_btn = Button::new(
            "apply-audio-bell-path-btn",
            i18n.msg_shared(AppSettingsKey::ActionApply),
            comp,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .disabled(pending_path.is_empty())
        .motion(*motion)
        .on_click(move |window, cx| {
            if !pending_path.is_empty() {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
                        pending_path.clone(),
                    ))),
                    window,
                    cx,
                );
            }
        });

        group = group.child(
            SettingRow::new(
                "audio-bell-path-row",
                i18n.msg_shared(AppSettingsKey::AudioBellCustomFile),
                comp,
            )
            .indent(true)
            .stacked(true)
            .control(
                div()
                    .w_full()
                    .flex()
                    .items_stretch()
                    .gap(ui_rem(6.0))
                    .child(div().flex_1().min_w(ui_rem(0.0)).child(path_input))
                    .child(div().flex_shrink_0().child(apply_path_btn)),
            )
            .motion(*motion),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::AudioBellSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_window_and_title_section(
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let close_choices = [
        WindowCloseBehavior::ConfirmWhenActive,
        WindowCloseBehavior::ExitImmediately,
    ];
    let close_idx = close_choices
        .iter()
        .position(|&b| b == ui_settings.window_close_behavior)
        .unwrap_or(0);
    let close_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorConfirm)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorExitNow)),
    ];
    let cb_close = on_action.clone();
    let close_segmented =
        SegmentedControl::new("term-window-close-segmented", close_items, close_idx, comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = close_choices.get(idx) {
                    cb_close(
                        CoreTerminalAction::SetWindowCloseBehavior(choice),
                        window,
                        cx,
                    );
                }
            });

    let cb_show_cmd = on_action.clone();
    let next_show_cmd = !terminal.show_running_command_in_title;

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-window-close-row",
                i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorLabel),
                comp,
            )
            .stacked(true)
            .control(close_segmented)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "toggle-show-running-command-in-title",
                i18n.msg_shared(AppSettingsKey::ToggleShowRunningCommandInTitle),
                terminal.show_running_command_in_title,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_show_cmd(
                    CoreTerminalAction::SetShowRunningCommandInTitle(next_show_cmd),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::WindowSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_language_section(
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_locale = ui_settings.resolved_locale();
    let badge = if ui_settings.locale.is_none() {
        i18n.fmt_shared(AppSettingsKey::language_auto_hint(
            active_locale.native_name(),
        ))
    } else {
        SharedString::new_static(active_locale.native_name())
    };

    let choices: [Option<Locale>; 3] = [None, Some(Locale::En), Some(Locale::ZhCn)];
    let active_idx = choices
        .iter()
        .position(|&c| c == ui_settings.locale)
        .unwrap_or(0);
    let items = vec![
        SegmentedItem::new(i18n.msg_shared(CoreKey::LanguageFollowSystem)),
        SegmentedItem::new(Locale::En.native_name()),
        SegmentedItem::new(Locale::ZhCn.native_name()),
    ];
    let cb = on_action.clone();
    let segmented = SegmentedControl::new("term-language-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                cb(CoreTerminalAction::SetLocale(choice), window, cx);
            }
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::LanguageSection), comp)
                .trailing(badge),
        )
        .child(
            SettingsGroup::new(comp).motion(*motion).child(
                div()
                    .w_full()
                    .px(ui_rem(comp.metrics.row_pad_x))
                    .py(ui_rem(comp.metrics.row_pad_y + 2.0))
                    .child(segmented),
            ),
        )
        .into_any_element()
}

fn render_default_profile_section(
    terminal: &TerminalSettings,
    catalog: &LocalProfileCatalog,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let count = catalog.profiles.len();
    let badge = if catalog.has_windows_terminal_profiles() {
        i18n.fmt_shared(AppSettingsKey::profiles_source_wt(count))
    } else {
        i18n.fmt_shared(AppSettingsKey::profiles_source_system(count))
    };

    let cb_refresh = on_action.clone();
    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::ProfilesSection), comp)
        .badge(Badge::new(badge, comp))
        .trailing_element(
            Button::new(
                "profiles-settings-refresh",
                i18n.msg_shared(AppSettingsKey::ProfilesRefresh),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_refresh(CoreTerminalAction::RefreshLocalProfiles, window, cx);
            }),
        );

    let mut list = div()
        .id("default-profile-list")
        .w_full()
        .max_h(ui_rem(220.0))
        .overflow_y_scroll()
        .rounded(ui_rem(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col();

    let is_auto = terminal.default_profile.is_none();
    let cb_auto = on_action.clone();
    let accent_hover_bg = comp.accent_subtle_hover();
    let auto_base_bg = if is_auto {
        theme.accent_subtle_bg
    } else {
        rgb_to_hsla(theme.palette.colors.surface, 0.0)
    };
    let auto_hover_bg = if is_auto {
        accent_hover_bg
    } else {
        theme.control_hover_bg
    };
    let auto_label = i18n.msg_shared(AppSettingsKey::ProfilesAutoDefault);
    let auto_accent = theme.accent;
    let auto_text = theme.text;
    let auto_muted = theme.text_muted;
    list = list.child(with_hover_motion(
        "profile-default-auto-hover",
        true,
        motion,
        move |hover_t| {
            div()
                .id("profile-default-auto")
                .w_full()
                .min_h(ui_rem(34.0))
                .px(ui_rem(9.0))
                .py(ui_rem(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .bg(lerp_hsla(auto_base_bg, auto_hover_bg, hover_t))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cb_auto(CoreTerminalAction::SetDefaultProfile(None), window, cx);
                })
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(ui_rem(7.0))
                        .min_w(ui_rem(0.0))
                        .child(render_icon(
                            IconName::Terminal,
                            13.0,
                            if is_auto { auto_accent } else { auto_muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(if is_auto {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_auto { auto_text } else { auto_muted })
                                .whitespace_nowrap()
                                .truncate()
                                .child(auto_label),
                        ),
                )
                .child(if is_auto {
                    render_icon(IconName::Check, ICON_SM, auto_accent).into_any_element()
                } else {
                    div()
                        .w(ui_rem(ICON_SM))
                        .h(ui_rem(ICON_SM))
                        .flex_shrink_0()
                        .into_any_element()
                })
        },
    ));

    if catalog.profiles.is_empty() {
        list = list.child(
            div()
                .w_full()
                .px(ui_rem(9.0))
                .py(ui_rem(8.0))
                .border_t_1()
                .border_color(theme.divider_hairline)
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::ProfilesEmpty)),
        );
    } else {
        for (idx, profile) in catalog.profiles.iter().enumerate() {
            let selected = terminal
                .default_profile
                .as_deref()
                .is_some_and(|pref| pref.eq_ignore_ascii_case(&profile.id));
            let has_custom_appearance =
                profile.appearance.as_ref().is_some_and(|ov| !ov.is_empty());
            let cb_sel = on_action.clone();
            let cb_customize = on_action.clone();
            let pid = profile.id.clone();
            let pid_customize = profile.id.clone();
            let customize_tooltip = i18n.msg_shared(AppSettingsKey::ProfileAppearanceCustomize);
            let custom_badge_label = i18n.msg_shared(AppSettingsKey::ProfileAppearanceCustomBadge);
            let row_motion = *motion;
            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => comp.warning,
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            let row_base_bg = if selected {
                theme.accent_subtle_bg
            } else {
                rgb_to_hsla(theme.palette.colors.surface, 0.0)
            };
            let row_hover_bg = if selected {
                accent_hover_bg
            } else {
                theme.control_hover_bg
            };
            let divider_hairline = theme.divider_hairline;
            let row_text = theme.text;
            let row_muted = theme.text_muted;
            let row_accent = theme.accent;
            let profile_name = profile.name.clone();
            let profile_kind = profile.kind;
            let kind_label = profile_kind.label();
            let comp_copy = *comp;

            list = list.child(with_hover_motion(
                ("profile-default-row-hover", idx),
                true,
                motion,
                move |hover_t| {
                    let mut left_cluster = div()
                        .id(("profile-default-row-select", idx))
                        .flex()
                        .items_center()
                        .gap(ui_rem(7.0))
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cb_sel(
                                CoreTerminalAction::SetDefaultProfile(Some(pid.clone())),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(
                            crate::workbench::titlebar::local_profile_icon(profile_kind),
                            13.0,
                            icon_color,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected { row_text } else { row_muted })
                                .whitespace_nowrap()
                                .truncate()
                                .child(profile_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(Badge::new(kind_label, &comp_copy)),
                        );
                    if has_custom_appearance {
                        left_cluster = left_cluster.child(
                            div().flex_shrink_0().child(
                                Badge::new(custom_badge_label, &comp_copy)
                                    .tone(Tone::Accent)
                                    .icon(IconName::Palette)
                                    .size(ControlSize::Xs),
                            ),
                        );
                    }

                    let cb_edit = cb_customize.clone();
                    let edit_pid = pid_customize.clone();
                    div()
                        .id(("profile-default-row", idx))
                        .w_full()
                        .min_h(ui_rem(34.0))
                        .px(ui_rem(9.0))
                        .py(ui_rem(6.0))
                        .border_t_1()
                        .border_color(divider_hairline)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(6.0))
                        .bg(lerp_hsla(row_base_bg, row_hover_bg, hover_t))
                        .child(left_cluster)
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(ui_rem(4.0))
                                .child(
                                    IconButton::new(
                                        ("profile-appearance-edit-btn", idx),
                                        IconName::Palette,
                                        &comp_copy,
                                    )
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(ICON_SM - 1.0)
                                    .active(has_custom_appearance)
                                    .tooltip(customize_tooltip)
                                    .motion(row_motion)
                                    .on_click(
                                        move |window, cx| {
                                            cb_edit(
                                                CoreTerminalAction::OpenProfileAppearanceEditor(
                                                    edit_pid.clone(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .child(if selected {
                                    render_icon(IconName::Check, ICON_SM, row_accent)
                                        .into_any_element()
                                } else {
                                    div()
                                        .w(ui_rem(ICON_SM))
                                        .h(ui_rem(ICON_SM))
                                        .flex_shrink_0()
                                        .into_any_element()
                                }),
                        )
                },
            ));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(header)
        .child(list.smooth_scroll())
        .into_any_element()
}

fn render_working_dir_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mode = terminal.new_session_working_dir_mode;

    let mode_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeProfileDefault)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeReuseCurrent)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeCustom)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeAskEveryTime)),
    ];
    let cb_mode = on_action.clone();
    let mode_segmented = SegmentedControl::new(
        "term-working-dir-mode-segmented",
        mode_items,
        mode.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_mode(
            CoreTerminalAction::SetNewSessionWorkingDirMode(NewSessionWorkingDirMode::from_index(
                idx,
            )),
            window,
            cx,
        );
    });

    let mode_desc_key = match mode {
        NewSessionWorkingDirMode::ProfileDefault => {
            AppSettingsKey::WorkingDirModeDescProfileDefault
        }
        NewSessionWorkingDirMode::ReuseCurrent => AppSettingsKey::WorkingDirModeDescReuseCurrent,
        NewSessionWorkingDirMode::Custom => AppSettingsKey::WorkingDirModeDescCustom,
        NewSessionWorkingDirMode::AskEveryTime => AppSettingsKey::WorkingDirModeDescAskEveryTime,
    };

    let mut group = SettingsGroup::new(comp).motion(*motion).child(
        SettingRow::new(
            "term-working-dir-mode-row",
            i18n.msg_shared(AppSettingsKey::WorkingDirModeLabel),
            comp,
        )
        .subtitle(i18n.msg_shared(mode_desc_key))
        .stacked(true)
        .control(mode_segmented)
        .motion(*motion),
    );

    if mode == NewSessionWorkingDirMode::Custom {
        let saved_str = terminal
            .normalized_default_working_dir()
            .map_or_default(|p| p.to_string_lossy().into_owned());
        let has_saved = !saved_str.is_empty();
        let display_state =
            if ui.working_dir_focused || ui.working_dir_dirty || ui.working_dir_error.is_some() {
                ui.working_dir_input.clone()
            } else if has_saved {
                TextEditState::new(saved_str.clone())
            } else {
                TextEditState::default()
            };

        let pending_raw = display_state.text().to_string();
        let pending_trimmed = pending_raw.trim().to_string();
        let can_apply = pending_trimmed != saved_str || ui.working_dir_error.is_some();

        let cb_focus = on_action.clone();
        let cb_select = on_action.clone();
        let cb_clear = on_action.clone();
        let dir_input = TextInput::from_state("term-working-dir-input", &display_state, comp)
            .placeholder(i18n.msg_shared(AppSettingsKey::WorkingDirCustomPlaceholder))
            .focused(ui.working_dir_focused)
            .invalid(ui.working_dir_error.is_some())
            .monospace(true)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
            .motion(*motion)
            .on_focus(move |window, cx| {
                cb_focus(
                    CoreTerminalAction::SetWorkingDirInputFocus(true),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                cb_select(
                    CoreTerminalAction::SetWorkingDirInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                cb_clear(CoreTerminalAction::ClearWorkingDirInput, window, cx);
            });

        let cb_apply = on_action.clone();
        let apply_btn = Button::new(
            "apply-working-dir-btn",
            i18n.msg_shared(AppSettingsKey::ActionApply),
            comp,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .disabled(!can_apply)
        .motion(*motion)
        .on_click(move |window, cx| {
            let normalized = TerminalSettings::normalize_working_dir(&pending_raw);
            cb_apply(
                CoreTerminalAction::SetDefaultWorkingDir(normalized),
                window,
                cx,
            );
        });

        let cb_browse = on_action.clone();
        let browse_btn = Button::new(
            "browse-working-dir-btn",
            i18n.msg_shared(AppSettingsKey::WorkingDirBrowse),
            comp,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::FolderOpen)
        .motion(*motion)
        .on_click(move |window, cx| {
            cb_browse(CoreTerminalAction::BrowseDefaultWorkingDir, window, cx);
        });

        let mut action_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .child(browse_btn);

        if has_saved {
            let cb_reset = on_action.clone();
            action_row = action_row.child(
                Button::new(
                    "clear-working-dir-btn",
                    i18n.msg_shared(AppSettingsKey::WorkingDirReset),
                    comp,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_reset(CoreTerminalAction::ClearDefaultWorkingDir, window, cx);
                }),
            );
        }

        let mut custom_control = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_stretch()
                    .gap(ui_rem(6.0))
                    .child(div().flex_1().min_w(ui_rem(0.0)).child(dir_input))
                    .child(div().flex_shrink_0().child(apply_btn)),
            )
            .child(action_row);

        if let Some(ref err_msg) = ui.working_dir_error {
            let (bg, fg, border) = comp.tone_colors(Tone::Danger);
            custom_control = custom_control.child(
                div()
                    .id("working-dir-error-hint")
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .rounded(ui_rem(comp.radius_sm))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_start()
                    .gap(ui_rem(6.0))
                    .child(div().flex_shrink_0().pt(ui_rem(1.0)).child(render_icon(
                        IconName::AlertCircle,
                        ICON_SM,
                        fg,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(fg)
                            .child(err_msg.clone()),
                    ),
            );
        } else if let Some(ref status_msg) = ui.working_dir_status {
            let (_, fg, _) = comp.tone_colors(Tone::Success);
            custom_control = custom_control.child(
                div()
                    .id("working-dir-status-hint")
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(5.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(render_icon(IconName::Check, 12.0, fg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(fg)
                            .child(status_msg.clone()),
                    ),
            );
        }

        let mut custom_row = SettingRow::new(
            "term-working-dir-custom-row",
            i18n.msg_shared(AppSettingsKey::WorkingDirCustomLabel),
            comp,
        )
        .indent(true)
        .stacked(true)
        .control(custom_control)
        .motion(*motion);
        if has_saved {
            custom_row = custom_row.badge(i18n.msg_shared(CoreKey::CommonCustom));
        }
        group = group.child(custom_row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(SectionHeader::new(
            i18n.msg_shared(AppSettingsKey::WorkingDirSection),
            comp,
        ))
        .child(group)
        .into_any_element()
}

fn render_font_fallback_section(
    ui: &CoreTerminalUiState,
    chain: &[String],
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_reset = on_action.clone();
    let is_default_chain = chain == TerminalSettings::default().font_chain().as_slice();
    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::FontSection), comp)
        .trailing_element(
            Button::new(
                "font-chain-reset",
                i18n.msg_shared(CoreKey::ActionReset),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .disabled(is_default_chain)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreTerminalAction::ResetFontChain, window, cx);
            }),
        );

    let chain_len = chain.len();
    let mut chain_list = div()
        .w_full()
        .rounded(ui_rem(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (idx, family) in chain.iter().enumerate() {
        let is_primary = idx == 0;
        let can_up = idx > 0;
        let can_down = idx + 1 < chain_len;
        let can_remove = chain_len > 1;
        let role_label = i18n.msg_shared(classify_font_role_key(family, is_primary));

        let cb_up = on_action.clone();
        let cb_down = on_action.clone();
        let cb_remove = on_action.clone();

        let font_row_hover_bg = theme.control_hover_bg;
        let divider_hairline = theme.divider_hairline;
        let row_bg_primary = theme.accent_subtle_bg;
        let row_bg_pill = theme.pill_bg;
        let row_accent = theme.accent;
        let row_text = theme.text;
        let row_muted = theme.text_muted;
        let family_label = family.clone();
        let comp_copy = *comp;
        let motion_copy = *motion;
        let move_up_tip = i18n.msg_shared(AppSettingsKey::TooltipFontMoveUp);
        let move_down_tip = i18n.msg_shared(AppSettingsKey::TooltipFontMoveDown);
        let remove_tip = i18n.msg_shared(AppSettingsKey::TooltipFontRemove);

        let row = with_hover_motion(
            ("font-chain-row-hover", idx),
            true,
            motion,
            move |hover_t| {
                let mut row = div()
                    .id(("font-chain-row", idx))
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .bg(lerp_hsla(
                        gpui_kit::transparent_black(),
                        font_row_hover_bg,
                        hover_t,
                    ))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(
                                div()
                                    .w(ui_rem(18.0))
                                    .h(ui_rem(18.0))
                                    .rounded(ui_rem(5.0))
                                    .flex_shrink_0()
                                    .bg(if is_primary {
                                        row_bg_primary
                                    } else {
                                        row_bg_pill
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(ui_rem(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_primary { row_accent } else { row_muted })
                                    .child(format!("{}", idx + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(6.0))
                                    .child(
                                        div()
                                            .min_w(ui_rem(0.0))
                                            .text_size(ui_rem(12.0))
                                            .font_weight(if is_primary {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(row_text)
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(family_label),
                                    )
                                    .child(div().flex_shrink_0().child(
                                        Badge::new(role_label, &comp_copy).tone(if is_primary {
                                            Tone::Accent
                                        } else {
                                            Tone::Neutral
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui_rem(2.0))
                            .flex_shrink_0()
                            .child(
                                IconButton::new(
                                    ("font-move-up", idx),
                                    IconName::ArrowUp,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_up)
                                .tooltip(move_up_tip)
                                .motion(motion_copy)
                                .on_click(move |window, cx| {
                                    cb_up(
                                        CoreTerminalAction::MoveFont {
                                            from: idx,
                                            to: idx.saturating_sub(1),
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(
                                    ("font-move-down", idx),
                                    IconName::ArrowDown,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_down)
                                .tooltip(move_down_tip)
                                .motion(motion_copy)
                                .on_click(move |window, cx| {
                                    cb_down(
                                        CoreTerminalAction::MoveFont {
                                            from: idx,
                                            to: idx + 1,
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(("font-remove", idx), IconName::Close, &comp_copy)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(ICON_SM)
                                    .disabled(!can_remove)
                                    .tooltip(remove_tip)
                                    .motion(motion_copy)
                                    .on_click(move |window, cx| {
                                        cb_remove(
                                            CoreTerminalAction::RemoveFontAt(idx),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                    );

                if idx > 0 {
                    row = row.border_t_1().border_color(divider_hairline);
                }
                row
            },
        );
        chain_list = chain_list.child(row);
    }

    let font_focused = ui.font_input_focused;
    let pending_family = ui.font_input.text().trim().to_string();
    let is_empty_input = pending_family.is_empty();
    let cb_focus = on_action.clone();
    let cb_select = on_action.clone();
    let cb_clear = on_action.clone();
    let cb_add = on_action.clone();

    let add_btn = Button::new(
        "add-custom-font-btn",
        i18n.msg_shared(AppSettingsKey::FontAdd),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .icon(IconName::Plus)
    .disabled(is_empty_input)
    .motion(*motion)
    .on_click(move |window, cx| {
        if !pending_family.is_empty() {
            cb_add(
                CoreTerminalAction::AddFontFallback(pending_family.clone()),
                window,
                cx,
            );
        }
    });

    let font_input_field = TextInput::from_state("custom-font-input", &ui.font_input, comp)
        .placeholder(i18n.msg_shared(AppSettingsKey::FontInputPlaceholder))
        .focused(font_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            cb_select(
                CoreTerminalAction::SetFontInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearFontInput, window, cx);
        });

    let add_row = div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(ui_rem(6.0))
        .child(div().flex_1().min_w(ui_rem(0.0)).child(font_input_field))
        .child(div().flex_shrink_0().child(add_btn));

    let preset_groups = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(render_preset_group(
            0,
            i18n.msg_shared(AppSettingsKey::FontGroupIcon),
            TerminalSettings::ICON_FONT_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            1,
            i18n.msg_shared(AppSettingsKey::FontGroupMono),
            TerminalSettings::ENGLISH_MONO_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            2,
            i18n.msg_shared(AppSettingsKey::FontGroupCjk),
            TerminalSettings::CJK_FONT_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ));

    let specimen = render_multi_script_specimen(chain, terminal, i18n, theme);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(chain_list)
        .child(add_row)
        .child(preset_groups)
        .child(specimen)
        .into_any_element()
}

fn render_preset_group(
    group_idx: usize,
    title: SharedString,
    presets: &[&'static str],
    active_chain: &[String],
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mut chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, &preset) in presets.iter().enumerate() {
        let already_added = active_chain.iter().any(|f| f.eq_ignore_ascii_case(preset));
        let cb = on_action.clone();
        let family_owned = preset.to_string();
        let chip_key = (group_idx << 8) | idx;

        let mut chip = Chip::new(("font-preset", chip_key), preset, comp)
            .size(ControlSize::Sm)
            .icon(if already_added {
                IconName::Check
            } else {
                IconName::Plus
            })
            .active(already_added)
            .motion(*motion);

        if !already_added {
            chip = chip.on_click(move |window, cx| {
                cb(
                    CoreTerminalAction::AddFontFallback(family_owned.clone()),
                    window,
                    cx,
                );
            });
        }
        chips = chips.child(chip);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(chips)
        .into_any_element()
}

fn render_multi_script_specimen(
    chain: &[String],
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let preview_font =
        specimen_font_for_chain(chain, terminal.font_ligatures, &terminal.font_features);
    let preview_px = terminal.font_size.clamp(11.5, 15.5);
    let c = &theme.palette.colors;
    let ansi = &theme.palette.ansi;

    let cascade_summary = chain
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(" → ");
    let cascade_label = if chain.len() > 3 {
        format!("{cascade_summary} +{}", chain.len() - 3)
    } else {
        cascade_summary
    };

    div()
        .w_full()
        .p(ui_rem(10.0))
        .rounded(ui_rem(theme.components.radius_md))
        .overflow_hidden()
        .bg(rgb_to_hsla(c.term_bg, 0.92))
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col()
        .gap(ui_rem(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb_to_hsla(c.term_fg, 0.62))
                        .child(i18n.msg_shared(AppSettingsKey::FontSpecimenTitle)),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(10.0))
                        .text_color(rgb_to_hsla(c.term_fg, 0.52))
                        .whitespace_nowrap()
                        .truncate()
                        .child(cascade_label),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font.clone())
                .text_size(ui_rem(preview_px))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.magenta, 1.0))
                        .child("fn"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(c.accent, 1.0))
                        .child("main()"),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(c.term_fg, 1.0))
                        .child("· 0O1lI -> !== >= :: Ok(())"),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font)
                .text_size(ui_rem(preview_px))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.green, 1.0))
                        .child("中文终端"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.cyan, 1.0))
                        .child("日本語"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(ansi.yellow, 1.0))
                        .child("⌘ ⌥ ⇧"),
                ),
        )
        .into_any_element()
}

fn specimen_font_for_chain(
    chain: &[String],
    ligatures_enabled: bool,
    font_features: &[String],
) -> Font {
    let plan = build_effective_font_plan(
        chain,
        &["Menlo", "Consolas", "PingFang SC", "Monospace"],
        |name| Some(name.to_string()),
        |name| !is_icon_only_font(name),
    );
    let features = build_font_features(ligatures_enabled, font_features);
    font_from_plan_with_features(&plan, false, false, features)
}

fn is_icon_only_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("symbols nerd font") || lower.contains("nerd font symbols")
}

fn classify_font_role_key(family: &str, is_primary: bool) -> AppSettingsKey {
    if is_primary {
        return AppSettingsKey::FontRolePrimary;
    }
    if TerminalSettings::ICON_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("nerd")
        || family.to_ascii_lowercase().contains("symbol")
    {
        return AppSettingsKey::FontRoleIcon;
    }
    if TerminalSettings::CJK_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("cjk")
        || family.to_ascii_lowercase().contains("pingfang")
        || family.to_ascii_lowercase().contains("yahei")
    {
        return AppSettingsKey::FontRoleCjk;
    }
    if family.to_ascii_lowercase().contains("emoji") {
        return AppSettingsKey::FontRoleEmoji;
    }
    AppSettingsKey::FontRoleFallback
}

fn render_font_size_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, sz) in presets.into_iter().enumerate() {
        let active = (terminal.font_size - sz).abs() < 0.2;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("font-size-preset", idx), format!("{sz:.1} px"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetFontSize(sz), window, cx)),
        );
    }

    let cb_dec = on_action.clone();
    let dec_val = (terminal.font_size - 0.5).max(10.0);
    let cb_inc = on_action.clone();
    let inc_val = (terminal.font_size + 0.5).min(24.0);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(comp.metrics.row_pad_x))
        .py(ui_rem(comp.metrics.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(7.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(AppSettingsKey::FontSizeSection)),
                )
                .child(
                    div().flex_shrink_0().child(
                        NumericStepper::new(
                            "font-size-stepper",
                            format!("{:.1} px", terminal.font_size),
                            IconName::Minus,
                            IconName::Plus,
                            comp,
                        )
                        .tooltips(
                            i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                            i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                        )
                        .size(ControlSize::Sm)
                        .min_value_width(52.0)
                        .can_decrement(terminal.font_size > 10.0)
                        .can_increment(terminal.font_size < 24.0)
                        .motion(*motion)
                        .on_decrement(move |window, cx| {
                            cb_dec(CoreTerminalAction::SetFontSize(dec_val), window, cx);
                        })
                        .on_increment(move |window, cx| {
                            cb_inc(CoreTerminalAction::SetFontSize(inc_val), window, cx);
                        }),
                    ),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_line_height_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, lh) in presets.into_iter().enumerate() {
        let active = (terminal.line_height - lh).abs() < 0.025;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("lh-preset", idx), format!("{lh:.2}×"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLineHeight(lh), window, cx)),
        );
    }

    let cb_dec = on_action.clone();
    let dec_val = (((terminal.line_height - 0.04).max(1.10)) * 100.0).round() / 100.0;
    let cb_inc = on_action.clone();
    let inc_val = (((terminal.line_height + 0.04).min(1.80)) * 100.0).round() / 100.0;

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(comp.metrics.row_pad_x))
        .py(ui_rem(comp.metrics.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(7.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(AppSettingsKey::FontLineHeightSection)),
                )
                .child(
                    div().flex_shrink_0().child(
                        NumericStepper::new(
                            "line-height-stepper",
                            format!("{:.2}×", terminal.line_height),
                            IconName::Minus,
                            IconName::Plus,
                            comp,
                        )
                        .tooltips(
                            i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                            i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                        )
                        .size(ControlSize::Sm)
                        .min_value_width(52.0)
                        .can_decrement(terminal.line_height > 1.10)
                        .can_increment(terminal.line_height < 1.80)
                        .motion(*motion)
                        .on_decrement(move |window, cx| {
                            cb_dec(CoreTerminalAction::SetLineHeight(dec_val), window, cx);
                        })
                        .on_increment(move |window, cx| {
                            cb_inc(CoreTerminalAction::SetLineHeight(inc_val), window, cx);
                        }),
                    ),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_cursor_style_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let shapes = [
        CursorShape::Block,
        CursorShape::Beam,
        CursorShape::Underline,
    ];
    let labels = [
        i18n.msg_shared(AppSettingsKey::CursorShapeBlock),
        i18n.msg_shared(AppSettingsKey::CursorShapeBeam),
        i18n.msg_shared(AppSettingsKey::CursorShapeUnderline),
    ];
    let active_idx = shapes
        .iter()
        .position(|&shape| shape == terminal.cursor_style)
        .unwrap_or(0);

    let items: Vec<SegmentedItem> = shapes
        .into_iter()
        .zip(labels)
        .enumerate()
        .map(|(idx, (shape, label))| {
            let glyph_color = if idx == active_idx {
                comp.accent
            } else {
                comp.text_muted
            };
            let geometric_glyph: AnyElement = match shape {
                CursorShape::Block => div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(12.0))
                    .flex_shrink_0()
                    .rounded(ui_rem(1.5))
                    .bg(glyph_color)
                    .into_any_element(),
                CursorShape::Beam => div()
                    .w(ui_rem(2.0))
                    .h(ui_rem(13.0))
                    .flex_shrink_0()
                    .rounded(ui_rem(1.0))
                    .bg(glyph_color)
                    .into_any_element(),
                _ => div()
                    .w(ui_rem(9.0))
                    .h(ui_rem(12.0))
                    .flex_shrink_0()
                    .flex()
                    .items_end()
                    .child(
                        div()
                            .w_full()
                            .h(ui_rem(2.0))
                            .rounded(ui_rem(1.0))
                            .bg(glyph_color),
                    )
                    .into_any_element(),
            };
            SegmentedItem::new(label).leading(geometric_glyph)
        })
        .collect();

    let cb = on_action.clone();
    let track = SegmentedControl::new("cursor-style-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&shape) = shapes.get(idx) {
                cb(CoreTerminalAction::SetCursorStyle(shape), window, cx);
            }
        });

    SettingRow::new(
        "cursor-style-row",
        i18n.msg_shared(AppSettingsKey::CursorStyleSection),
        comp,
    )
    .stacked(true)
    .control(track)
    .motion(*motion)
    .into_any_element()
}

fn render_cursor_blink_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_style = if terminal.cursor_blink {
        terminal.cursor_blink_style
    } else {
        CursorBlinkStyle::Solid
    };

    let styles = [
        CursorBlinkStyle::Solid,
        CursorBlinkStyle::StepBlink,
        CursorBlinkStyle::SmoothFade,
        CursorBlinkStyle::Pulse,
    ];
    let active_idx = styles.iter().position(|&s| s == active_style).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkSolid)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkStepBlink)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkSmoothFade)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkPulse)),
    ];
    let cb_style = on_action.clone();
    let track = SegmentedControl::new("cursor-blink-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&style) = styles.get(idx) {
                cb_style(CoreTerminalAction::SetCursorBlinkStyle(style), window, cx);
            }
        });

    let rate_presets: [u32; 4] = [300, 530, 800, 1000];
    let rate_disabled = !active_style.is_blinking();
    let mut rate_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, ms) in rate_presets.into_iter().enumerate() {
        let cb = on_action.clone();
        rate_chips = rate_chips.child(
            Chip::new(("blink-rate-preset", idx), format!("{ms} ms"), comp)
                .size(ControlSize::Sm)
                .active(terminal.cursor_blink_rate_ms == ms && !rate_disabled)
                .disabled(rate_disabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetCursorBlinkRate(ms), window, cx);
                }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            SettingRow::new(
                "cursor-blink-row",
                i18n.msg_shared(AppSettingsKey::CursorBlinkSection),
                comp,
            )
            .stacked(true)
            .control(track)
            .motion(*motion),
        )
        .child(
            div()
                .w_full()
                .border_t_1()
                .border_color(theme.divider_hairline)
                .child(
                    SettingRow::new(
                        "cursor-blink-rate-row",
                        i18n.msg_shared(AppSettingsKey::CursorBlinkRateSection),
                        comp,
                    )
                    .badge(if rate_disabled {
                        "—".to_string()
                    } else {
                        format!("{} ms", terminal.cursor_blink_rate_ms)
                    })
                    .indent(true)
                    .disabled(rate_disabled)
                    .stacked(true)
                    .control(rate_chips)
                    .motion(*motion),
                ),
        )
        .into_any_element()
}

fn render_scrollback_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [(usize, &str); 4] = [
        (2_000, "2,000"),
        (10_000, "10,000"),
        (50_000, "50,000"),
        (100_000, "100,000"),
    ];
    let mut chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, (lines, label)) in presets.into_iter().enumerate() {
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("scrollback-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(terminal.scrollback_lines == lines)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetScrollbackLines(lines), window, cx);
                }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::ScrollbackSection), comp).trailing(
                i18n.fmt_shared(AppSettingsKey::scrollback_lines(terminal.scrollback_lines)),
            ),
        )
        .child(
            SettingsGroup::new(comp).motion(*motion).child(
                div()
                    .w_full()
                    .px(ui_rem(comp.metrics.row_pad_x))
                    .py(ui_rem(comp.metrics.row_pad_y + 2.0))
                    .child(chips),
            ),
        )
        .into_any_element()
}

fn render_logging_section(
    ui: &CoreTerminalUiState,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_toggle = on_action.clone();
    let next_enabled = !log_config.enabled;

    let levels = [
        (LogLevel::Error, AppSettingsKey::LoggingLevelError),
        (LogLevel::Warn, AppSettingsKey::LoggingLevelWarn),
        (LogLevel::Info, AppSettingsKey::LoggingLevelInfo),
        (LogLevel::Debug, AppSettingsKey::LoggingLevelDebug),
        (LogLevel::Trace, AppSettingsKey::LoggingLevelTrace),
    ];

    let mut level_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, (lvl, key)) in levels.into_iter().enumerate() {
        let cb = on_action.clone();
        level_chips = level_chips.child(
            Chip::new(("log-level-preset", idx), i18n.msg_shared(key), comp)
                .size(ControlSize::Sm)
                .active(log_config.level == lvl && log_config.enabled)
                .disabled(!log_config.enabled)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLogLevel(lvl), window, cx)),
        );
    }

    let is_custom_dir = log_config.is_custom_log_dir();
    let saved_custom_str = log_config
        .normalized_log_dir()
        .map_or_default(|p| p.to_string_lossy().into_owned());
    let display_log_dir = if ui.log_dir_focused || ui.log_dir_dirty || ui.log_dir_error.is_some() {
        ui.log_dir_input.clone()
    } else if !saved_custom_str.is_empty() {
        TextEditState::new(saved_custom_str.clone())
    } else {
        TextEditState::default()
    };

    let pending_raw = display_log_dir.text().to_string();
    let pending_trimmed = pending_raw.trim().to_string();
    let has_pending_change = pending_trimmed != saved_custom_str;
    let can_apply = has_pending_change || ui.log_dir_error.is_some();

    let default_placeholder: SharedString = if let Some(ref default_dir) = ui.default_log_dir {
        SharedString::from(default_dir.display().to_string())
    } else if !is_custom_dir {
        SharedString::from(log_dir.display().to_string())
    } else {
        i18n.msg_shared(AppSettingsKey::LoggingDirPlaceholder)
    };

    let cb_focus = on_action.clone();
    let cb_select = on_action.clone();
    let cb_clear = on_action.clone();
    let log_dir_input = TextInput::from_state("log-dir-input", &display_log_dir, comp)
        .placeholder(default_placeholder)
        .focused(ui.log_dir_focused)
        .invalid(ui.log_dir_error.is_some())
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetLogDirInputFocus(true), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            cb_select(
                CoreTerminalAction::SetLogDirInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearLogDirInput, window, cx);
        });

    let cb_apply = on_action.clone();
    let apply_btn = Button::new(
        "apply-log-dir-btn",
        i18n.msg_shared(AppSettingsKey::ActionApply),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .disabled(!can_apply)
    .motion(*motion)
    .on_click(move |window, cx| {
        let normalized = LogConfig::normalize_log_dir(&pending_raw);
        cb_apply(CoreTerminalAction::SetLogDir(normalized), window, cx);
    });

    let cb_browse = on_action.clone();
    let browse_btn = Button::new(
        "browse-log-dir-btn",
        i18n.msg_shared(AppSettingsKey::LoggingDirBrowse),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .icon(IconName::Folder)
    .motion(*motion)
    .on_click(move |window, cx| {
        cb_browse(CoreTerminalAction::BrowseLogDir, window, cx);
    });

    let cb_open = on_action.clone();
    let open_btn = Button::new(
        "open-logs-dir-btn",
        i18n.msg_shared(CoreKey::LoggingOpenDir),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .icon(IconName::FolderOpen)
    .motion(*motion)
    .on_click(move |window, cx| {
        cb_open(CoreTerminalAction::OpenLogsDirectory, window, cx);
    });

    let mut action_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(browse_btn)
        .child(open_btn);

    if is_custom_dir {
        let cb_reset = on_action.clone();
        action_row = action_row.child(
            Button::new(
                "reset-log-dir-btn",
                i18n.msg_shared(AppSettingsKey::LoggingDirReset),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreTerminalAction::ResetLogDir, window, cx);
            }),
        );
    }

    let mut dir_control = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(log_dir_input))
                .child(div().flex_shrink_0().child(apply_btn)),
        )
        .child(action_row);

    if let Some(ref err_msg) = ui.log_dir_error {
        let (bg, fg, border) = comp.tone_colors(Tone::Danger);
        dir_control = dir_control.child(
            div()
                .id("log-dir-error-hint")
                .w_full()
                .px(ui_rem(8.0))
                .py(ui_rem(6.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_start()
                .gap(ui_rem(6.0))
                .child(div().flex_shrink_0().pt(ui_rem(1.0)).child(render_icon(
                    IconName::AlertCircle,
                    ICON_SM,
                    fg,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(fg)
                        .child(err_msg.clone()),
                ),
        );
    } else if let Some(ref status_msg) = ui.log_dir_status {
        let (_, fg, _) = comp.tone_colors(Tone::Success);
        dir_control = dir_control.child(
            div()
                .id("log-dir-status-hint")
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(render_icon(IconName::Check, 12.0, fg)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(fg)
                        .child(status_msg.clone()),
                ),
        );
    }

    let dir_display = log_dir.display().to_string();
    let mut dir_row = SettingRow::new(
        "log-dir-row",
        i18n.msg_shared(AppSettingsKey::LoggingDirLabel),
        comp,
    )
    .subtitle(dir_display)
    .stacked(true)
    .control(dir_control)
    .motion(*motion);
    if is_custom_dir {
        dir_row = dir_row.badge(i18n.msg_shared(CoreKey::CommonCustom));
    }

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "toggle-file-logging",
                i18n.msg_shared(AppSettingsKey::LoggingEnabled),
                log_config.enabled,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_toggle(
                    CoreTerminalAction::SetLoggingEnabled(next_enabled),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "log-level-row",
                i18n.msg_shared(CoreKey::LoggingLevel),
                comp,
            )
            .indent(true)
            .disabled(!log_config.enabled)
            .stacked(true)
            .control(level_chips)
            .motion(*motion),
        )
        .child(dir_row);

    let active_level_key = match log_config.level {
        LogLevel::Error => AppSettingsKey::LoggingLevelError,
        LogLevel::Warn => AppSettingsKey::LoggingLevelWarn,
        LogLevel::Info => AppSettingsKey::LoggingLevelInfo,
        LogLevel::Debug => AppSettingsKey::LoggingLevelDebug,
        LogLevel::Trace => AppSettingsKey::LoggingLevelTrace,
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::LoggingSection), comp)
                .trailing(i18n.msg_shared(active_level_key)),
        )
        .child(group)
        .into_any_element()
}

fn render_setup_wizard_section(
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_open = on_action.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::OobeSection), comp)
                .trailing_element(
                    Button::new(
                        "open-setup-wizard-btn",
                        i18n.msg_shared(AppSettingsKey::OobeRunBtn),
                        comp,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::Wand2)
                    .motion(*motion)
                    .on_click(move |window, cx| {
                        cb_open(CoreTerminalAction::OpenSetupWizard, window, cx);
                    }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_terminal_advanced_action_updates_ligatures_policy_paste_safety_and_audio_bell() {
        let mut settings = TerminalSettings::default();
        assert!(!settings.font_ligatures);
        assert_eq!(
            settings.clipboard_read_policy,
            ClipboardReadPolicy::Disabled
        );
        assert_eq!(settings.audio_bell, AudioBellMode::Off);

        // Ligatures + OpenType features
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontLigatures(true),
        ));
        assert!(settings.font_ligatures);
        assert!(!apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontLigatures(true),
        ));
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontFeatures(vec![
                "calt, liga".to_string(),
                "ss01".to_string(),
                "bad".to_string(),
            ]),
        ));
        assert_eq!(settings.font_features, vec!["calt", "liga", "ss01"]);

        // OSC 52 clipboard read policy
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetClipboardReadPolicy(ClipboardReadPolicy::Prompt),
        ));
        assert_eq!(settings.clipboard_read_policy, ClipboardReadPolicy::Prompt);

        // Multi-line paste safety settings + clamping
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(5000),
        ));
        assert_eq!(
            settings.paste_safety.multiline_threshold,
            PasteSafetySettings::MAX_MULTILINE_THRESHOLD
        );
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
        ));
        assert_eq!(
            settings.paste_safety.multiline_threshold,
            PasteSafetySettings::MIN_MULTILINE_THRESHOLD
        );
        assert!(!apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
        ));
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(true),
        ));
        assert!(settings.paste_safety.skip_when_bracketed_paste);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(false),
        ));
        assert!(!settings.paste_safety.always_confirm_in_protected_env);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteConfirmMultiline(false),
        ));
        assert!(!settings.paste_safety.confirm_multiline);

        // Visual bell toggle + idempotence
        assert!(settings.visual_bell);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetVisualBell(false),
        ));
        assert!(!settings.visual_bell);
        assert!(!apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetVisualBell(false),
        ));
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetVisualBell(true),
        ));
        assert!(settings.visual_bell);

        // Audio bell mode + blank custom path sanitization
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::System),
        ));
        assert_eq!(settings.audio_bell, AudioBellMode::System);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
                "/tmp/ding.wav",
            ))),
        ));
        assert_eq!(
            settings.audio_bell,
            AudioBellMode::Custom(PathBuf::from("/tmp/ding.wav"))
        );
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from("   "))),
        ));
        assert_eq!(settings.audio_bell, AudioBellMode::Off);
    }

    #[test]
    fn terminal_tab_i18n_keys_cover_en_and_zh_cn_cleanly() {
        assert_eq!(
            AppSettingsKey::ClipboardReadPolicyPrompt.resolve(Locale::En),
            "Prompt"
        );
        assert_eq!(
            AppSettingsKey::ClipboardReadPolicyPrompt.resolve(Locale::ZhCn),
            "每次询问"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(1usize).format_static(Locale::En),
            "1 line"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(5usize).format_static(Locale::ZhCn),
            "5 行"
        );
        assert_eq!(
            AppSettingsKey::VisualBellTitle.resolve(Locale::En),
            "Visual Bell"
        );
        assert_eq!(
            AppSettingsKey::VisualBellTitle.resolve(Locale::ZhCn),
            "视觉响铃"
        );
        assert_ne!(AppSettingsKey::VisualBellSubtitle.resolve(Locale::En), "");
        assert_ne!(AppSettingsKey::VisualBellSubtitle.resolve(Locale::ZhCn), "");
    }
}
