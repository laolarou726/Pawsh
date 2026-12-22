//! Bilingual (`en` & `zh-CN`) translation catalogs for `pawsh.shortcuts_hud` with strict 1:1 parity.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.shortcuts_hud` (`shortcuts_hud.*`).
    pub catalog ShortcutsHudKey (namespace = "shortcuts_hud") {
        // Settings tab & controls
        SettingsTabLabel => "settings.tab_label" {
            en: "Shortcuts",
            zh_cn: "快捷键",
        },
        SettingsSectionHold => "settings.section.hold" {
            en: "Hold-to-Peek Trigger",
            zh_cn: "长按呼出快捷键速查",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Enable Hold-a-Key Shortcuts HUD",
            zh_cn: "启用长按快捷键提示面板",
        },
        SettingsTriggerTitle => "settings.trigger.title" {
            en: "Hold Trigger Key",
            zh_cn: "长按触发键",
        },
        SettingsDelayTitle => "settings.delay.title" {
            en: "Hold Delay",
            zh_cn: "长按延迟",
        },
        SettingsSectionDisplay => "settings.section.display" {
            en: "Display & Testing",
            zh_cn: "显示与预览",
        },
        SettingsShowUnboundTitle => "settings.show_unbound.title" {
            en: "Include Commands Without Shortcuts",
            zh_cn: "包含未绑定快捷键的命令",
        },
        SettingsPreviewBtn => "settings.preview_btn" {
            en: "Preview Shortcuts HUD",
            zh_cn: "预览快捷键面板",
        },
        SettingsResetDefaults => "settings.reset_defaults" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },

        // Trigger key labels
        TriggerCtrl => "trigger.ctrl" {
            en: "Ctrl",
            zh_cn: "Ctrl",
        },
        TriggerAlt => "trigger.alt" {
            en: "Alt",
            zh_cn: "Alt",
        },
        TriggerCmd => "trigger.cmd" {
            en: "⌘ Cmd",
            zh_cn: "⌘ Cmd",
        },
        TriggerWin => "trigger.win" {
            en: "Win",
            zh_cn: "Win",
        },
        TriggerSuper => "trigger.super" {
            en: "Super",
            zh_cn: "Super",
        },
        TriggerCtrlShift => "trigger.ctrl_shift" {
            en: "Ctrl + Shift",
            zh_cn: "Ctrl + Shift",
        },

        // Overlay HUD chrome
        HudTitle => "hud.title" {
            en: "Keyboard Shortcuts",
            zh_cn: "快捷键速查",
        },
        HudReleaseToDismiss => "hud.release_to_dismiss" {
            en: "Release to dismiss",
            zh_cn: "松开即关闭",
        },
        HudPinnedBadge => "hud.pinned_badge" {
            en: "Pinned",
            zh_cn: "已固定",
        },
        HudPinBtn => "hud.pin_btn" {
            en: "Pin",
            zh_cn: "固定",
        },
        HudPinTooltip => "hud.pin_tooltip" {
            en: "Keep overlay open to search and run shortcuts",
            zh_cn: "保持浮层打开以搜索并点击执行快捷键",
        },
        HudSettingsTooltip => "hud.settings_tooltip" {
            en: "Shortcuts HUD Settings",
            zh_cn: "快捷键面板设置",
        },
        HudCloseTooltip => "hud.close_tooltip" {
            en: "Close Shortcuts HUD",
            zh_cn: "关闭快捷键面板",
        },
        HudSearchPlaceholder => "hud.search_placeholder" {
            en: "Filter shortcuts by name, category, or key…",
            zh_cn: "按名称、分类或按键筛选快捷键…",
        },
        HudClearFilter => "hud.clear_filter" {
            en: "Clear filter",
            zh_cn: "清空筛选",
        },
        HudCountBadge => "hud.count_badge" (fn hud_count_badge(n)) {
            en: "{n, plural, one {# shortcut} other {# shortcuts}}",
            zh_cn: "{n} 项快捷键",
        },
        HudConflictBadge => "hud.conflict_badge" (fn hud_conflict_badge(n)) {
            en: "{n, plural, one {# conflict} other {# conflicts}}",
            zh_cn: "{n} 处冲突",
        },
        HudConflictRowBadge => "hud.conflict_row_badge" {
            en: "Conflict",
            zh_cn: "冲突",
        },
        HudCustomRowBadge => "hud.custom_row_badge" {
            en: "Custom",
            zh_cn: "自定义",
        },
        HudEditKeybindingsBtn => "hud.edit_keybindings_btn" {
            en: "Edit Keybindings",
            zh_cn: "自定义快捷键",
        },
        HudEditKeybindingsTooltip => "hud.edit_keybindings_tooltip" {
            en: "Customize shortcuts and resolve conflicts in Preferences",
            zh_cn: "在偏好设置中自定义快捷键并解决冲突",
        },
        HudUnboundDash => "hud.unbound_dash" {
            en: "No key",
            zh_cn: "无快捷键",
        },
        HudFooterHold => "hud.footer.hold" {
            en: "Click Pin to keep open & search · Esc to close",
            zh_cn: "点击「固定」可搜索并执行 · 按 Esc 关闭",
        },
        HudFooterPinned => "hud.footer.pinned" (fn hud_footer_pinned(trigger)) {
            en: "Click any action to run · Hold {trigger} anytime to peek",
            zh_cn: "点击任意条目直接执行 · 随时长按 {trigger} 快速预览",
        },
        HudEmptyTitle => "hud.empty.title" {
            en: "No matching shortcuts",
            zh_cn: "未找到匹配的快捷键",
        },

        // Categories
        CategoryTabs => "category.tabs" {
            en: "Tabs & Windows",
            zh_cn: "标签页与窗口",
        },
        CategorySplitPanes => "category.split_panes" {
            en: "Split Panes",
            zh_cn: "分屏窗格",
        },
        CategoryTerminalClipboard => "category.terminal_clipboard" {
            en: "Terminal & Clipboard",
            zh_cn: "终端与剪贴板",
        },
        CategorySearchNavigation => "category.search_navigation" {
            en: "Search & Navigation",
            zh_cn: "搜索与导航",
        },
        CategorySshRemote => "category.ssh_remote" {
            en: "SSH & Remote",
            zh_cn: "SSH 与远程",
        },
        CategoryAppearanceTools => "category.appearance_tools" {
            en: "Appearance & Tools",
            zh_cn: "外观与工具",
        },

        // Collapsed / terminal-behavior synthetic entries
        EntryProfiles19Title => "entry.profiles_1_9.title" {
            en: "Open Local Profile 1–9",
            zh_cn: "打开本地终端配置 1–9",
        },
        EntryProfiles19Desc => "entry.profiles_1_9.desc" {
            en: "Launch a detected local terminal profile in a new tab",
            zh_cn: "在新标签页中启动已检测到的第 1–9 个本地终端配置",
        },
        EntrySmartCtrlCTitle => "entry.smart_ctrl_c.title" {
            en: "Smart Copy / Interrupt",
            zh_cn: "智能复制 / 中断",
        },
        EntrySmartCtrlCDesc => "entry.smart_ctrl_c.desc" {
            en: "Copies selection when text is selected, otherwise sends SIGINT to the terminal",
            zh_cn: "存在选区时复制选中文本，无选区时向终端发送 SIGINT 中断信号",
        },
        EntryCtrlVPasteTitle => "entry.ctrl_v_paste.title" {
            en: "Quick Paste",
            zh_cn: "快捷粘贴",
        },
        EntryCtrlVPasteDesc => "entry.ctrl_v_paste.desc" {
            en: "Pastes clipboard text when outside alternate-screen TUI apps",
            zh_cn: "在非全屏 TUI 应用模式下直接粘贴剪贴板文本",
        },
        EntryLegacyCopyTitle => "entry.legacy_copy.title" {
            en: "Copy Selection (Insert)",
            zh_cn: "复制选区（Insert）",
        },
        EntryLegacyCopyDesc => "entry.legacy_copy.desc" {
            en: "Copy selected terminal text using Ctrl+Insert",
            zh_cn: "使用 Ctrl+Insert 复制终端选中文本",
        },
        EntryLegacyPasteTitle => "entry.legacy_paste.title" {
            en: "Paste Clipboard (Insert)",
            zh_cn: "粘贴剪贴板（Insert）",
        },
        EntryLegacyPasteDesc => "entry.legacy_paste.desc" {
            en: "Paste clipboard text using Shift+Insert",
            zh_cn: "使用 Shift+Insert 粘贴剪贴板文本",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.shortcuts_hud` (`cmd.*`).
    pub catalog ShortcutsHudCmdKey (namespace = "cmd") {
        ToggleTitle => "shortcuts_hud.toggle.title" {
            en: "Show Keyboard Shortcuts",
            zh_cn: "显示快捷键速查",
        },
        ToggleDesc => "shortcuts_hud.toggle.desc" {
            en: "Open or close the pinned Keyboard Shortcuts quick reference overlay",
            zh_cn: "打开或关闭固定模式的快捷键速查浮层面板",
        },
        OpenSettingsTitle => "shortcuts_hud.open_settings.title" {
            en: "Open Shortcuts HUD Settings",
            zh_cn: "打开快捷键面板设置",
        },
        OpenSettingsDesc => "shortcuts_hud.open_settings.desc" {
            en: "Configure hold-to-peek trigger key, hold delay, and shortcut display options",
            zh_cn: "配置长按呼出触发键、长按延迟及快捷键显示选项",
        },
    }
}

pub const EN_ENTRIES: &[(&str, &str)] = ShortcutsHudKey::BUNDLE_EN.entries;
pub const ZH_CN_ENTRIES: &[(&str, &str)] = ShortcutsHudKey::BUNDLE_ZH_CN.entries;
pub const CMD_EN_ENTRIES: &[(&str, &str)] = ShortcutsHudCmdKey::BUNDLE_EN.entries;
pub const CMD_ZH_CN_ENTRIES: &[(&str, &str)] = ShortcutsHudCmdKey::BUNDLE_ZH_CN.entries;

pub const BUNDLES: &[TranslationBundle] = &[
    ShortcutsHudKey::BUNDLE_EN,
    ShortcutsHudKey::BUNDLE_ZH_CN,
    ShortcutsHudCmdKey::BUNDLE_EN,
    ShortcutsHudCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale};

    #[test]
    fn en_and_zh_cn_translation_keys_match_strictly() {
        pawsh_core::assert_catalog_valid!(ShortcutsHudKey);
        pawsh_core::assert_catalog_valid!(ShortcutsHudCmdKey);

        assert_eq!(
            ShortcutsHudKey::hud_count_badge(1usize).format_static(Locale::En),
            "1 shortcut"
        );
        assert_eq!(
            ShortcutsHudKey::hud_count_badge(5usize).format_static(Locale::En),
            "5 shortcuts"
        );
        assert_eq!(
            ShortcutsHudKey::hud_count_badge(5usize).format_static(Locale::ZhCn),
            "5 项快捷键"
        );
        assert_eq!(
            ShortcutsHudKey::hud_conflict_badge(1usize).format_static(Locale::En),
            "1 conflict"
        );
        assert_eq!(
            ShortcutsHudKey::hud_conflict_badge(3usize).format_static(Locale::En),
            "3 conflicts"
        );
        assert_eq!(
            ShortcutsHudKey::hud_conflict_badge(3usize).format_static(Locale::ZhCn),
            "3 处冲突"
        );
    }

    #[test]
    fn registry_resolves_namespaced_shortcuts_hud_and_cmd_keys() {
        let reg = I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::from(crate::PLUGIN_ID), BUNDLES);

        reg.set_locale(Locale::En);
        let en = reg.snapshot();
        assert_eq!(en.t("shortcuts_hud.hud.title"), "Keyboard Shortcuts");
        assert_eq!(
            en.t("cmd.shortcuts_hud.toggle.title"),
            "Show Keyboard Shortcuts"
        );

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(zh.t("shortcuts_hud.hud.title"), "快捷键速查");
        assert_eq!(zh.t("cmd.shortcuts_hud.toggle.title"), "显示快捷键速查");
    }
}
