//! Bilingual (`en` & `zh-CN`) translation bundles for `pawsh.shortcuts_hud` with strict 1:1 parity.
//!
//! `I18nRegistry` automatically prefixes each entry key with `"{namespace}.{key}"`, so entries
//! under namespace `"shortcuts_hud"` resolve as `"shortcuts_hud.<key>"` and entries under `"cmd"`
//! resolve as `"cmd.<command_id>.{title,desc}"`.

use pawsh_core::{Locale, TranslationBundle};

pub const EN_ENTRIES: &[(&str, &str)] = &[
    // Settings tab & controls
    ("settings.tab_label", "Shortcuts"),
    ("settings.section.hold", "Hold-to-Peek Trigger"),
    ("settings.enabled.title", "Enable Hold-a-Key Shortcuts HUD"),
    (
        "settings.enabled.subtitle",
        "Hold a modifier key briefly to reveal all active shortcuts for the current workspace.",
    ),
    ("settings.trigger.title", "Hold Trigger Key"),
    (
        "settings.trigger.subtitle",
        "Modifier key (or chord) held alone to summon the quick reference overlay.",
    ),
    ("settings.delay.title", "Hold Delay"),
    (
        "settings.delay.subtitle",
        "Time to keep holding the trigger key before the overlay appears (cancels automatically on any keypress or click).",
    ),
    ("settings.section.display", "Display & Testing"),
    (
        "settings.show_unbound.title",
        "Include Commands Without Shortcuts",
    ),
    (
        "settings.show_unbound.subtitle",
        "Also list active commands that do not currently have a keyboard binding.",
    ),
    ("settings.preview_btn", "Preview Shortcuts HUD"),
    ("settings.reset_defaults", "Reset Defaults"),
    // Trigger key labels
    ("trigger.ctrl", "Ctrl"),
    ("trigger.alt", "Alt"),
    ("trigger.cmd", "⌘ Cmd"),
    ("trigger.win", "Win"),
    ("trigger.super", "Super"),
    ("trigger.ctrl_shift", "Ctrl + Shift"),
    // Overlay HUD chrome
    ("hud.title", "Keyboard Shortcuts"),
    ("hud.release_to_dismiss", "Release to dismiss"),
    ("hud.pinned_badge", "Pinned"),
    ("hud.pin_btn", "Pin"),
    (
        "hud.pin_tooltip",
        "Keep overlay open to search and run shortcuts",
    ),
    ("hud.settings_tooltip", "Shortcuts HUD Settings"),
    ("hud.close_tooltip", "Close Shortcuts HUD"),
    (
        "hud.search_placeholder",
        "Filter shortcuts by name, category, or key…",
    ),
    ("hud.clear_filter", "Clear filter"),
    ("hud.count_badge", "{n} shortcuts"),
    ("hud.conflict_badge", "{n} conflicts"),
    ("hud.conflict_row_badge", "Conflict"),
    ("hud.custom_row_badge", "Custom"),
    ("hud.edit_keybindings_btn", "Edit Keybindings"),
    (
        "hud.edit_keybindings_tooltip",
        "Customize shortcuts and resolve conflicts in Preferences",
    ),
    ("hud.unbound_dash", "No key"),
    (
        "hud.footer.hold",
        "Click Pin to keep open & search · Esc to close",
    ),
    (
        "hud.footer.pinned",
        "Click any action to run · Hold {trigger} anytime to peek",
    ),
    ("hud.empty.title", "No matching shortcuts"),
    (
        "hud.empty.desc",
        "Try another keyword, key name (e.g. Ctrl or Tab), or clear the filter.",
    ),
    // Categories
    ("category.tabs", "Tabs & Windows"),
    ("category.split_panes", "Split Panes"),
    ("category.terminal_clipboard", "Terminal & Clipboard"),
    ("category.search_navigation", "Search & Navigation"),
    ("category.ssh_remote", "SSH & Remote"),
    ("category.appearance_tools", "Appearance & Tools"),
    // Collapsed / terminal-behavior synthetic entries
    ("entry.profiles_1_9.title", "Open Local Profile 1–9"),
    (
        "entry.profiles_1_9.desc",
        "Launch a detected local terminal profile in a new tab",
    ),
    ("entry.smart_ctrl_c.title", "Smart Copy / Interrupt"),
    (
        "entry.smart_ctrl_c.desc",
        "Copies selection when text is selected, otherwise sends SIGINT to the terminal",
    ),
    ("entry.ctrl_v_paste.title", "Quick Paste"),
    (
        "entry.ctrl_v_paste.desc",
        "Pastes clipboard text when outside alternate-screen TUI apps",
    ),
    ("entry.legacy_copy.title", "Copy Selection (Insert)"),
    (
        "entry.legacy_copy.desc",
        "Copy selected terminal text using Ctrl+Insert",
    ),
    ("entry.legacy_paste.title", "Paste Clipboard (Insert)"),
    (
        "entry.legacy_paste.desc",
        "Paste clipboard text using Shift+Insert",
    ),
];

