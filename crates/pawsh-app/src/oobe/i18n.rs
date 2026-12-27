//! Compile-time checked English (`en`) and Simplified Chinese (`zh-CN`) translation catalog
//! for the Pawsh Out-of-Box Experience (OOBE) first-run setup wizard (`oobe.*` namespace).
//!
//! Shares all 32 built-in plugin display names and descriptions from [`crate::i18n::plugins_meta`]
//! so OOBE Step 3 and Preferences -> Plugins stay 100% consistent with zero duplication.
//! Registered idempotently via [`ensure_oobe_i18n_registered`] (which batches into
//! [`crate::i18n::ensure_app_i18n_registered`]).

use crate::i18n::plugins_meta::{PLUGINS_META_OOBE_EN, PLUGINS_META_OOBE_ZH_CN};
use pawsh_core::TranslationBundle;

/// Owner identifier under which OOBE translation bundles are registered.
pub const OOBE_I18N_OWNER: &str = "pawsh.oobe";

pawsh_core::define_catalog! {
    /// Typed OOBE first-run setup wizard translation keys under namespace `"oobe"`.
    pub catalog OobeKey (namespace = "oobe") {
        // Window & Chrome
        WindowTitle => "window.title" {
            en: "Pawsh Setup",
            zh_cn: "Pawsh 初始配置",
        },
        HeaderSubtitle => "header.subtitle" {
            en: "First-Run Setup",
            zh_cn: "首次启动向导",
        },
        ActionSkipSetup => "action.skip_setup" {
            en: "Skip Setup",
            zh_cn: "跳过配置",
        },
        ActionSkip => "action.skip" {
            en: "Skip",
            zh_cn: "跳过",
        },
        ActionBack => "action.back" {
            en: "Back",
            zh_cn: "上一步",
        },
        ActionNext => "action.next" {
            en: "Continue",
            zh_cn: "继续",
        },
        ActionLaunch => "action.launch" {
            en: "Launch Pawsh",
            zh_cn: "启动 Pawsh",
        },
        ActionEdit => "action.edit" {
            en: "Change",
            zh_cn: "更改",
        },

        // 4-step progress stepper
        Step1Short => "step.1.short" {
            en: "Language",
            zh_cn: "语言",
        },
        Step2Short => "step.2.short" {
            en: "Appearance",
            zh_cn: "外观",
        },
        Step3Short => "step.3.short" {
            en: "Workspace",
            zh_cn: "工作区",
        },
        Step4Short => "step.4.short" {
            en: "Ready",
            zh_cn: "就绪",
        },
        Step1Title => "step.1.title" {
            en: "Welcome to Pawsh",
            zh_cn: "欢迎使用 Pawsh",
        },
        Step1Subtitle => "step.1.subtitle" {
            en: "Choose your interface language.",
            zh_cn: "选择界面语言。",
        },
        Step2Title => "step.2.title" {
            en: "Appearance",
            zh_cn: "外观",
        },
        Step3Title => "step.3.title" {
            en: "Workspace Setup",
            zh_cn: "工作区配置",
        },
        Step4Title => "step.4.title" {
            en: "Ready to launch",
            zh_cn: "准备就绪",
        },

        // Step 1 — Language
        LangFollowSystemTitle => "lang.follow_system.title" {
            en: "Follow System",
            zh_cn: "跟随系统",
        },
        LangFollowSystemBadge => "lang.follow_system.badge" (fn lang_follow_system_badge(locale)) {
            en: "Follow System ({locale})",
            zh_cn: "跟随系统（{locale}）",
        },
        LangEnTitle => "lang.en.title" {
            en: "English",
            zh_cn: "English",
        },
        LangEnPreview => "lang.en.preview" {
            en: "Terminal · Themes · Plugins",
            zh_cn: "Terminal · Themes · Plugins",
        },
        LangZhTitle => "lang.zh.title" {
            en: "简体中文",
            zh_cn: "简体中文",
        },
        LangZhPreview => "lang.zh.preview" {
            en: "终端 · 主题配色 · 插件生态",
            zh_cn: "终端 · 主题配色 · 插件生态",
        },
        LangSelectedBadge => "lang.selected_badge" {
            en: "Active",
            zh_cn: "已选择",
        },

        // Step 2 — Theme & Colors
        ThemeModeLabel => "theme.mode.label" {
            en: "APPEARANCE MODE",
            zh_cn: "外观模式",
        },
        ThemeModeFollowSystem => "theme.mode.follow_system" {
            en: "System",
            zh_cn: "跟随系统",
        },
        ThemeModeDark => "theme.mode.dark" {
            en: "Dark",
            zh_cn: "深色",
        },
        ThemeModeLight => "theme.mode.light" {
            en: "Light",
            zh_cn: "浅色",
        },
        ThemePreviewBadgeFollow => "theme.preview_badge.follow" (fn theme_preview_badge_follow(tone)) {
            en: "System · {tone}",
            zh_cn: "系统 · {tone}",
        },
        ThemePreviewBadgeFixed => "theme.preview_badge.fixed" (fn theme_preview_badge_fixed(tone)) {
            en: "{tone}",
            zh_cn: "{tone}",
        },
        ThemeToneDark => "theme.tone.dark" {
            en: "Dark",
            zh_cn: "深色",
        },
        ThemeToneLight => "theme.tone.light" {
            en: "Light",
            zh_cn: "浅色",
        },
        ThemePairDarkLabel => "theme.pair.dark_label" {
            en: "Dark",
            zh_cn: "深色",
        },
        ThemePairLightLabel => "theme.pair.light_label" {
            en: "Light",
            zh_cn: "浅色",
        },
        ThemePairPreviewDark => "theme.pair.preview_dark" {
            en: "Preview Dark",
            zh_cn: "预览深色",
        },
        ThemePairPreviewLight => "theme.pair.preview_light" {
            en: "Preview Light",
            zh_cn: "预览浅色",
        },
        ThemeGridSection => "theme.grid.section" {
            en: "COLOR PALETTES",
            zh_cn: "主题配色",
        },
        ThemeCustomizeSection => "theme.customize.section" {
            en: "Customize colors & motion",
            zh_cn: "自定义配色与动效",
        },
        ThemeAccentLabel => "theme.accent.label" {
            en: "Accent",
            zh_cn: "强调色",
        },
        ThemeAccentSystem => "theme.accent.system" {
            en: "System Accent",
            zh_cn: "系统强调色",
        },
        ThemeAccentDefault => "theme.accent.default" {
            en: "Default",
            zh_cn: "默认",
        },
        ThemeAccentSky => "theme.accent.sky" {
            en: "Sky",
            zh_cn: "天蓝",
        },
        ThemeAccentIndigo => "theme.accent.indigo" {
            en: "Indigo",
            zh_cn: "靛蓝",
        },
        ThemeAccentViolet => "theme.accent.violet" {
            en: "Violet",
            zh_cn: "紫罗兰",
        },
        ThemeAccentEmerald => "theme.accent.emerald" {
            en: "Emerald",
            zh_cn: "翡翠绿",
        },
        ThemeAccentAmber => "theme.accent.amber" {
            en: "Amber",
            zh_cn: "琥珀黄",
        },
        ThemeAccentRose => "theme.accent.rose" {
            en: "Rose",
            zh_cn: "玫瑰红",
        },
        ThemeAccentCyan => "theme.accent.cyan" {
            en: "Cyan",
            zh_cn: "青色",
        },
        ThemeBgLabel => "theme.bg.label" {
            en: "Terminal Background",
            zh_cn: "终端背景色调",
        },
        ThemeBgDefault => "theme.bg.default" {
            en: "Theme Default",
            zh_cn: "跟随主题",
        },
        ThemeBgObsidian => "theme.bg.obsidian" {
            en: "Obsidian",
            zh_cn: "曜石黑",
        },
        ThemeBgSlate => "theme.bg.slate" {
            en: "Deep Slate",
            zh_cn: "深蓝灰",
        },
        ThemeBgCharcoal => "theme.bg.charcoal" {
            en: "Charcoal",
            zh_cn: "暖炭灰",
        },
        ThemeBgSnow => "theme.bg.snow" {
            en: "Crisp Snow",
            zh_cn: "雪白",
        },
        ThemeCursorLabel => "theme.cursor.label" {
            en: "Cursor Tint",
            zh_cn: "光标颜色",
        },
        ThemeCursorDefault => "theme.cursor.default" {
            en: "Theme Default",
            zh_cn: "跟随主题",
        },
        ThemeCursorAccent => "theme.cursor.accent" {
            en: "Match Accent",
            zh_cn: "同步强调色",
        },
        ThemeCursorCyan => "theme.cursor.cyan" {
            en: "Electric Cyan",
            zh_cn: "电光青",
        },
        ThemeCursorMint => "theme.cursor.mint" {
            en: "Mint",
            zh_cn: "薄荷绿",
        },
        ThemeCursorAmber => "theme.cursor.amber" {
            en: "Amber",
            zh_cn: "暖琥珀",
        },
        ThemeCursorCoral => "theme.cursor.coral" {
            en: "Coral",
            zh_cn: "珊瑚红",
        },
        ThemeBlinkLabel => "theme.blink.label" {
            en: "Cursor Blink",
            zh_cn: "光标动画",
        },
        ThemeBlinkSolid => "theme.blink.solid" {
            en: "Solid",
            zh_cn: "常亮",
        },
        ThemeBlinkStepBlink => "theme.blink.step_blink" {
            en: "Blink",
            zh_cn: "闪烁",
        },
        ThemeBlinkSmoothFade => "theme.blink.smooth_fade" {
            en: "Fade",
            zh_cn: "淡入淡出",
        },
        ThemeBlinkPulse => "theme.blink.pulse" {
            en: "Pulse",
            zh_cn: "呼吸脉冲",
        },

        // Motion & Low-End PC Performance
        MotionSection => "motion.section" {
            en: "Motion & Performance",
            zh_cn: "动效与性能",
        },
        MotionHeaderLabel => "motion.header_label" (fn motion_header_label(preset)) {
            en: "Motion: {preset}",
            zh_cn: "动效：{preset}",
        },
        MotionHeaderTooltip => "motion.header_tooltip" {
            en: "Click to cycle animation preset (Balanced / Low-End PC / Off)",
            zh_cn: "点击快速切换动画性能模式（均衡 / 低配优化 / 关闭）",
        },
        MotionPresetUltra => "motion.preset.ultra" {
            en: "Full",
            zh_cn: "全特效",
        },
        MotionPresetBalanced => "motion.preset.balanced" {
            en: "Balanced",
            zh_cn: "均衡",
        },
        MotionPresetLowEnd => "motion.preset.low_end" {
            en: "Reduced",
            zh_cn: "精简",
        },
        MotionPresetMinimal => "motion.preset.minimal" {
            en: "Minimal",
            zh_cn: "极简",
        },
        MotionPresetOff => "motion.preset.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        MotionHintUltra => "motion.hint.ultra" {
            en: "Full animations",
            zh_cn: "完整动画",
        },
        MotionHintBalanced => "motion.hint.balanced" {
            en: "Springs and transitions",
            zh_cn: "弹簧与过渡动画",
        },
        MotionHintLowEnd => "motion.hint.low_end" {
            en: "Fades only",
            zh_cn: "仅淡入淡出",
        },
        MotionHintMinimal => "motion.hint.minimal" {
            en: "Quick fades",
            zh_cn: "快速淡入淡出",
        },
        MotionHintOff => "motion.hint.off" {
            en: "No animations",
            zh_cn: "无动画",
        },
        MotionOsReducedHint => "motion.os_reduced_hint" {
            en: "OS reduced motion is active.",
            zh_cn: "系统已开启减弱动态效果。",
        },
        SummaryMotionBadge => "summary.motion.badge" (fn summary_motion_badge(preset)) {
            en: "Motion · {preset}",
            zh_cn: "动效 · {preset}",
        },
        ThemeTerminalPreviewTitle => "theme.terminal_preview.title" {
            en: "Preview",
            zh_cn: "预览",
        },
        ThemeTerminalPreviewTab => "theme.terminal_preview.tab" {
            en: "pawsh — ~/workspace",
            zh_cn: "pawsh — ~/workspace",
        },
        ThemeTerminalPreviewStatus => "theme.terminal_preview.status" {
            en: "main · clean",
            zh_cn: "main · 工作区干净",
        },

        // Step 3 — Plugins
        PluginsPresetRecommended => "plugins.preset.recommended" {
            en: "Recommended",
            zh_cn: "推荐配置",
        },
        PluginsPresetFullSuite => "plugins.preset.full_suite" {
            en: "Full Suite",
            zh_cn: "完整套件",
        },
        PluginsPresetMinimal => "plugins.preset.minimal" {
            en: "Minimal",
            zh_cn: "极简",
        },
        PluginsPresetAllOn => "plugins.preset.all_on" {
            en: "All On",
            zh_cn: "全部开启",
        },
        PluginsPresetCustom => "plugins.preset.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        PluginsPresetRecommendedDesc => "plugins.preset.recommended.desc" {
            en: "Daily essentials for terminal and SSH",
            zh_cn: "日常终端与 SSH 常用功能",
        },
        PluginsPresetMinimalDesc => "plugins.preset.minimal.desc" {
            en: "Clean terminal with theme support only",
            zh_cn: "纯净终端，仅保留主题配色支持",
        },
        PluginsPresetFullSuiteDesc => "plugins.preset.full_suite.desc" {
            en: "Enable every built-in feature",
            zh_cn: "启用全部内置功能",
        },
        PluginsCustomizeDisclosure => "plugins.customize.disclosure" (fn plugins_customize_disclosure(enabled, total)) {
            en: "Customize individual plugins ({enabled} / {total})",
            zh_cn: "自定义单个插件（{enabled} / {total}）",
        },
        PluginsSelectedCount => "plugins.selected_count" (fn plugins_selected_count(enabled, total)) {
            en: "{enabled} / {total} enabled",
            zh_cn: "已启用 {enabled} / {total}",
        },
        PluginsCatAppearance => "plugins.cat.appearance" {
            en: "Appearance",
            zh_cn: "外观",
        },
        PluginsCatProductivity => "plugins.cat.productivity" {
            en: "Productivity",
            zh_cn: "效率",
        },
        PluginsCatRemoteSsh => "plugins.cat.remote_ssh" {
            en: "Remote & Transports",
            zh_cn: "远程与传输",
        },
        PluginsCatWorkspace => "plugins.cat.workspace" {
            en: "Workspace",
            zh_cn: "工作区",
        },
        PluginsCatCount => "plugins.cat.count" (fn plugins_cat_count(enabled, total)) {
            en: "{enabled} / {total}",
            zh_cn: "{enabled} / {total}",
        },
        PluginsCoreOnlyTitle => "plugins.core_only.title" {
            en: "Core Only",
            zh_cn: "仅核心",
        },
        PluginsCoreOnlyDesc => "plugins.core_only.desc" {
            en: "No optional plugins in this build.",
            zh_cn: "当前构建未包含可选插件。",
        },
        PluginsBadgeRecommended => "plugins.badge.recommended" {
            en: "Recommended",
            zh_cn: "推荐",
        },
        PluginsBadgeRequires => "plugins.badge.requires" (fn plugins_badge_requires(dep)) {
            en: "Requires {dep}",
            zh_cn: "需要 {dep}",
        },

        // Feature tags (all 33 plugins)
        TagThemes => "tag.themes" {
            en: "Themes",
            zh_cn: "主题",
        },
        TagAcrylic => "tag.acrylic" {
            en: "Acrylic",
            zh_cn: "亚克力",
        },
        TagMotion => "tag.motion" {
            en: "Motion",
            zh_cn: "动效",
        },
        TagRegex => "tag.regex" {
            en: "Keyword & Regex",
            zh_cn: "关键词 / 正则",
        },
        TagQuickActions => "tag.quick_actions" {
            en: "Omni-Search",
            zh_cn: "全局搜索",
        },
        TagShellBlocks => "tag.shell_blocks" {
            en: "Blocks",
            zh_cn: "命令块",
        },
        TagAutocomplete => "tag.autocomplete" {
            en: "Autocomplete",
            zh_cn: "智能补全",
        },
        TagMultiPane => "tag.multi_pane" {
            en: "Multi-Pane",
            zh_cn: "多窗格广播",
        },
        TagSshCore => "tag.ssh_core" {
            en: "SSH",
            zh_cn: "SSH",
        },
        TagFileTransfer => "tag.file_transfer" {
            en: "File Browser",
            zh_cn: "文件浏览",
        },
        TagDragDrop => "tag.drag_drop" {
            en: "Drag & Drop",
            zh_cn: "拖拽上传",
        },
        TagPortForward => "tag.port_forward" {
            en: "Port Forward",
            zh_cn: "端口转发",
        },
        TagSplits => "tag.splits" {
            en: "Nested Splits",
            zh_cn: "递归分屏",
        },
        TagStatusBar => "tag.status_bar" {
            en: "Bottom Bar",
            zh_cn: "底部状态栏",
        },
        TagMetrics => "tag.metrics" {
            en: "CPU & Network",
            zh_cn: "CPU / 网络",
        },
        TagProdSafety => "tag.prod_safety" {
            en: "Env Badges",
            zh_cn: "环境标识",
        },
        TagMinimap => "tag.minimap" {
            en: "Minimap",
            zh_cn: "小地图",
        },
        TagConsoleSearch => "tag.console_search" {
            en: "Find",
            zh_cn: "搜索",
        },
        TagNotifications => "tag.notifications" {
            en: "OS Alerts",
            zh_cn: "系统通知",
        },
        TagQuickLaunch => "tag.quick_launch" {
            en: "Jump List & Dock",
            zh_cn: "任务栏 / 程序坞",
        },
        TagHistoryPanel => "tag.history_panel" {
            en: "Local & Remote History",
            zh_cn: "本地与远程历史",
        },
        TagTabGroups => "tag.tab_groups" {
            en: "Tab Groups",
            zh_cn: "标签分组",
        },
        TagCloudSync => "tag.cloud_sync" {
            en: "Sync",
            zh_cn: "同步",
        },
        TagShortcutsHud => "tag.shortcuts_hud" {
            en: "Hold-a-Key",
            zh_cn: "长按速查",
        },
        TagSnippets => "tag.snippets" {
            en: "Templates",
            zh_cn: "命令模板",
        },
        TagRunbooks => "tag.runbooks" {
            en: "Runbooks",
            zh_cn: "操作手册",
        },
        TagTriggers => "tag.triggers" {
            en: "Automation",
            zh_cn: "自动触发",
        },
        TagRecorder => "tag.recorder" {
            en: "Asciinema",
            zh_cn: "会话录制",
        },
        TagAi => "tag.ai" {
            en: "AI",
            zh_cn: "AI",
        },
        TagSerial => "tag.serial" {
            en: "COM / TTY",
            zh_cn: "串口通信",
        },
        TagTelnet => "tag.telnet" {
            en: "TCP / Hex",
            zh_cn: "TCP 调试",
        },
        TagVnc => "tag.vnc" {
            en: "VNC",
            zh_cn: "VNC",
        },
        TagRdp => "tag.rdp" {
            en: "RDP",
            zh_cn: "RDP",
        },
        TagContainers => "tag.containers" {
            en: "Containers",
            zh_cn: "容器与 K8s",
        },
        TagMosh => "tag.mosh" {
            en: "Roaming UDP",
            zh_cn: "漫游 UDP",
        },
        TagMux => "tag.mux" {
            en: "tmux -CC / Mux",
            zh_cn: "会话复用",
        },
        TagExternalRuntime => "tag.external_runtime" {
            en: "WASM / Lua",
            zh_cn: "WASM / Lua",
        },

        // Dependency short names
        DepSsh => "dep.ssh" {
            en: "SSH",
            zh_cn: "SSH",
        },
        DepStatusBar => "dep.status_bar" {
            en: "Status Bar",
            zh_cn: "状态栏",
        },
        DepCommandBlocks => "dep.command_blocks" {
            en: "Command Blocks",
            zh_cn: "命令块",
        },

        // Step 4 — Summary
        SummaryLanguageTitle => "summary.language.title" {
            en: "Language",
            zh_cn: "语言",
        },
        SummaryLanguageFollow => "summary.language.follow" (fn summary_language_follow(locale)) {
            en: "Follow System ({locale})",
            zh_cn: "跟随系统（{locale}）",
        },
        SummaryThemeTitle => "summary.theme.title" {
            en: "Appearance",
            zh_cn: "外观",
        },
        SummaryThemeFollowPair => "summary.theme.follow_pair" (fn summary_theme_follow_pair(dark, light)) {
            en: "System · {dark} / {light}",
            zh_cn: "系统 · {dark} / {light}",
        },
        SummaryThemeFixed => "summary.theme.fixed" (fn summary_theme_fixed(mode, theme)) {
            en: "{mode} · {theme}",
            zh_cn: "{mode} · {theme}",
        },
        SummaryThemeSystemAccent => "summary.theme.system_accent" {
            en: "System Accent",
            zh_cn: "系统强调色",
        },
        SummaryThemeCustomAccent => "summary.theme.custom_accent" {
            en: "Custom Accent",
            zh_cn: "自定义强调色",
        },
        SummaryThemeCustomBg => "summary.theme.custom_bg" {
            en: "Custom BG",
            zh_cn: "自定义背景色",
        },
        SummaryThemeCustomCursor => "summary.theme.custom_cursor" {
            en: "Custom Cursor",
            zh_cn: "自定义光标色",
        },
        SummaryPluginsTitle => "summary.plugins.title" {
            en: "Features",
            zh_cn: "功能配置",
        },
        SummaryPluginsValue => "summary.plugins.value" (fn summary_plugins_value(preset, enabled, total)) {
            en: "{preset} · {enabled} of {total} enabled",
            zh_cn: "{preset} · 已启用 {enabled} / {total}",
        },
        SummaryPluginsNone => "summary.plugins.none" {
            en: "Core only",
            zh_cn: "仅核心",
        },
        SummaryMotionTitle => "summary.motion.title" {
            en: "Motion",
            zh_cn: "动效",
        },
        CloudSyncSectionTitle => "cloud_sync.section.title" {
            en: "Encrypted Cloud Sync (Optional)",
            zh_cn: "端到端加密云端同步（可选）",
        },
        CloudSyncAutoToggleTitle => "cloud_sync.auto_toggle.title" {
            en: "Enable debounced auto-sync",
            zh_cn: "启用防抖自动同步",
        },
        CloudSyncAutoToggleDesc => "cloud_sync.auto_toggle.desc" {
            en: "Off by default. Coalesces rapid changes into one encrypted sync once a provider is configured (zero idle wakeups when off).",
            zh_cn: "默认关闭。配置同步服务商后，将在防抖间隔内合并连续变更并加密推送（关闭时零后台唤醒）。",
        },
        CloudSyncIntervalLabel => "cloud_sync.interval.label" {
            en: "Debounce interval",
            zh_cn: "防抖间隔",
        },
        CloudSyncIntervalSecs => "cloud_sync.interval.secs" (fn cloud_sync_interval_secs(secs)) {
            en: "{secs}s",
            zh_cn: "{secs} 秒",
        },
        CloudSyncIntervalMins => "cloud_sync.interval.mins" (fn cloud_sync_interval_mins(mins)) {
            en: "{mins}m",
            zh_cn: "{mins} 分钟",
        },
        SummaryCloudSyncTitle => "summary.cloud_sync.title" {
            en: "Cloud Sync",
            zh_cn: "云端同步",
        },
        SummaryCloudSyncOff => "summary.cloud_sync.off" {
            en: "Auto-sync off (manual)",
            zh_cn: "自动同步已关闭（手动）",
        },
        SummaryCloudSyncOn => "summary.cloud_sync.on" (fn summary_cloud_sync_on(interval)) {
            en: "Auto-sync on · {interval} debounce",
            zh_cn: "自动同步已开启 · {interval} 防抖",
        },
    }
}

