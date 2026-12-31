//! Handlers for Core Preferences tab actions (`Terminal`, `Advanced Terminal`, `Global Search`,
//! `Keybindings`, `Plugins`, `Workspace & Window`, and `Updates`) on [`PawshWorkbench`].

use crate::core_settings::{
    CoreKeybindingsAction, CorePluginsAction, CoreSettingsSearchAction, CoreTerminalAction,
    CoreUpdateAction, CoreWorkspaceAction, KeybindingsFilterMode, SettingsHighlightTarget,
    TAB_KEYBINDINGS, TAB_PLUGINS, TerminalAdvancedAction, apply_terminal_advanced_action,
};
use crate::updater::{ApplyOutcome, UpdateManager};
use crate::workbench::PawshWorkbench;
use gpui_kit::{BorrowAppContext, ClipboardItem, Context, Window};
use pawsh_components::TextEditState;
use pawsh_config::{AudioBellMode, KeybindingOverride, NewSessionWorkingDirMode, TerminalSettings};
use pawsh_core::PluginId;
use pawsh_plugin_api::{CommandId, HostAction};
use pawsh_ui::UiScale;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TerminalTextInputField {
    Font,
    FontFeatures,
    AudioBellPath,
    Term,
    WordSeparators,
    LogDir,
    WorkingDir,
    HistoryExclude,
}

impl PawshWorkbench {
    /// Focuses `active` inside Core's `Terminal` preferences tab while clearing global search
    /// focus and collapsing selections on all sibling terminal text inputs.
    fn focus_terminal_text_input(&mut self, active: TerminalTextInputField) {
        self.state.settings_search_ui.clear_input_focus();
        let ui = &mut self.state.terminal_ui;

        ui.font_input_focused = active == TerminalTextInputField::Font;
        if active != TerminalTextInputField::Font {
            ui.font_input.collapse_selection();
        }
        ui.font_features_focused = active == TerminalTextInputField::FontFeatures;
        if active != TerminalTextInputField::FontFeatures {
            ui.font_features_input.collapse_selection();
        }
        ui.audio_bell_path_focused = active == TerminalTextInputField::AudioBellPath;
        if active != TerminalTextInputField::AudioBellPath {
            ui.audio_bell_path_input.collapse_selection();
        }
        ui.term_focused = active == TerminalTextInputField::Term;
        if active != TerminalTextInputField::Term {
            ui.term_input.collapse_selection();
        }
        ui.word_separators_focused = active == TerminalTextInputField::WordSeparators;
        if active != TerminalTextInputField::WordSeparators {
            ui.word_separators_input.collapse_selection();
        }
        ui.log_dir_focused = active == TerminalTextInputField::LogDir;
        if active != TerminalTextInputField::LogDir {
            ui.log_dir_input.collapse_selection();
        }
        ui.working_dir_focused = active == TerminalTextInputField::WorkingDir;
        if active != TerminalTextInputField::WorkingDir {
            ui.working_dir_input.collapse_selection();
        }
        ui.history_exclude_focused = active == TerminalTextInputField::HistoryExclude;
        if active != TerminalTextInputField::HistoryExclude {
            ui.history_exclude_input.collapse_selection();
        }
    }