pub const ZH_CN_ENTRIES: &[(&str, &str)] = &[
    // Settings tab & controls
    ("settings.tab_label", "快捷键"),
    ("settings.section.hold", "长按呼出快捷键速查"),
    ("settings.enabled.title", "启用长按快捷键提示面板"),
    (
        "settings.enabled.subtitle",
        "短暂长按修饰键即可浮层预览当前工作区中所有已启用的快捷键。",
    ),
    ("settings.trigger.title", "长按触发键"),
    (
        "settings.trigger.subtitle",
        "单独长按此修饰键（或组合）以呼出快捷键速查浮层。",
    ),
    ("settings.delay.title", "长按延迟"),
    (
        "settings.delay.subtitle",
        "持续按住触发键多久后显示浮层（期间按下任意其他键或点击鼠标会自动取消）。",
    ),
    ("settings.section.display", "显示与预览"),
    ("settings.show_unbound.title", "包含未绑定快捷键的命令"),
    (
        "settings.show_unbound.subtitle",
        "在速查面板中同时列出当前没有键盘快捷键的已启用命令。",
    ),
    ("settings.preview_btn", "预览快捷键面板"),
    ("settings.reset_defaults", "恢复默认"),
    // Trigger key labels
    ("trigger.ctrl", "Ctrl"),
    ("trigger.alt", "Alt"),
    ("trigger.cmd", "⌘ Cmd"),
    ("trigger.win", "Win"),
    ("trigger.super", "Super"),
    ("trigger.ctrl_shift", "Ctrl + Shift"),
    // Overlay HUD chrome
    ("hud.title", "快捷键速查"),
    ("hud.release_to_dismiss", "松开即关闭"),
    ("hud.pinned_badge", "已固定"),
    ("hud.pin_btn", "固定"),
    ("hud.pin_tooltip", "保持浮层打开以搜索并点击执行快捷键"),
    ("hud.settings_tooltip", "快捷键面板设置"),
    ("hud.close_tooltip", "关闭快捷键面板"),
    ("hud.search_placeholder", "按名称、分类或按键筛选快捷键…"),
    ("hud.clear_filter", "清空筛选"),
    ("hud.count_badge", "{n} 项快捷键"),
    ("hud.conflict_badge", "{n} 处冲突"),
    ("hud.conflict_row_badge", "冲突"),
    ("hud.custom_row_badge", "自定义"),
    ("hud.edit_keybindings_btn", "自定义快捷键"),
    (
        "hud.edit_keybindings_tooltip",
        "在偏好设置中自定义快捷键并解决冲突",
    ),
    ("hud.unbound_dash", "无快捷键"),
    ("hud.footer.hold", "点击「固定」可搜索并执行 · 按 Esc 关闭"),
    (
        "hud.footer.pinned",
        "点击任意条目直接执行 · 随时长按 {trigger} 快速预览",
    ),
    ("hud.empty.title", "未找到匹配的快捷键"),
    (
        "hud.empty.desc",
        "请尝试其他关键词、按键名称（如 Ctrl 或 Tab），或清空筛选条件。",
    ),
    // Categories
    ("category.tabs", "标签页与窗口"),
    ("category.split_panes", "分屏窗格"),
    ("category.terminal_clipboard", "终端与剪贴板"),
    ("category.search_navigation", "搜索与导航"),
    ("category.ssh_remote", "SSH 与远程"),
    ("category.appearance_tools", "外观与工具"),
    // Collapsed / terminal-behavior synthetic entries
    ("entry.profiles_1_9.title", "打开本地终端配置 1–9"),
    (
        "entry.profiles_1_9.desc",
        "在新标签页中启动已检测到的第 1–9 个本地终端配置",
    ),
    ("entry.smart_ctrl_c.title", "智能复制 / 中断"),
    (
        "entry.smart_ctrl_c.desc",
        "存在选区时复制选中文本，无选区时向终端发送 SIGINT 中断信号",
    ),
    ("entry.ctrl_v_paste.title", "快捷粘贴"),
    (
        "entry.ctrl_v_paste.desc",
        "在非全屏 TUI 应用模式下直接粘贴剪贴板文本",
    ),
    ("entry.legacy_copy.title", "复制选区（Insert）"),
    (
        "entry.legacy_copy.desc",
        "使用 Ctrl+Insert 复制终端选中文本",
    ),
    ("entry.legacy_paste.title", "粘贴剪贴板（Insert）"),
    (
        "entry.legacy_paste.desc",
        "使用 Shift+Insert 粘贴剪贴板文本",
    ),
];