/// English (`en`) OOBE UI translation bundle under namespace `"oobe"`.
pub const OOBE_EN: TranslationBundle = OobeKey::BUNDLE_EN;

/// Simplified Chinese (`zh-CN`) OOBE UI translation bundle under namespace `"oobe"`.
pub const OOBE_ZH_CN: TranslationBundle = OobeKey::BUNDLE_ZH_CN;

/// Combined static OOBE translation bundles (`en` + `zh-CN`), including all 32 shared built-in
/// plugin metadata entries (`oobe.plugin.<slug>.{name,desc}`).
pub const OOBE_BUNDLES: &[TranslationBundle] = &[
    OobeKey::BUNDLE_EN,
    OobeKey::BUNDLE_ZH_CN,
    PLUGINS_META_OOBE_EN,
    PLUGINS_META_OOBE_ZH_CN,
];

/// Ensures OOBE (and all `pawsh-app` + A11y) translation bundles are registered once into
/// [`pawsh_core::global_i18n`] via a single atomic batch.
#[inline]
pub fn ensure_oobe_i18n_registered() {
    crate::i18n::ensure_app_i18n_registered();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, PluginId};
    use std::collections::BTreeSet;

    #[test]
    fn oobe_catalog_is_valid_and_has_zero_duplicate_keys() {
        pawsh_core::assert_catalog_valid!(OobeKey);
        for locale in Locale::ALL {
            let mut seen = BTreeSet::new();
            for bundle in OOBE_BUNDLES {
                if bundle.locale != locale {
                    continue;
                }
                for &(subkey, value) in bundle.entries {
                    let full = format!("{}.{subkey}", bundle.namespace);
                    assert!(
                        seen.insert(full.clone()),
                        "duplicate OOBE key `{full}` in {locale:?}"
                    );
                    assert!(!value.trim().is_empty(), "empty value for `{full}`");
                }
            }
        }
    }

    #[test]
    fn oobe_bundles_resolve_in_both_locales() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(OOBE_I18N_OWNER), OOBE_BUNDLES);

        assert_eq!(reg.t("oobe.window.title"), "Pawsh Setup");
        assert_eq!(reg.t("oobe.action.launch"), "Launch Pawsh");
        assert_eq!(reg.t("oobe.plugin.ssh.name"), "SSH Client");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "10 / 16 enabled"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("oobe.window.title"), "Pawsh 初始配置");
        assert_eq!(reg.t("oobe.action.launch"), "启动 Pawsh");
        assert_eq!(reg.t("oobe.plugin.ssh.name"), "SSH 客户端");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "已启用 10 / 16"
        );
    }
}