    /// Offloads a non-destructive scan for legacy Pawsh rc-file shell-integration blocks
    /// (`~/.zshrc`, `~/.bashrc`, etc.) to a background thread so the GPUI UI thread never blocks.
    pub(crate) fn start_legacy_rc_scan_async(&mut self, cx: &mut Context<Self>) {
        if self.state.terminal_ui.legacy_rc_scanning || self.state.terminal_ui.legacy_rc_removing {
            return;
        }
        self.state.terminal_ui.legacy_rc_scanning = true;
        self.state.terminal_ui.legacy_rc_removal_report = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    let env = pawsh_term::RcMigrationEnv::detect_host();
                    pawsh_term::scan_legacy_rc_patches(&env)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.state.terminal_ui.legacy_rc_scanning = false;
                wb.state.terminal_ui.legacy_rc_scan_report = Some(report);
                cx.notify();
            });
        })
        .detach();
    }

    /// Offloads atomic removal of detected legacy Pawsh rc-file shell-integration blocks to a
    /// background thread and refreshes the scan preview once done.
    pub(crate) fn start_legacy_rc_removal_async(&mut self, cx: &mut Context<Self>) {
        if self.state.terminal_ui.legacy_rc_scanning || self.state.terminal_ui.legacy_rc_removing {
            return;
        }
        self.state.terminal_ui.legacy_rc_removing = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (removal, post_scan) = cx
                .background_executor()
                .spawn(async move {
                    let env = pawsh_term::RcMigrationEnv::detect_host();
                    let removal = pawsh_term::remove_legacy_rc_patches(&env);
                    let post_scan = pawsh_term::scan_legacy_rc_patches(&env);
                    (removal, post_scan)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.state.terminal_ui.legacy_rc_removing = false;
                wb.state.terminal_ui.legacy_rc_removal_report = Some(removal);
                wb.state.terminal_ui.legacy_rc_scan_report = Some(post_scan);
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-applies Quake visor bounds immediately when Quake mode is active on this window.
    pub(super) fn refresh_active_quake_visor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.config.window.quake.enabled && self.chrome.quake_controller.visor_active {
            if self.chrome.quake_controller.visible {
                self.chrome
                    .quake_controller
                    .mark_shown(std::time::Instant::now());
            }
            self.apply_quake_layout(window, self.chrome.quake_controller.visible, cx);
        }
    }

    /// Handles actions emitted by Core's built-in `Terminal` preferences tab.
    pub fn handle_core_terminal_action(
        &mut self,
        action: CoreTerminalAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut persist = false;
        let mut update_panes = false;

        match action {
            CoreTerminalAction::SetLocale(opt_locale) => {
                let mut follow = VecDeque::new();
                self.apply_locale_setting(opt_locale, &mut follow, window, cx);
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
                return;
            }
            CoreTerminalAction::SetDefaultProfile(profile_id) => {
                self.state.config.terminal.default_profile = profile_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                persist = true;
            }
            CoreTerminalAction::OpenProfileAppearanceEditor(profile_id) => {
                self.open_profile_appearance_editor(&profile_id, cx);
                return;
            }
            CoreTerminalAction::RefreshLocalProfiles => {
                self.refresh_local_profiles_async(cx);
                return;
            }
            CoreTerminalAction::SetShellIntegrationMode(mode) => {
                if self.state.config.terminal.shell_integration != mode {
                    self.state.config.terminal.shell_integration = mode;
                    self.sessions
                        .manager
                        .set_auto_shell_integration(mode.is_auto());
                    persist = true;
                }
            }
            CoreTerminalAction::ScanLegacyRcPatches => {
                self.start_legacy_rc_scan_async(cx);
                return;
            }
            CoreTerminalAction::RemoveLegacyRcPatches => {
                self.start_legacy_rc_removal_async(cx);
                return;
            }
            CoreTerminalAction::SetNewSessionWorkingDirMode(mode) => {
                if self.state.config.terminal.new_session_working_dir_mode != mode {
                    self.state.config.terminal.new_session_working_dir_mode = mode;
                    if mode != NewSessionWorkingDirMode::Custom {
                        self.state.terminal_ui.working_dir_focused = false;
                        self.state
                            .terminal_ui
                            .working_dir_input
                            .collapse_selection();
                        self.state.terminal_ui.working_dir_error = None;
                        self.state.terminal_ui.working_dir_status = None;
                    }
                    persist = true;
                }
            }
            CoreTerminalAction::SetDefaultWorkingDir(next_dir) => {
                self.apply_default_working_dir_setting(next_dir, cx);
                return;
            }
            CoreTerminalAction::BrowseDefaultWorkingDir => {
                self.open_default_working_dir_picker(window, cx);
                return;
            }
            CoreTerminalAction::ClearDefaultWorkingDir => {
                self.apply_default_working_dir_setting(None, cx);
                return;
            }
            CoreTerminalAction::SetWorkingDirInputFocus(focused) => {
                if focused {
                    if !self.state.terminal_ui.working_dir_dirty
                        && self.state.terminal_ui.working_dir_input.is_empty()
                        && let Some(path) =
                            self.state.config.terminal.normalized_default_working_dir()
                    {
                        self.state.terminal_ui.working_dir_input =
                            TextEditState::new(path.to_string_lossy().into_owned());
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::WorkingDir);
                } else {
                    self.state.terminal_ui.working_dir_focused = false;
                    self.state
                        .terminal_ui
                        .working_dir_input
                        .collapse_selection();
                }
            }
            CoreTerminalAction::SetWorkingDirInputSelection { anchor, cursor } => {
                if !self.state.terminal_ui.working_dir_dirty
                    && self.state.terminal_ui.working_dir_input.is_empty()
                    && let Some(path) = self.state.config.terminal.normalized_default_working_dir()
                {
                    self.state.terminal_ui.working_dir_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                }
                self.focus_terminal_text_input(TerminalTextInputField::WorkingDir);
                self.state
                    .terminal_ui
                    .working_dir_input
                    .set_selection(anchor, cursor);
            }
            CoreTerminalAction::ClearWorkingDirInput => {
                self.state.terminal_ui.working_dir_input.clear();
                self.state.terminal_ui.working_dir_dirty = true;
                self.state.terminal_ui.working_dir_error = None;
                self.state.terminal_ui.working_dir_status = None;
                self.focus_terminal_text_input(TerminalTextInputField::WorkingDir);
            }
            CoreTerminalAction::AddFontFallback(family) => {
                if self.state.config.terminal.add_font_fallback(&family) {
                    self.state.terminal_ui.font_input.clear();
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::RemoveFontAt(idx) => {
                if self.state.config.terminal.remove_font_at(idx) {
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::MoveFont { from, to } => {
                if self.state.config.terminal.move_font(from, to) {
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::ResetFontChain => {
                self.state.config.terminal.reset_font_chain();
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetFontSize(sz) => {
                let clamped = sz.clamp(10.0, 24.0);
                self.state.config.terminal.font_size = clamped;
                self.state.base_font_size = clamped;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetLineHeight(lh) => {
                self.state.config.terminal.line_height = lh.clamp(1.0, 1.8);
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorStyle(style) => {
                self.state.config.terminal.cursor_style = style;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorBlink(enabled) => {
                self.state.config.terminal.set_cursor_blink(enabled);
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorBlinkStyle(style) => {
                self.state.config.terminal.set_cursor_blink_style(style);
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCursorBlinkRate(rate_ms) => {
                self.state.config.terminal.cursor_blink_rate_ms = rate_ms.clamp(
                    TerminalSettings::MIN_CURSOR_BLINK_RATE_MS,
                    TerminalSettings::MAX_CURSOR_BLINK_RATE_MS,
                );
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetBoldAsBright(enabled) => {
                self.state.terminal_ui.bold_as_bright = enabled;
                self.state.config.terminal.bold_as_bright = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCopyOnSelect(enabled) => {
                self.state.config.terminal.copy_on_select = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetSmartCtrlC(enabled) => {
                self.state.config.terminal.smart_ctrl_c = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetCtrlVPaste(enabled) => {
                self.state.config.terminal.ctrl_v_paste = enabled;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetRightClickAction(action) => {
                self.state.config.terminal.right_click_action = action;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetMiddleClickAction(action) => {
                self.state.config.terminal.middle_click_action = action;
                self.state.config.terminal.middle_click_paste = action.is_paste();
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetClickToMoveCursor(mode) => {
                self.state.config.terminal.click_to_move_cursor = mode;
                persist = true;
                update_panes = true;
            }
            CoreTerminalAction::SetOptionAsAlt(mode) => {
                if self.state.config.terminal.option_as_alt != mode {
                    self.state.config.terminal.option_as_alt = mode;
                    persist = true;
                    update_panes = true;
                }
            }
            CoreTerminalAction::SetOsc52Clipboard(enabled) => {
                self.state.config.terminal.osc52_clipboard = enabled;
                persist = true;
            }
            CoreTerminalAction::SetWindowCloseBehavior(behavior) => {
                self.state.config.ui.window_close_behavior = behavior;
                persist = true;
            }
            CoreTerminalAction::SetShowRunningCommandInTitle(enabled) => {
                self.state.config.terminal.show_running_command_in_title = enabled;
                if enabled {
                    self.services.fg_cmd_poll_notify.notify_one();
                }
                self.sync_window_title(window);
                persist = true;
            }
            CoreTerminalAction::SetScrollbackLines(lines) => {
                let clamped = lines.clamp(100, 100_000);
                self.state.config.terminal.scrollback_lines = clamped;
                self.sessions.manager.set_scrollback_all(clamped);
                persist = true;
            }
            CoreTerminalAction::SetLoggingEnabled(enabled) => {
                self.state.config.logging.enabled = enabled;
                self.services.log_runtime.set_enabled(enabled);
                persist = true;
            }
            CoreTerminalAction::SetLogLevel(level) => {
                self.state.config.logging.level = level;
                self.services.log_runtime.set_level(level);
                persist = true;
            }
            CoreTerminalAction::SetLogDir(next_dir) => {
                self.apply_log_dir_setting(next_dir, cx);
                return;
            }
            CoreTerminalAction::BrowseLogDir => {
                self.open_log_dir_picker(window, cx);
                return;
            }
            CoreTerminalAction::ResetLogDir => {
                self.apply_log_dir_setting(None, cx);
                return;
            }
            CoreTerminalAction::OpenLogsDirectory => {
                self.services.log_runtime.open_logs_directory();
            }
            CoreTerminalAction::SetLogDirInputFocus(focused) => {
                if focused {
                    if !self.state.terminal_ui.log_dir_dirty
                        && self.state.terminal_ui.log_dir_input.is_empty()
                        && let Some(path) = self.state.config.logging.normalized_log_dir()
                    {
                        self.state.terminal_ui.log_dir_input =
                            TextEditState::new(path.to_string_lossy().into_owned());
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::LogDir);
                } else {
                    self.state.terminal_ui.log_dir_focused = false;
                    self.state.terminal_ui.log_dir_input.collapse_selection();
                }
            }
            CoreTerminalAction::SetLogDirInputSelection { anchor, cursor } => {
                if !self.state.terminal_ui.log_dir_dirty
                    && self.state.terminal_ui.log_dir_input.is_empty()
                    && let Some(path) = self.state.config.logging.normalized_log_dir()
                {
                    self.state.terminal_ui.log_dir_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                }
                self.focus_terminal_text_input(TerminalTextInputField::LogDir);
                self.state
                    .terminal_ui
                    .log_dir_input
                    .set_selection(anchor, cursor);
            }
            CoreTerminalAction::ClearLogDirInput => {
                self.state.terminal_ui.log_dir_input.clear();
                self.state.terminal_ui.log_dir_dirty = true;
                self.state.terminal_ui.log_dir_error = None;
                self.state.terminal_ui.log_dir_status = None;
                self.focus_terminal_text_input(TerminalTextInputField::LogDir);
            }
            CoreTerminalAction::OpenSetupWizard => {
                self.open_oobe_setup_window(window, cx);
                return;
            }
            CoreTerminalAction::SetFontInputFocus(focused) => {
                if focused {
                    self.focus_terminal_text_input(TerminalTextInputField::Font);
                } else {
                    self.state.terminal_ui.font_input_focused = false;
                    self.state.terminal_ui.font_input.collapse_selection();
                }
            }
            CoreTerminalAction::SetFontInputSelection { anchor, cursor } => {
                self.state.settings_search_ui.clear_input_focus();
                self.state
                    .terminal_ui
                    .font_input
                    .set_selection(anchor, cursor);
            }
            CoreTerminalAction::ClearFontInput => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.terminal_ui.font_input.clear();
            }
        }

        if update_panes {
            self.push_appearance_to_all_panes(cx);
        }
        if persist {
            self.schedule_debounced_save(cx);
        }
        cx.notify();
    }

    /// Handles Wave 2 advanced terminal settings actions (`font_ligatures`, `font_features`,
    /// `clipboard_read_policy`, `paste_safety`, and `audio_bell`), updating in-memory workbench
    /// state and pushing appearance to every open terminal pane immediately.
    pub fn handle_terminal_advanced_action(
        &mut self,
        action: &TerminalAdvancedAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut persist = false;
        let mut update_panes = false;
        let mut sync_history = false;

        match action {
            TerminalAdvancedAction::SetFontFeaturesInputFocus(focused) => {
                if *focused {
                    if self.state.terminal_ui.font_features_input.is_empty()
                        && !self.state.config.terminal.font_features.is_empty()
                    {
                        self.state.terminal_ui.font_features_input =
                            TextEditState::new(self.state.config.terminal.font_features.join(", "));
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::FontFeatures);
                } else {
                    self.state.terminal_ui.font_features_focused = false;
                    self.state
                        .terminal_ui
                        .font_features_input
                        .collapse_selection();
                }
            }
            TerminalAdvancedAction::SetFontFeaturesInputSelection { anchor, cursor } => {
                if self.state.terminal_ui.font_features_input.is_empty()
                    && !self.state.config.terminal.font_features.is_empty()
                {
                    self.state.terminal_ui.font_features_input =
                        TextEditState::new(self.state.config.terminal.font_features.join(", "));
                }
                self.focus_terminal_text_input(TerminalTextInputField::FontFeatures);
                self.state
                    .terminal_ui
                    .font_features_input
                    .set_selection(*anchor, *cursor);
            }
            TerminalAdvancedAction::ClearFontFeaturesInput => {
                self.state.terminal_ui.font_features_input.clear();
                if apply_terminal_advanced_action(
                    &mut self.state.config.terminal,
                    &TerminalAdvancedAction::SetFontFeatures(Vec::new()),
                ) {
                    persist = true;
                    update_panes = true;
                }
            }
            TerminalAdvancedAction::SetAudioBellPathInputFocus(focused) => {
                if *focused {
                    if self.state.terminal_ui.audio_bell_path_input.is_empty()
                        && let AudioBellMode::Custom(ref path) =
                            self.state.config.terminal.audio_bell
                    {
                        self.state.terminal_ui.audio_bell_path_input =
                            TextEditState::new(path.to_string_lossy().into_owned());
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::AudioBellPath);
                } else {
                    self.state.terminal_ui.audio_bell_path_focused = false;
                    self.state
                        .terminal_ui
                        .audio_bell_path_input
                        .collapse_selection();
                }
            }
            TerminalAdvancedAction::SetAudioBellPathInputSelection { anchor, cursor } => {
                if self.state.terminal_ui.audio_bell_path_input.is_empty()
                    && let AudioBellMode::Custom(ref path) = self.state.config.terminal.audio_bell
                {
                    self.state.terminal_ui.audio_bell_path_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                }
                self.focus_terminal_text_input(TerminalTextInputField::AudioBellPath);
                self.state
                    .terminal_ui
                    .audio_bell_path_input
                    .set_selection(*anchor, *cursor);
            }
            TerminalAdvancedAction::ClearAudioBellPathInput => {
                self.state.terminal_ui.audio_bell_path_input.clear();
                self.state.terminal_ui.audio_bell_path_focused = false;
                if apply_terminal_advanced_action(
                    &mut self.state.config.terminal,
                    &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::System),
                ) {
                    persist = true;
                }
            }
            TerminalAdvancedAction::SetHistoryEnabled(enabled) => {
                if self.state.config.history.enabled != *enabled {
                    self.state.config.history.enabled = *enabled;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::SetHistoryGhostTextEnabled(enabled) => {
                if self.state.config.history.ghost_text_enabled != *enabled {
                    self.state.config.history.ghost_text_enabled = *enabled;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::SetHistoryCtrlRMode(mode) => {
                if self.state.config.history.ctrl_r_mode != *mode {
                    self.state.config.history.ctrl_r_mode = *mode;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::SetHistoryIgnoreSpacePrefix(ignore) => {
                if self.state.config.history.ignore_space_prefix != *ignore {
                    self.state.config.history.ignore_space_prefix = *ignore;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::SetHistoryMaxEntries(cap) => {
                let clamped = pawsh_core::history::store::clamp_max_history_entries(*cap);
                if self.state.config.history.max_entries != clamped {
                    self.state.config.history.max_entries = clamped;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::AddHistoryExcludePattern(raw) => {
                let trimmed = raw.trim();
                match pawsh_core::validate_exclude_pattern(trimmed) {
                    Ok(()) => {
                        self.state.terminal_ui.history_exclude_error = None;
                        self.state.terminal_ui.history_exclude_input.clear();
                        if !self
                            .state
                            .config
                            .history
                            .exclude_patterns
                            .iter()
                            .any(|p| p == trimmed)
                        {
                            self.state
                                .config
                                .history
                                .exclude_patterns
                                .push(trimmed.to_string());
                            persist = true;
                            sync_history = true;
                        }
                    }
                    Err(err) => {
                        self.state.terminal_ui.history_exclude_error = Some(err.to_string());
                    }
                }
            }
            TerminalAdvancedAction::RemoveHistoryExcludePattern(idx) => {
                if *idx < self.state.config.history.exclude_patterns.len() {
                    self.state.config.history.exclude_patterns.remove(*idx);
                    self.state.terminal_ui.history_exclude_error = None;
                    persist = true;
                    sync_history = true;
                }
            }
            TerminalAdvancedAction::SetHistoryExcludeInputFocus(focused) => {
                if *focused {
                    self.focus_terminal_text_input(TerminalTextInputField::HistoryExclude);
                } else {
                    self.state.terminal_ui.history_exclude_focused = false;
                    self.state
                        .terminal_ui
                        .history_exclude_input
                        .collapse_selection();
                }
            }
            TerminalAdvancedAction::SetHistoryExcludeInputSelection { anchor, cursor } => {
                self.focus_terminal_text_input(TerminalTextInputField::HistoryExclude);
                self.state
                    .terminal_ui
                    .history_exclude_input
                    .set_selection(*anchor, *cursor);
            }
            TerminalAdvancedAction::ClearHistoryExcludeInput => {
                self.state.terminal_ui.history_exclude_input.clear();
                self.state.terminal_ui.history_exclude_error = None;
                self.focus_terminal_text_input(TerminalTextInputField::HistoryExclude);
            }
            TerminalAdvancedAction::RequestClearHistory => {
                self.open_clear_history_confirm(window, cx);
                return;
            }
            TerminalAdvancedAction::SetTermInputFocus(focused) => {
                if *focused {
                    if self.state.terminal_ui.term_input.is_empty() {
                        self.state.terminal_ui.term_input =
                            TextEditState::new(self.state.config.terminal.effective_term());
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::Term);
                } else {
                    let raw = self.state.terminal_ui.term_input.text().to_string();
                    self.state.terminal_ui.term_focused = false;
                    self.state.terminal_ui.term_input.collapse_selection();
                    if apply_terminal_advanced_action(
                        &mut self.state.config.terminal,
                        &TerminalAdvancedAction::SetTerm(raw),
                    ) {
                        self.sessions
                            .manager
                            .set_terminal_term(self.state.config.terminal.effective_term());
                        persist = true;
                    }
                    self.state.terminal_ui.term_input =
                        TextEditState::new(self.state.config.terminal.effective_term());
                }
            }
            TerminalAdvancedAction::SetTermInputSelection { anchor, cursor } => {
                if self.state.terminal_ui.term_input.is_empty() {
                    self.state.terminal_ui.term_input =
                        TextEditState::new(self.state.config.terminal.effective_term());
                }
                self.focus_terminal_text_input(TerminalTextInputField::Term);
                self.state
                    .terminal_ui
                    .term_input
                    .set_selection(*anchor, *cursor);
            }
            TerminalAdvancedAction::ClearTermInput => {
                let default_term = pawsh_config::default_term();
                self.state.terminal_ui.term_input = TextEditState::new(default_term.clone());
                self.state.terminal_ui.term_focused = false;
                if apply_terminal_advanced_action(
                    &mut self.state.config.terminal,
                    &TerminalAdvancedAction::SetTerm(default_term),
                ) {
                    self.sessions
                        .manager
                        .set_terminal_term(self.state.config.terminal.effective_term());
                    persist = true;
                }
            }
            TerminalAdvancedAction::SetWordSeparatorsInputFocus(focused) => {
                if *focused {
                    if self.state.terminal_ui.word_separators_input.is_empty()
                        && !self.state.config.terminal.word_separators.is_empty()
                    {
                        self.state.terminal_ui.word_separators_input =
                            TextEditState::new(self.state.config.terminal.word_separators.clone());
                    }
                    self.focus_terminal_text_input(TerminalTextInputField::WordSeparators);
                } else {
                    let raw = self
                        .state
                        .terminal_ui
                        .word_separators_input
                        .text()
                        .to_string();
                    self.state.terminal_ui.word_separators_focused = false;
                    self.state
                        .terminal_ui
                        .word_separators_input
                        .collapse_selection();
                    if apply_terminal_advanced_action(
                        &mut self.state.config.terminal,
                        &TerminalAdvancedAction::SetWordSeparators(raw),
                    ) {
                        self.sessions.manager.set_word_separators_all(
                            self.state.config.terminal.word_separators.clone(),
                        );
                        persist = true;
                    }
                }
            }
            TerminalAdvancedAction::SetWordSeparatorsInputSelection { anchor, cursor } => {
                if self.state.terminal_ui.word_separators_input.is_empty()
                    && !self.state.config.terminal.word_separators.is_empty()
                {
                    self.state.terminal_ui.word_separators_input =
                        TextEditState::new(self.state.config.terminal.word_separators.clone());
                }
                self.focus_terminal_text_input(TerminalTextInputField::WordSeparators);
                self.state
                    .terminal_ui
                    .word_separators_input
                    .set_selection(*anchor, *cursor);
            }
            TerminalAdvancedAction::ClearWordSeparatorsInput => {
                self.state.terminal_ui.word_separators_input.clear();
                if apply_terminal_advanced_action(
                    &mut self.state.config.terminal,
                    &TerminalAdvancedAction::SetWordSeparators(String::new()),
                ) {
                    self.sessions.manager.set_word_separators_all(String::new());
                    persist = true;
                }
            }
            TerminalAdvancedAction::SetAutoSwitchImeToEnglish(_) => {
                if apply_terminal_advanced_action(&mut self.state.config.terminal, action) {
                    self.layout.last_terminal_ime_focus = None;
                    self.sync_terminal_auto_ime(window, cx);
                    persist = true;
                }
            }
            other => {
                if matches!(other, TerminalAdvancedAction::SetFontLigatures(false)) {
                    self.state.terminal_ui.font_features_focused = false;
                    self.state
                        .terminal_ui
                        .font_features_input
                        .collapse_selection();
                }
                if matches!(
                    other,
                    TerminalAdvancedAction::SetAudioBellMode(
                        AudioBellMode::Off | AudioBellMode::System
                    )
                ) {
                    self.state.terminal_ui.audio_bell_path_focused = false;
                    self.state
                        .terminal_ui
                        .audio_bell_path_input
                        .collapse_selection();
                }
                if let TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(path)) = other
                    && !path.as_os_str().is_empty()
                {
                    self.state.terminal_ui.audio_bell_path_input =
                        TextEditState::new(path.to_string_lossy().into_owned());
                    self.state.terminal_ui.audio_bell_path_focused = false;
                }
                if apply_terminal_advanced_action(&mut self.state.config.terminal, other) {
                    persist = true;
                    update_panes = true;
                    match other {
                        TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(path)) => {
                            self.state.terminal_ui.audio_bell_path_input =
                                TextEditState::new(path.to_string_lossy().into_owned());
                        }
                        TerminalAdvancedAction::SetTerm(_) => {
                            let effective = self.state.config.terminal.effective_term();
                            self.state.terminal_ui.term_input =
                                TextEditState::new(effective.clone());
                            self.sessions.manager.set_terminal_term(effective);
                        }
                        TerminalAdvancedAction::SetWordSeparators(_)
                        | TerminalAdvancedAction::ResetWordSeparators => {
                            let seps = self.state.config.terminal.word_separators.clone();
                            self.state.terminal_ui.word_separators_input =
                                TextEditState::new(seps.clone());
                            self.sessions.manager.set_word_separators_all(seps);
                        }
                        TerminalAdvancedAction::SetAmbiguousWidth(width) => {
                            self.sessions.manager.set_ambiguous_width_all(*width);
                        }
                        _ => {}
                    }
                }
                if matches!(other, TerminalAdvancedAction::SetFontFeatures(_)) {
                    self.state.terminal_ui.font_features_input =
                        TextEditState::new(self.state.config.terminal.font_features.join(", "));
                }
            }
        }

        if sync_history {
            self.sync_history_settings_to_service_and_panes(cx);
        }
        if update_panes {
            self.push_appearance_to_all_panes(cx);
        }
        if persist {
            self.schedule_debounced_save(cx);
        }
        cx.notify();
    }

    /// Clears text-input focus and shortcut recording across every built-in and plugin
    /// Preferences pane so switching tabs, switching layout modes, or navigating out of a
    /// drilled-in sub-section can never leave a hidden text field focused and intercepting keys.
    pub(crate) fn clear_all_settings_input_focus(&mut self) {
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        self.state.workspace_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
        self.state.keybindings_ui.search_focused = false;
        self.state.keybindings_ui.search_input.collapse_selection();
        self.state.keybindings_ui.recording_action_id = None;
        self.services.ui_extensions.clear_all_settings_input_focus();
    }

    /// Exits any drilled-in Sub-menu topic back to its category overview, clearing active search
    /// highlight state and all settings text-input focus.
    pub(crate) fn exit_settings_sub_section(&mut self, cx: &mut Context<Self>) {
        self.clear_all_settings_input_focus();
        self.state.settings_search_ui.exit_sub_section();
        self.state.settings_search_ui.highlighted_target = None;
        self.state
            .settings_search_ui
            .pending_anchor_scroll
            .set(false);
        cx.notify();
    }

    /// Handles actions emitted by the Preferences modal global search bar, results pane,
    /// and jump-to-section context banner.
    pub fn handle_core_settings_search_action(
        &mut self,
        action: CoreSettingsSearchAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CoreSettingsSearchAction::FocusSearch { select_all } => {
                self.state.settings_search_ui.search_focused = true;
                if select_all {
                    self.state.settings_search_ui.search_input.select_all();
                }
                self.state.terminal_ui.clear_input_focus();
                self.state.keybindings_ui.search_focused = false;
                self.state.keybindings_ui.search_input.collapse_selection();
                self.state.keybindings_ui.recording_action_id = None;
                self.state.plugins_ui.clear_input_focus();
                self.state.workspace_ui.clear_input_focus();
                self.services.ui_extensions.clear_all_settings_input_focus();
            }
            CoreSettingsSearchAction::BlurSearch => {
                self.state.settings_search_ui.clear_input_focus();
            }
            CoreSettingsSearchAction::SetSearchSelection { anchor, cursor } => {
                self.state.settings_search_ui.search_focused = true;
                self.state
                    .settings_search_ui
                    .search_input
                    .set_selection(anchor, cursor);
                self.state.terminal_ui.clear_input_focus();
                self.state.keybindings_ui.search_focused = false;
                self.state.keybindings_ui.recording_action_id = None;
                self.state.plugins_ui.clear_input_focus();
                self.state.workspace_ui.clear_input_focus();
                self.services.ui_extensions.clear_all_settings_input_focus();
            }
            CoreSettingsSearchAction::ClearSearch => {
                self.state.settings_search_ui.search_input.clear();
                self.state.settings_search_ui.mark_query_changed();
            }
            CoreSettingsSearchAction::ShowResults => {
                if self.state.settings_search_ui.has_active_query() {
                    self.state.settings_search_ui.showing_results = true;
                    self.state.settings_search_ui.results_scroll_dirty.set(true);
                }
            }
            CoreSettingsSearchAction::SetScope(scope) => {
                self.state.settings_search_ui.scope = scope;
                self.state.settings_search_ui.selected_index = 0;
                self.state.settings_search_ui.results_scroll_dirty.set(true);
            }
            CoreSettingsSearchAction::SelectIndex(idx) => {
                self.state.settings_search_ui.selected_index = idx;
                self.state.settings_search_ui.results_scroll_dirty.set(true);
            }
            CoreSettingsSearchAction::ActivateResult(target) => {
                self.open_settings_tab_preserving_search(target.tab_id.clone(), cx);
                let resolved_tab = crate::core_settings::resolve_active_settings_tab(
                    &target.tab_id,
                    &self.services.ui_extensions,
                )
                .to_string();
                let layout_mode = self.state.config.ui.settings_layout_mode;
                let plugin_subs = if layout_mode.is_sub_menu()
                    && target.anchor_id.is_some()
                    && !crate::core_settings::tab_has_sub_menu(&resolved_tab)
                {
                    self.with_render_view(window, cx, |ui_ext, view, _, _| {
                        ui_ext.settings_sub_sections(&resolved_tab, view)
                    })
                } else {
                    Vec::new()
                };
                self.state
                    .settings_search_ui
                    .route_search_target_with_plugins(
                        &resolved_tab,
                        target.anchor_id.as_deref(),
                        target.prefill_sub_query.is_some(),
                        layout_mode,
                        &plugin_subs,
                    );
                if let Some(anchor_id) = target.anchor_id {
                    self.state.settings_search_ui.highlighted_target =
                        Some(SettingsHighlightTarget {
                            tab_id: resolved_tab,
                            anchor_id,
                            title: target.title,
                        });
                    self.state
                        .settings_search_ui
                        .pending_anchor_scroll
                        .set(true);
                } else {
                    self.state.settings_search_ui.highlighted_target = None;
                    self.state
                        .settings_search_ui
                        .pending_anchor_scroll
                        .set(false);
                    self.state
                        .settings_search_ui
                        .content_scroll
                        .set_offset(gpui_kit::point(gpui_kit::px(0.0), gpui_kit::px(0.0)));
                }
                if target.tab_id == TAB_KEYBINDINGS
                    && let Some(ref q) = target.prefill_sub_query
                {
                    self.state.keybindings_ui.search_input.set_text(q.clone());
                    self.state.keybindings_ui.filter_mode = KeybindingsFilterMode::All;
                }
                if target.tab_id == TAB_PLUGINS
                    && let Some(ref q) = target.prefill_sub_query
                {
                    self.state.plugins_ui.browser.mode =
                        crate::core_settings::PluginsManagerTabMode::Builtin;
                    self.state.plugins_ui.search_input.set_text(q.clone());
                    self.state.plugins_ui.selected_category = None;
                }
                self.ensure_workbench_focus(window, cx);
            }
            CoreSettingsSearchAction::ClearHighlight => {
                self.state.settings_search_ui.highlighted_target = None;
                self.state
                    .settings_search_ui
                    .pending_anchor_scroll
                    .set(false);
            }
            CoreSettingsSearchAction::ExitSubSection => {
                self.exit_settings_sub_section(cx);
                return;
            }
        }
        cx.notify();
    }

    /// Handles actions emitted by Core's built-in `Keybindings` preferences tab (`P0.2`).
    pub fn handle_core_keybindings_action(
        &mut self,
        action: CoreKeybindingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut persist_and_resync = false;

        match action {
            CoreKeybindingsAction::FocusSearch => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.keybindings_ui.search_focused = true;
                self.state.keybindings_ui.recording_action_id = None;
                self.state.terminal_ui.clear_input_focus();
                self.state.plugins_ui.clear_input_focus();
            }
            CoreKeybindingsAction::SetSearchSelection { anchor, cursor } => {
                self.state
                    .keybindings_ui
                    .search_input
                    .set_selection(anchor, cursor);
            }
            CoreKeybindingsAction::ClearSearch => {
                self.state.keybindings_ui.search_input.clear();
            }
            CoreKeybindingsAction::SetFilterMode(mode) => {
                self.state.keybindings_ui.filter_mode = mode;
            }
            CoreKeybindingsAction::StartRecording(action_id) => {
                self.state.keybindings_ui.search_focused = false;
                self.state.keybindings_ui.recording_action_id = Some(action_id);
            }
            CoreKeybindingsAction::CancelRecording => {
                self.state.keybindings_ui.recording_action_id = None;
            }
            CoreKeybindingsAction::CommitChord { action_id, chord } => {
                self.state.keybindings_ui.recording_action_id = None;
                self.state
                    .config
                    .keybindings
                    .set(action_id, KeybindingOverride::single(chord));
                persist_and_resync = true;
            }
            CoreKeybindingsAction::UnbindAction(action_id) => {
                if self.state.keybindings_ui.recording_action_id.as_deref()
                    == Some(action_id.as_str())
                {
                    self.state.keybindings_ui.recording_action_id = None;
                }
                self.state.config.keybindings.unbind(action_id);
                persist_and_resync = true;
            }
            CoreKeybindingsAction::ResetAction(action_id) => {
                if self.state.keybindings_ui.recording_action_id.as_deref()
                    == Some(action_id.as_str())
                {
                    self.state.keybindings_ui.recording_action_id = None;
                }
                if self.state.config.keybindings.reset(&action_id) {
                    persist_and_resync = true;
                }
            }
            CoreKeybindingsAction::ResetAll => {
                self.state.keybindings_ui.recording_action_id = None;
                if !self.state.config.keybindings.is_empty() {
                    self.state.config.keybindings.bindings.clear();
                    persist_and_resync = true;
                }
            }
        }

        if persist_and_resync {
            self.resync_keybindings(cx);
            let _ = self.sync_quake_global_hotkey(window, cx);
            if let Err(err) = self.state.config_store.save_config(&self.state.config) {
                tracing::warn!(%err, "failed to persist keybindings immediately");
                self.schedule_debounced_save(cx);
            }
        }
        cx.notify();
    }

    /// Handles search/filter actions emitted by Core's built-in `Plugins` preferences tab.
    pub fn handle_core_plugins_action(
        &mut self,
        action: CorePluginsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CorePluginsAction::FocusSearch => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.plugins_ui.browser.clear_input_focus();
                self.state.plugins_ui.search_focused = true;
                self.state.terminal_ui.clear_input_focus();
                self.state.keybindings_ui.search_focused = false;
            }
            CorePluginsAction::BlurSearch => {
                self.state.plugins_ui.clear_input_focus();
            }
            CorePluginsAction::SetSearchSelection { anchor, cursor } => {
                self.state
                    .plugins_ui
                    .search_input
                    .set_selection(anchor, cursor);
            }
            CorePluginsAction::ClearSearch => {
                self.state.plugins_ui.search_input.clear();
            }
            CorePluginsAction::SelectCategory(cat) => {
                self.state.plugins_ui.selected_category = cat;
            }
            CorePluginsAction::ResetFilters => {
                self.state.plugins_ui.search_input.clear();
                self.state.plugins_ui.selected_category = None;
            }
            CorePluginsAction::Browser(browser_action) => {
                self.handle_plugin_browser_action(browser_action, window, cx);
                return;
            }
        }
        cx.notify();
    }

    /// Handles actions emitted by Core's built-in `Workspace & Window` preferences tab (`P0.6`/`P2.6`).
    pub fn handle_core_workspace_action(
        &mut self,
        action: CoreWorkspaceAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CoreWorkspaceAction::SetLocale(opt_locale) => {
                let mut follow = VecDeque::new();
                self.apply_locale_setting(opt_locale, &mut follow, window, cx);
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
                return;
            }
            CoreWorkspaceAction::SetWindowCloseBehavior(behavior) => {
                self.state.config.ui.window_close_behavior = behavior;
            }
            CoreWorkspaceAction::SetUiScale(scale) => {
                self.set_ui_scale(scale, window, cx);
                return;
            }
            CoreWorkspaceAction::ResetUiScale => {
                self.set_ui_scale(UiScale::DEFAULT, window, cx);
                return;
            }
            CoreWorkspaceAction::SetUiDensity(density) => {
                self.set_ui_density(density, window, cx);
                return;
            }
            CoreWorkspaceAction::SetSettingsLayoutMode(mode) => {
                if self.state.config.ui.settings_layout_mode != mode {
                    self.clear_all_settings_input_focus();
                    self.state.config.ui.settings_layout_mode = mode;
                    let effective_tab = crate::core_settings::resolve_active_settings_tab(
                        &self.state.active_settings_tab,
                        &self.services.ui_extensions,
                    )
                    .to_string();
                    self.state
                        .settings_search_ui
                        .reconcile_for_layout_mode_change(&effective_tab, mode);
                    self.schedule_debounced_save(cx);
                    cx.notify();
                }
                return;
            }
            CoreWorkspaceAction::SetTitlebarButtonVisible { button_id, visible } => {
                if self
                    .state
                    .config
                    .ui
                    .set_titlebar_button_visible(&button_id, visible)
                {
                    let hidden = self.state.config.ui.hidden_titlebar_buttons.clone();
                    if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
                        let mut next_rev = self.services.last_seen_titlebar_buttons_rev;
                        let mut next_shared_rev = self.services.last_seen_shared_rev;
                        cx.update_global::<crate::workspace_hub::AppSharedContext, _>(
                            |shared, _cx| {
                                shared.publish_hidden_titlebar_buttons(&hidden);
                                next_rev = shared.titlebar_buttons_revision;
                                next_shared_rev = shared.revision;
                            },
                        );
                        self.services.last_seen_titlebar_buttons_rev = next_rev;
                        self.services.last_seen_shared_rev = next_shared_rev;
                    }
                    self.schedule_debounced_save(cx);
                    cx.notify();
                }
                return;
            }
            CoreWorkspaceAction::ResetTitlebarButtons => {
                if self.state.config.ui.reset_hidden_titlebar_buttons() {
                    if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
                        let mut next_rev = self.services.last_seen_titlebar_buttons_rev;
                        let mut next_shared_rev = self.services.last_seen_shared_rev;
                        cx.update_global::<crate::workspace_hub::AppSharedContext, _>(
                            |shared, _cx| {
                                shared.publish_hidden_titlebar_buttons(&[]);
                                next_rev = shared.titlebar_buttons_revision;
                                next_shared_rev = shared.revision;
                            },
                        );
                        self.services.last_seen_titlebar_buttons_rev = next_rev;
                        self.services.last_seen_shared_rev = next_shared_rev;
                    }
                    self.schedule_debounced_save(cx);
                    cx.notify();
                }
                return;
            }
            CoreWorkspaceAction::SetPluginPanelDock { plugin_id, dock } => {
                self.set_plugin_panel_dock(&plugin_id, dock, cx);
                return;
            }
            CoreWorkspaceAction::TogglePluginPanelDock(plugin_id) => {
                self.toggle_plugin_panel_dock(&plugin_id, cx);
                return;
            }
            CoreWorkspaceAction::ResetPluginPanelDocks => {
                self.reset_plugin_panel_docks(cx);
                return;
            }
            CoreWorkspaceAction::SetRestoreWorkspace(enabled) => {
                self.state.config.workspace.restore_workspace = enabled;
                if enabled {
                    self.schedule_workspace_state_save(window, cx);
                } else {
                    let _ = self.state.config_store.clear_workspace_state();
                    let sb_dir = crate::workbench::scrollback_persistence::scrollback_dir(
                        self.state.config_store.root_dir(),
                    );
                    cx.background_executor()
                        .spawn(async move {
                            crate::workbench::scrollback_persistence::clear_scrollback_dir(&sb_dir);
                        })
                        .detach();
                }
            }
            CoreWorkspaceAction::SetRestoreWindowBounds(enabled) => {
                self.state.config.workspace.restore_window_bounds = enabled;
            }
            CoreWorkspaceAction::SetPersistScrollback(enabled) => {
                self.state.config.workspace.persist_scrollback = enabled;
                if enabled {
                    self.schedule_workspace_state_save(window, cx);
                } else {
                    let sb_dir = crate::workbench::scrollback_persistence::scrollback_dir(
                        self.state.config_store.root_dir(),
                    );
                    cx.background_executor()
                        .spawn(async move {
                            crate::workbench::scrollback_persistence::clear_scrollback_dir(&sb_dir);
                        })
                        .detach();
                }
            }
            CoreWorkspaceAction::SetScrollbackMaxLines(lines) => {
                self.state.config.workspace.scrollback_max_lines = lines.clamp(
                    pawsh_config::WorkspaceSettings::MIN_SCROLLBACK_MAX_LINES,
                    pawsh_config::WorkspaceSettings::MAX_SCROLLBACK_MAX_LINES,
                );
                if self.state.config.workspace.restore_workspace
                    && self.state.config.workspace.persist_scrollback
                {
                    self.schedule_workspace_state_save(window, cx);
                }
            }
            CoreWorkspaceAction::SetEncryptScrollback(enabled) => {
                self.state.config.workspace.encrypt_scrollback = enabled;
                if self.state.config.workspace.restore_workspace
                    && self.state.config.workspace.persist_scrollback
                {
                    self.schedule_workspace_state_save(window, cx);
                }
            }
            CoreWorkspaceAction::SetMaxClosedTabHistory(cap) => {
                self.state.config.workspace.max_closed_tab_history =
                    cap.min(pawsh_config::WorkspaceSettings::MAX_CLOSED_TAB_HISTORY_LIMIT);
                if self.state.closed_tabs.len() > self.state.config.workspace.max_closed_tab_history
                {
                    let excess = self.state.closed_tabs.len()
                        - self.state.config.workspace.max_closed_tab_history;
                    self.state.closed_tabs.drain(..excess);
                }
            }
            CoreWorkspaceAction::SetStartupSizeMode(mode) => {
                self.state.config.window.startup_size_mode = mode;
                if mode == pawsh_config::WindowStartupSizeMode::RememberLast
                    && !self.chrome.quake_controller.visor_active
                    && let Some((w, h, maximized)) =
                        crate::workbench::workspace_persistence::capture_normal_window_size(
                            window,
                            self.layout.last_normal_window_size,
                        )
                {
                    self.layout.last_normal_window_size = (w, h);
                    let _ = self
                        .state
                        .config
                        .window
                        .record_remembered_size(w, h, maximized);
                }
            }
            CoreWorkspaceAction::SetStartupSize { width, height } => {
                let w = pawsh_config::WindowSettings::clamp_width(width);
                let h = pawsh_config::WindowSettings::clamp_height(height);
                self.state.config.window.startup_width = w;
                self.state.config.window.startup_height = h;
                if self.state.config.window.startup_size_mode
                    == pawsh_config::WindowStartupSizeMode::RememberLast
                {
                    let _ = self.state.config.window.record_remembered_size(w, h, false);
                }
                self.state.workspace_ui.clear_input_focus();
                self.state
                    .workspace_ui
                    .sync_inputs_from_window(&self.state.config.window);
            }
            CoreWorkspaceAction::UseCurrentWindowSize => {
                let (w, h, maximized) =
                    crate::workbench::workspace_persistence::capture_normal_window_size(
                        window,
                        self.layout.last_normal_window_size,
                    )
                    .unwrap_or_else(|| {
                        (
                            self.layout.last_normal_window_size.0,
                            self.layout.last_normal_window_size.1,
                            window.is_maximized(),
                        )
                    });
                self.layout.last_normal_window_size = (w, h);
                self.state.config.window.startup_width = w;
                self.state.config.window.startup_height = h;
                if self.state.config.window.startup_size_mode
                    == pawsh_config::WindowStartupSizeMode::RememberLast
                {
                    let _ = self
                        .state
                        .config
                        .window
                        .record_remembered_size(w, h, maximized);
                }
                self.state.workspace_ui.clear_input_focus();
                self.state
                    .workspace_ui
                    .sync_inputs_from_window(&self.state.config.window);
            }
            CoreWorkspaceAction::ApplyStartupSizeNow => {
                // Commit any typed width/height edits before applying to the live window.
                if self.state.workspace_ui.width_focused || self.state.workspace_ui.height_focused {
                    let (w, h) = self
                        .state
                        .workspace_ui
                        .parse_dimensions(&self.state.config.window);
                    self.state.config.window.startup_width = w;
                    self.state.config.window.startup_height = h;
                    if self.state.config.window.startup_size_mode
                        == pawsh_config::WindowStartupSizeMode::RememberLast
                    {
                        let _ = self.state.config.window.record_remembered_size(w, h, false);
                    }
                    self.state.workspace_ui.clear_input_focus();
                    self.state
                        .workspace_ui
                        .sync_inputs_from_window(&self.state.config.window);
                }
                self.apply_startup_size_to_window(window);
            }
            CoreWorkspaceAction::ResetStartupSize => {
                self.state.config.window.startup_width =
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_WIDTH;
                self.state.config.window.startup_height =
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_HEIGHT;
                let _ = self.state.config.window.clear_remembered_size();
                self.state.workspace_ui.clear_input_focus();
                self.state
                    .workspace_ui
                    .sync_inputs_from_window(&self.state.config.window);
            }
            CoreWorkspaceAction::SetStartupWidthInputFocus(focused) => {
                self.state.workspace_ui.width_focused = focused;
                if focused {
                    self.state.settings_search_ui.clear_input_focus();
                    self.state.workspace_ui.height_focused = false;
                    self.state.workspace_ui.height_input.collapse_selection();
                } else {
                    self.state.workspace_ui.width_input.collapse_selection();
                }
                cx.notify();
                return;
            }
            CoreWorkspaceAction::SetStartupWidthInputSelection { anchor, cursor } => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.workspace_ui.width_focused = true;
                self.state.workspace_ui.height_focused = false;
                self.state.workspace_ui.height_input.collapse_selection();
                self.state
                    .workspace_ui
                    .width_input
                    .set_selection(anchor, cursor);
                cx.notify();
                return;
            }
            CoreWorkspaceAction::ClearStartupWidthInput => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.workspace_ui.width_input.clear();
                self.state.workspace_ui.width_focused = true;
                self.state.workspace_ui.height_focused = false;
                self.state.workspace_ui.height_input.collapse_selection();
                cx.notify();
                return;
            }
            CoreWorkspaceAction::SetStartupHeightInputFocus(focused) => {
                self.state.workspace_ui.height_focused = focused;
                if focused {
                    self.state.settings_search_ui.clear_input_focus();
                    self.state.workspace_ui.width_focused = false;
                    self.state.workspace_ui.width_input.collapse_selection();
                } else {
                    self.state.workspace_ui.height_input.collapse_selection();
                }
                cx.notify();
                return;
            }
            CoreWorkspaceAction::SetStartupHeightInputSelection { anchor, cursor } => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.workspace_ui.height_focused = true;
                self.state.workspace_ui.width_focused = false;
                self.state.workspace_ui.width_input.collapse_selection();
                self.state
                    .workspace_ui
                    .height_input
                    .set_selection(anchor, cursor);
                cx.notify();
                return;
            }
            CoreWorkspaceAction::ClearStartupHeightInput => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.workspace_ui.height_input.clear();
                self.state.workspace_ui.height_focused = true;
                self.state.workspace_ui.width_focused = false;
                self.state.workspace_ui.width_input.collapse_selection();
                cx.notify();
                return;
            }
            CoreWorkspaceAction::SetActiveSessionsDisplay(mode) => {
                let follow = self.apply_active_sessions_display(mode, window, cx);
                for act in follow {
                    self.dispatch_host_action(act, window, cx);
                }
                return;
            }
            CoreWorkspaceAction::SetAlwaysOnTop(enabled) => {
                self.state.config.window.always_on_top = enabled;
                self.state.always_on_top = enabled;
                crate::workbench::window_modes::apply_always_on_top(
                    window,
                    enabled,
                    &self.chrome.window_alive,
                    cx,
                );
            }
            CoreWorkspaceAction::SetMinimizeToTray(enabled) => {
                self.state.config.window.minimize_to_tray = enabled;
                if !enabled {
                    self.chrome.system_tray.remove_tray_icon();
                }
            }
            CoreWorkspaceAction::SetQuakeEnabled(enabled) => {
                self.set_quake_enabled(enabled, window, cx);
            }
            CoreWorkspaceAction::SetQuakeEdge(edge) => {
                self.state.config.window.quake.edge = edge;
                self.refresh_active_quake_visor(window, cx);
            }
            CoreWorkspaceAction::SetQuakeHeightPercent(pct) => {
                self.state.config.window.quake.height_percent = pct.clamp(
                    pawsh_config::QuakeSettings::MIN_HEIGHT_PERCENT,
                    pawsh_config::QuakeSettings::MAX_HEIGHT_PERCENT,
                );
                self.refresh_active_quake_visor(window, cx);
            }
            CoreWorkspaceAction::SetQuakeHideOnBlur(enabled) => {
                self.state.config.window.quake.hide_on_blur = enabled;
            }
            CoreWorkspaceAction::SetQuakeHideDockIcon(enabled) => {
                self.state.config.window.quake.hide_dock_icon = enabled;
                self.sync_macos_quake_dock_icon(window, cx);
            }
            CoreWorkspaceAction::SetQuakeWidthPercent(pct) => {
                self.state.config.window.quake.width_percent = pct.clamp(
                    pawsh_config::QuakeSettings::MIN_WIDTH_PERCENT,
                    pawsh_config::QuakeSettings::MAX_WIDTH_PERCENT,
                );
                self.refresh_active_quake_visor(window, cx);
            }
            CoreWorkspaceAction::SetQuakeEdgeMarginPx(margin) => {
                self.state.config.window.quake.edge_margin_px =
                    margin.min(pawsh_config::QuakeSettings::MAX_EDGE_MARGIN_PX);
                self.refresh_active_quake_visor(window, cx);
            }
            CoreWorkspaceAction::SetQuakeMonitor(monitor) => {
                self.state.config.window.quake.monitor = monitor.sanitized();
                self.refresh_active_quake_visor(window, cx);
            }
            CoreWorkspaceAction::ApplyQuakeLayoutPreset(preset) => {
                self.state.config.window.quake.layout = preset.layout();
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeSwapBars(enabled) => {
                self.state.config.window.quake.layout.swap_bars = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeCompactBars(enabled) => {
                self.state.config.window.quake.layout.compact_bars = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeTabBarMode(mode) => {
                self.state.config.window.quake.layout.tab_bar_mode = mode;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeStatusBarMode(mode) => {
                self.state.config.window.quake.layout.status_bar_mode = mode;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeHideWindowControls(enabled) => {
                self.state.config.window.quake.layout.hide_window_controls = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeHideToolbarActions(enabled) => {
                self.state.config.window.quake.layout.hide_toolbar_actions = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeHideSidebars(enabled) => {
                self.state.config.window.quake.layout.hide_sidebars = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetQuakeHideAccessoryBars(enabled) => {
                self.state.config.window.quake.layout.hide_accessory_bars = enabled;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
            }
            CoreWorkspaceAction::SetMcpServerEnabled(enabled) => {
                self.set_mcp_server_enabled(enabled, cx);
                return;
            }
        }

        self.schedule_debounced_save(cx);
        cx.notify();
    }

    /// Canonical Core handler for toggling the local Pawsh MCP Server bridge (`pawsh mcp`),
    /// shared by both Core's `AI & MCP` fallback tab and `HostAction::SetMcpServerEnabled`
    /// emitted by `pawsh-plugin-ai`.
    pub(crate) fn set_mcp_server_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let mut mcp_cfg = crate::mcp_server::read_mcp_server_config(&self.state.config);
        mcp_cfg.enabled = enabled;
        crate::mcp_server::write_mcp_server_config(&mut self.state.config, mcp_cfg);
        self.state.workspace_ui.mcp_server_enabled = enabled;
        if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
            let pid = crate::mcp_server::MCP_SERVER_CONFIG_KEY.to_string();
            let cfg_clone = self
                .state
                .config
                .plugins
                .raw_settings(crate::mcp_server::MCP_SERVER_CONFIG_KEY)
                .cloned()
                .unwrap_or_else(|| toml::Value::Table(toml::map::Map::new()));
            cx.update_global::<crate::workspace_hub::AppSharedContext, _>(|shared, _cx| {
                shared.publish_plugin_config(&pid, cfg_clone);
            });
        }
        self.state.settings_search_ui.bump_plugin_config_revision();
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    /// Updates `config.ui.active_sessions_display`, persists config, and ensures a left session
    /// sidebar is visible when switching into `LeftList`-only mode.
    pub(crate) fn apply_active_sessions_display(
        &mut self,
        mode: pawsh_config::ActiveSessionsDisplay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<HostAction> {
        let changed = self.state.config.ui.active_sessions_display != mode;
        self.state.config.ui.active_sessions_display = mode;
        let mut follow = Vec::new();
        if mode == pawsh_config::ActiveSessionsDisplay::LeftList {
            let ssh_id = PluginId::from("pawsh.ssh");
            let tabs_id = PluginId::from("pawsh.tabs");
            let open_target = if self.services.ui_extensions.is_active(&ssh_id) {
                Some((ssh_id, CommandId::new("ssh.open_sidebar")))
            } else if self.services.ui_extensions.is_active(&tabs_id) {
                Some((tabs_id, CommandId::new("tabs.open_sidebar")))
            } else {
                None
            };
            if let Some((owner, cmd)) = open_target {
                let emitted = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
                    ui_ext.handle_command(&owner, &cmd, view, window, cx)
                });
                follow.extend(emitted);
            }
        }
        if changed {
            self.schedule_debounced_save(cx);
            self.bump_shared_ui_revision(cx);
        }
        cx.notify();
        follow
    }

    /// Handles actions emitted by Core's built-in `Updates` preferences tab.
    pub fn handle_core_update_action(
        &mut self,
        action: CoreUpdateAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.services.updater.is_enabled()
            && !matches!(
                action,
                CoreUpdateAction::OpenReleaseUrl(_) | CoreUpdateAction::CopyCommand(_)
            )
        {
            return;
        }
        let mut persist = false;
        match action {
            CoreUpdateAction::CheckNow => {
                tracing::info!("user triggered manual update check");
                self.services.updater.check_now(true);
            }
            CoreUpdateAction::DownloadUpdate => {
                tracing::info!("user triggered update download");
                self.services.updater.start_download();
            }
            CoreUpdateAction::CancelDownload => {
                tracing::info!("user cancelled update download");
                self.services.updater.cancel_download();
            }
            CoreUpdateAction::InstallAndRestart => {
                tracing::info!("user triggered update install and restart");
                let rx = self.services.updater.install_ready_update();
                cx.spawn(async move |this, cx| {
                    if let Ok(outcome) = rx.await {
                        let _ = this.update(cx, |wb, cx| match outcome {
                            Ok(ApplyOutcome::RestartRequired) => {
                                wb.services
                                    .workspace_hub
                                    .unregister_window(wb.state.window_id);
                                wb.services.plugin_host.shutdown_all();
                                wb.sessions.manager.close_all();
                                wb.services.log_runtime.flush();
                                cx.quit();
                            }
                            Ok(ApplyOutcome::ManualActionRequired { .. }) | Err(_) => {
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
            CoreUpdateAction::SkipVersion(ver) => {
                self.state.config.update.skipped_version = Some(ver);
                self.services
                    .updater
                    .update_settings(&self.state.config.update);
                persist = true;
            }
            CoreUpdateAction::ClearSkippedVersion => {
                self.state.config.update.skipped_version = None;
                self.services
                    .updater
                    .update_settings(&self.state.config.update);
                persist = true;
            }
            CoreUpdateAction::SetAutoCheck(enabled) => {
                self.state.config.update.auto_check = enabled;
                self.services
                    .updater
                    .update_settings(&self.state.config.update);
                persist = true;
            }
            CoreUpdateAction::SetChannel(channel) => {
                tracing::info!(?channel, "update channel changed");
                self.state.config.update.channel = channel;
                self.services
                    .updater
                    .update_settings(&self.state.config.update);
                persist = true;
            }
            CoreUpdateAction::SetIntervalHours(hours) => {
                self.state.config.update.check_interval_hours = hours;
                self.services
                    .updater
                    .update_settings(&self.state.config.update);
                persist = true;
            }
            CoreUpdateAction::OpenReleaseUrl(url) => {
                self.services.updater.open_release_url(&url);
            }
            CoreUpdateAction::RevealFile(path) => {
                UpdateManager::reveal_file(&path);
            }
            CoreUpdateAction::CopyCommand(cmd) => {
                if !cmd.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                }
            }
        }

        if persist {
            self.schedule_debounced_save(cx);
        }
        cx.notify();
    }
}
