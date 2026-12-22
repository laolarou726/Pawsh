//! Built-in Core (`core.*`) typed translation catalog and shared common UI vocabulary.

use super::text::TranslationBundle;

crate::define_catalog! {
    /// Built-in Core translation keys (`core.*` namespace), including shared common action
    /// and state vocabulary reusable across `pawsh-app` and all plugins.
    pub catalog CoreKey (namespace = "core") {
        // Preferences & navigation
        Preferences => "preferences" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        TabTerminal => "tab.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        TabPlugins => "tab.plugins" {
            en: "Plugins",
            zh_cn: "插件",
        },

        // Language
        Language => "language" {
            en: "Language",
            zh_cn: "界面语言",
        },
        LanguageFollowSystem => "language.follow_system" {
            en: "Follow System",
            zh_cn: "跟随系统",
        },

        // Cursor
        CursorStyle => "cursor.style" {
            en: "Cursor Style",
            zh_cn: "光标样式",
        },
        CursorBlinkStyle => "cursor.blink_style" {
            en: "Cursor Blink Style",
            zh_cn: "光标闪烁模式",
        },
        CursorBlinkSolid => "cursor.blink.solid" {
            en: "Solid",
            zh_cn: "常亮",
        },
        CursorBlinkStepBlink => "cursor.blink.step_blink" {
            en: "Blink",
            zh_cn: "闪烁",
        },
        CursorBlinkSmoothFade => "cursor.blink.smooth_fade" {
            en: "Fade",
            zh_cn: "平滑淡入淡出",
        },
        CursorBlinkPulse => "cursor.blink.pulse" {
            en: "Pulse",
            zh_cn: "呼吸脉冲",
        },
        CursorBlinkRate => "cursor.blink_rate" {
            en: "Blink Rate",
            zh_cn: "闪烁频率",
        },

        // Logging
        LoggingTitle => "logging.title" {
            en: "Application Logging",
            zh_cn: "应用日志",
        },
        LoggingLevel => "logging.level" {
            en: "Log Level",
            zh_cn: "日志级别",
        },
        LoggingOpenDir => "logging.open_dir" {
            en: "Open Logs Folder",
            zh_cn: "打开日志目录",
        },

        // Connection status
        StatusConnected => "status.connected" {
            en: "Connected",
            zh_cn: "已连接",
        },
        StatusConnecting => "status.connecting" {
            en: "Connecting…",
            zh_cn: "正在连接…",
        },
        StatusAuthenticating => "status.authenticating" {
            en: "Authenticating…",
            zh_cn: "正在认证…",
        },
        StatusReconnecting => "status.reconnecting" (fn status_reconnecting(attempt)) {
            en: "Reconnecting (#{attempt})…",
            zh_cn: "正在重连 (#{attempt})…",
        },
        StatusDisconnected => "status.disconnected" {
            en: "Disconnected",
            zh_cn: "已断开",
        },
        StatusError => "status.error" (fn status_error(message)) {
            en: "Error · {message}",
            zh_cn: "错误 · {message}",
        },

        // Plugins lifecycle
        PluginsEnableAll => "plugins.enable_all" {
            en: "Enable All",
            zh_cn: "全部启用",
        },
        PluginsDisableAll => "plugins.disable_all" {
            en: "Disable All (Core Only)",
            zh_cn: "全部禁用（纯核心模式）",
        },
        PluginsActive => "plugins.active" {
            en: "Active",
            zh_cn: "已启用",
        },
        PluginsDisabled => "plugins.disabled" {
            en: "Disabled",
            zh_cn: "已禁用",
        },
        PluginsFaulted => "plugins.faulted" {
            en: "Faulted",
            zh_cn: "异常",
        },

        // Core actions
        ActionNewTab => "action.new_tab" {
            en: "New Local Terminal Tab",
            zh_cn: "新建本地终端标签页",
        },
        ActionNewWindow => "action.new_window" {
            en: "New Window",
            zh_cn: "新建窗口",
        },
        ActionClose => "action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ActionCloseTab => "action.close_tab" {
            en: "Close Current Tab",
            zh_cn: "关闭当前标签页",
        },
        ActionClearScrollback => "action.clear_scrollback" {
            en: "Clear Scrollback",
            zh_cn: "清空回滚缓冲区",
        },
        ActionCopy => "action.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        ActionPaste => "action.paste" {
            en: "Paste",
            zh_cn: "粘贴",
        },
        ActionCancel => "action.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ActionSave => "action.save" {
            en: "Save",
            zh_cn: "保存",
        },
        ActionReset => "action.reset" {
            en: "Reset",
            zh_cn: "重置",
        },

        // Terminal modes & protocol prompts
        ViMode => "vi.mode" {
            en: "Copy / Vi Mode",
            zh_cn: "复制 / Vi 模式",
        },
        ViVisualChar => "vi.visual_char" {
            en: "Visual",
            zh_cn: "字符选择",
        },
        ViVisualLine => "vi.visual_line" {
            en: "Visual Line",
            zh_cn: "行选择",
        },
        ViVisualBlock => "vi.visual_block" {
            en: "Visual Block",
            zh_cn: "块选择",
        },
        ViYanked => "vi.yanked" {
            en: "Copied selection",
            zh_cn: "已复制选区",
        },
        HintsTitle => "hints.title" {
            en: "Quick Select Hints",
            zh_cn: "快速选择提示",
        },
        ClipboardReadPrompt => "clipboard.read_prompt" {
            en: "Allow terminal program to read clipboard?",
            zh_cn: "是否允许终端程序读取剪贴板？",
        },

        // Progress states
        ProgressHidden => "progress.hidden" {
            en: "Idle",
            zh_cn: "空闲",
        },
        ProgressNormal => "progress.normal" {
            en: "In Progress",
            zh_cn: "进行中",
        },
        ProgressError => "progress.error" {
            en: "Error",
            zh_cn: "错误",
        },
        ProgressIndeterminate => "progress.indeterminate" {
            en: "Working…",
            zh_cn: "处理中…",
        },
        ProgressPaused => "progress.paused" {
            en: "Paused",
            zh_cn: "已暂停",
        },

        // Pane layout
        LayoutEqualize => "layout.equalize" {
            en: "Equalize Split Panes",
            zh_cn: "均分分屏窗格",
        },
        LayoutSwapPanes => "layout.swap_panes" {
            en: "Swap Panes",
            zh_cn: "交换窗格",
        },
        LayoutBreakPane => "layout.break_pane" {
            en: "Break Pane to New Tab",
            zh_cn: "将窗格拆分为新标签页",
        },

        // Shared common UI vocabulary (reusable across App & all plugins)
        CommonClose => "common.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        CommonCancel => "common.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        CommonSave => "common.save" {
            en: "Save",
            zh_cn: "保存",
        },
        CommonDelete => "common.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        CommonClear => "common.clear" {
            en: "Clear",
            zh_cn: "清除",
        },
        CommonEdit => "common.edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        CommonCopy => "common.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        CommonPaste => "common.paste" {
            en: "Paste",
            zh_cn: "粘贴",
        },
        CommonReset => "common.reset" {
            en: "Reset",
            zh_cn: "重置",
        },
        CommonNone => "common.none" {
            en: "None",
            zh_cn: "无",
        },
        CommonAuto => "common.auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        CommonCustom => "common.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        CommonActive => "common.active" {
            en: "Active",
            zh_cn: "已启用",
        },
    }
}

/// Built-in Core English (`en`) translation bundle.
pub const CORE_BUNDLE_EN: TranslationBundle = CoreKey::BUNDLE_EN;

/// Built-in Core Simplified Chinese (`zh-CN`) translation bundle.
pub const CORE_BUNDLE_ZH_CN: TranslationBundle = CoreKey::BUNDLE_ZH_CN;

/// Combined Core built-in bundles (`en` + `zh-CN`).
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
