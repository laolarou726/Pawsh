//! Built-in Core (`core.*`) typed Fluent translation catalog and shared common UI vocabulary.
//!
//! Backed by `crates/pawsh-core/locales/{en,zh-CN}/core.ftl` and verified at compile time.

use super::text::TranslationBundle;

crate::define_catalog! {
    /// Built-in Core translation keys (`core.*` namespace), including shared common action
    /// and state vocabulary reusable across `pawsh-app` and all plugins.
    pub catalog CoreKey (namespace = "core", catalog = "core") {
        // Preferences & navigation
        Preferences => "preferences",
        TabTerminal => "tab.terminal",
        TabPlugins => "tab.plugins",

        // Language
        Language => "language",
        LanguageFollowSystem => "language.follow_system",

        // Cursor
        CursorStyle => "cursor.style",
        CursorBlinkStyle => "cursor.blink_style",
        CursorBlinkSolid => "cursor.blink.solid",
        CursorBlinkStepBlink => "cursor.blink.step_blink",
        CursorBlinkSmoothFade => "cursor.blink.smooth_fade",
        CursorBlinkPulse => "cursor.blink.pulse",
        CursorBlinkRate => "cursor.blink_rate",

        // Logging
        LoggingTitle => "logging.title",
        LoggingLevel => "logging.level",
        LoggingOpenDir => "logging.open_dir",

        // Connection status
        StatusConnected => "status.connected",
        StatusConnecting => "status.connecting",
        StatusAuthenticating => "status.authenticating",
        StatusReconnecting => "status.reconnecting" (fn status_reconnecting(attempt)),
        StatusDisconnected => "status.disconnected",
        StatusError => "status.error" (fn status_error(message)),

        // Plugins lifecycle
        PluginsEnableAll => "plugins.enable_all",
        PluginsDisableAll => "plugins.disable_all",
        PluginsActive => "plugins.active",
        PluginsDisabled => "plugins.disabled",
        PluginsFaulted => "plugins.faulted",

        // Core actions
        ActionNewTab => "action.new_tab",
        ActionNewWindow => "action.new_window",
        ActionClose => "action.close",
        ActionCloseTab => "action.close_tab",
        ActionClearScrollback => "action.clear_scrollback",
        ActionCopy => "action.copy",
        ActionPaste => "action.paste",
        ActionCancel => "action.cancel",
        ActionSave => "action.save",
        ActionReset => "action.reset",

        // Terminal modes & protocol prompts
        ViMode => "vi.mode",
        ViVisualChar => "vi.visual_char",
        ViVisualLine => "vi.visual_line",
        ViVisualBlock => "vi.visual_block",
        ViYanked => "vi.yanked",
        HintsTitle => "hints.title",
        ClipboardReadPrompt => "clipboard.read_prompt",

        // Progress states
        ProgressHidden => "progress.hidden",
        ProgressNormal => "progress.normal",
        ProgressError => "progress.error",
        ProgressIndeterminate => "progress.indeterminate",
        ProgressPaused => "progress.paused",

        // Pane layout
        LayoutEqualize => "layout.equalize",
        LayoutSwapPanes => "layout.swap_panes",
        LayoutBreakPane => "layout.break_pane",

        // Shared common UI vocabulary (reusable across App & all plugins)
        CommonClose => "common.close",
        CommonCancel => "common.cancel",
        CommonSave => "common.save",
        CommonDelete => "common.delete",
        CommonClear => "common.clear",
        CommonEdit => "common.edit",
        CommonCopy => "common.copy",
        CommonPaste => "common.paste",
        CommonReset => "common.reset",
        CommonNone => "common.none",
        CommonAuto => "common.auto",
        CommonCustom => "common.custom",
        CommonActive => "common.active",
        CommonBrowse => "common.browse",
        CommonBrowseFile => "common.browse_file",
        CommonBrowseFolder => "common.browse_folder",
        CommonSelectFile => "common.select_file",
        CommonSelectFiles => "common.select_files",
        CommonSelectFolder => "common.select_folder",
        CommonChooseSaveLocation => "common.choose_save_location",
    }
}

/// Built-in Core English (`en`) Fluent translation bundle.
pub const CORE_BUNDLE_EN: TranslationBundle = CoreKey::BUNDLE_EN;

/// Built-in Core Simplified Chinese (`zh-CN`) Fluent translation bundle.
pub const CORE_BUNDLE_ZH_CN: TranslationBundle = CoreKey::BUNDLE_ZH_CN;

/// Combined Core built-in Fluent bundles (`en`, `zh-CN`, plus any discovered locales).
pub const CORE_BUNDLES: &[TranslationBundle] = CoreKey::BUNDLES;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;

    #[test]
    fn core_catalog_is_valid_and_complete() {
        crate::assert_catalog_valid!(CoreKey);
        assert_eq!(CoreKey::Preferences.key(), "core.preferences");
        assert_eq!(CoreKey::Preferences.resolve(Locale::En), "Preferences");
        assert_eq!(CoreKey::Preferences.resolve(Locale::ZhCn), "偏好设置");
        assert_eq!(CoreKey::CommonDelete.resolve(Locale::ZhCn), "删除");
        assert_eq!(
            CoreKey::status_reconnecting(2u32).format_static(Locale::En),
            "Reconnecting (#2)…"
        );
    }
}
