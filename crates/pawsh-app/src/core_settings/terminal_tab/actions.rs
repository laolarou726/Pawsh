use crate::terminal_pane::font_plan::parse_font_features_list;
use gpui_kit::{App, BorrowAppContext, Global, Window};
use pawsh_components::TextEditState;
use pawsh_config::{
    AudioBellMode, ClickToMoveCursorMode, ClipboardReadPolicy, CtrlRMode, HistorySettings,
    LogConfig, MiddleClickAction, NewSessionWorkingDirMode, OptionAsAlt, PasteSafetySettings,
    RightClickAction, ShellIntegrationMode, TerminalSettings, WindowCloseBehavior,
};
use pawsh_core::{AmbiguousWidth, CursorBlinkStyle, CursorShape, Locale, LogLevel};
use pawsh_term::{LegacyRcRemovalReport, LegacyRcScanReport};
use std::path::PathBuf;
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
    SetShowLineTimestamps(bool),
    SetAutoSwitchImeToEnglish(bool),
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
        TerminalAdvancedAction::SetShowLineTimestamps(enabled) => {
            if settings.show_line_timestamps == *enabled {
                return false;
            }
            settings.show_line_timestamps = *enabled;
            true
        }
        TerminalAdvancedAction::SetAutoSwitchImeToEnglish(enabled) => {
            if settings.auto_switch_ime_to_english == *enabled {
                return false;
            }
            settings.auto_switch_ime_to_english = *enabled;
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