pub const CMD_EN_ENTRIES: &[(&str, &str)] = &[
    ("shortcuts_hud.toggle.title", "Show Keyboard Shortcuts"),
    (
        "shortcuts_hud.toggle.desc",
        "Open or close the pinned Keyboard Shortcuts quick reference overlay",
    ),
    (
        "shortcuts_hud.open_settings.title",
        "Open Shortcuts HUD Settings",
    ),
    (
        "shortcuts_hud.open_settings.desc",
        "Configure hold-to-peek trigger key, hold delay, and shortcut display options",
    ),
];

pub const CMD_ZH_CN_ENTRIES: &[(&str, &str)] = &[
    ("shortcuts_hud.toggle.title", "显示快捷键速查"),
    (
        "shortcuts_hud.toggle.desc",
        "打开或关闭固定模式的快捷键速查浮层面板",
    ),
    ("shortcuts_hud.open_settings.title", "打开快捷键面板设置"),
    (
        "shortcuts_hud.open_settings.desc",
        "配置长按呼出触发键、长按延迟及快捷键显示选项",
    ),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("shortcuts_hud", Locale::En, EN_ENTRIES),
    TranslationBundle::new("shortcuts_hud", Locale::ZhCn, ZH_CN_ENTRIES),
    TranslationBundle::new("cmd", Locale::En, CMD_EN_ENTRIES),
    TranslationBundle::new("cmd", Locale::ZhCn, CMD_ZH_CN_ENTRIES),
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::I18nRegistry;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_translation_keys_match_strictly() {
        let en_keys: BTreeSet<&str> = EN_ENTRIES.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = ZH_CN_ENTRIES.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), EN_ENTRIES.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), ZH_CN_ENTRIES.len(), "duplicate zh-CN keys");
        assert_eq!(en_keys, zh_keys, "EN and zh-CN shortcuts_hud keys diverged");

        let cmd_en: BTreeSet<&str> = CMD_EN_ENTRIES.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_ZH_CN_ENTRIES.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "EN and zh-CN cmd keys diverged");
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
