//! Bilingual (`en` + `zh-CN`) accessibility role names, labels, modal focus-scope copy,
//! and screen-reader announcements.
//!
//! Backed by a compile-time checked [`A11yKey`] catalog (`a11y.*` namespace) with `O(1)`
//! `const fn` lookup and zero-allocation static [`TranslationBundle`]s ready for registration
//! into [`pawsh_core::I18nRegistry`].

use pawsh_core::{Locale, TranslationBundle, interpolate_template};

pawsh_core::define_catalog! {
    /// Compile-time typed bilingual accessibility message keys (`a11y.*` namespace).
    pub catalog A11yKey (namespace = "a11y") {
        // Role names
        RoleWindow => "role.window" {
            en: "Window",
            zh_cn: "窗口",
        },
        RoleTerminal => "role.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        RoleDocument => "role.document" {
            en: "Document",
            zh_cn: "文档",
        },
        RoleDialog => "role.dialog" {
            en: "Dialog",
            zh_cn: "对话框",
        },
        RoleNavigation => "role.navigation" {
            en: "Navigation",
            zh_cn: "导航",
        },
        RoleToolbar => "role.toolbar" {
            en: "Toolbar",
            zh_cn: "工具栏",
        },
        RoleTabList => "role.tab_list" {
            en: "Tab bar",
            zh_cn: "标签栏",
        },
        RoleTab => "role.tab" {
            en: "Tab",
            zh_cn: "标签页",
        },
        RoleButton => "role.button" {
            en: "Button",
            zh_cn: "按钮",
        },
        RoleTextField => "role.text_field" {
            en: "Text field",
            zh_cn: "文本框",
        },
        RoleCheckbox => "role.checkbox" {
            en: "Checkbox",
            zh_cn: "复选框",
        },
        RoleList => "role.list" {
            en: "List",
            zh_cn: "列表",
        },
        RoleListItem => "role.list_item" {
            en: "List item",
            zh_cn: "列表项",
        },
        RoleStatus => "role.status" {
            en: "Status bar",
            zh_cn: "状态栏",
        },
        RoleAlert => "role.alert" {
            en: "Alert",
            zh_cn: "警告",
        },
        RoleLiveRegion => "role.live_region" {
            en: "Live region",
            zh_cn: "实时区域",
        },
        RoleRegion => "role.region" {
            en: "Region",
            zh_cn: "区域",
        },

        // Terminal cursor & selection summaries
        TerminalDefaultLabel => "terminal.default_label" {
            en: "Terminal viewport",
            zh_cn: "终端视口",
        },
        TerminalCursorPos => "terminal.cursor_pos" (fn terminal_cursor_pos(row, col)) {
            en: "Row {row}, column {col}",
            zh_cn: "第 {row} 行，第 {col} 列",
        },
        TerminalCursorChar => "terminal.cursor_char" (fn terminal_cursor_char(ch)) {
            en: "character \"{ch}\"",
            zh_cn: "字符“{ch}”",
        },
        TerminalCursorBlank => "terminal.cursor_blank" {
            en: "blank",
            zh_cn: "空白",
        },
        TerminalHyperlink => "terminal.hyperlink" (fn terminal_hyperlink(uri)) {
            en: "link {uri}",
            zh_cn: "链接 {uri}",
        },
        TerminalViActive => "terminal.vi_active" {
            en: "Vi mode",
            zh_cn: "Vi 模式",
        },
        TerminalHintsActive => "terminal.hints_active" {
            en: "Hints mode",
            zh_cn: "快速提示模式",
        },
        TerminalSelectionInline => "terminal.selection_inline" (fn terminal_selection_inline(chars, preview)) {
            en: "selected {chars} characters: {preview}",
            zh_cn: "已选中 {chars} 个字符：{preview}",
        },
        TerminalSelectionMultiline => "terminal.selection_multiline" (fn terminal_selection_multiline(chars, lines)) {
            en: "selected {chars} characters across {lines} lines",
            zh_cn: "已跨 {lines} 行选中 {chars} 个字符",
        },

        // Command completion
        AnnounceCommandOk => "announce.command_ok" {
            en: "Command succeeded",
            zh_cn: "命令执行成功",
        },
        AnnounceCommandOkNamed => "announce.command_ok_named" (fn announce_command_ok_named(cmd)) {
            en: "Command \"{cmd}\" succeeded",
            zh_cn: "命令“{cmd}”执行成功",
        },
        AnnounceCommandExit => "announce.command_exit" (fn announce_command_exit(code)) {
            en: "Command exited with code {code}",
            zh_cn: "命令已退出，退出码 {code}",
        },
        AnnounceCommandExitNamed => "announce.command_exit_named" (fn announce_command_exit_named(cmd, code)) {
            en: "Command \"{cmd}\" exited with code {code}",
            zh_cn: "命令“{cmd}”已退出，退出码 {code}",
        },

        // Terminal notifications (OSC 9 / 99 / 777)
        AnnounceNotificationBody => "announce.notification_body" (fn announce_notification_body(body)) {
            en: "Terminal notification: {body}",
            zh_cn: "终端通知：{body}",
        },
        AnnounceNotificationTitled => "announce.notification_titled" (fn announce_notification_titled(title, body)) {
            en: "Terminal notification: {title} — {body}",
            zh_cn: "终端通知：{title} — {body}",
        },

        // Mode transitions
        AnnounceViEntered => "announce.vi_entered" {
            en: "Entered Copy / Vi mode",
            zh_cn: "已进入复制 / Vi 模式",
        },
        AnnounceViExited => "announce.vi_exited" {
            en: "Exited Copy / Vi mode",
            zh_cn: "已退出复制 / Vi 模式",
        },
        AnnounceHintsEntered => "announce.hints_entered" (fn announce_hints_entered(count)) {
            en: "Entered Quick Select Hints mode ({count} hints)",
            zh_cn: "已进入快速选择提示模式（共 {count} 个提示）",
        },
        AnnounceHintsEnteredEmpty => "announce.hints_entered_empty" {
            en: "Entered Quick Select Hints mode",
            zh_cn: "已进入快速选择提示模式",
        },
        AnnounceHintsExited => "announce.hints_exited" {
            en: "Exited Quick Select Hints mode",
            zh_cn: "已退出快速选择提示模式",
        },
        AnnounceAltScreenEntered => "announce.alt_screen_entered" {
            en: "Entered full-screen terminal application",
            zh_cn: "已进入全屏终端应用",
        },
        AnnounceAltScreenExited => "announce.alt_screen_exited" {
            en: "Returned to primary terminal buffer",
            zh_cn: "已返回主终端缓冲区",
        },

        // Confirmations
        AnnouncePasteConfirm => "announce.paste_confirm" (fn announce_paste_confirm(lines, chars)) {
            en: "Multi-line paste confirmation: {lines} lines, {chars} characters",
            zh_cn: "多行粘贴确认：共 {lines} 行，{chars} 个字符",
        },
        AnnounceDangerConfirm => "announce.danger_confirm" (fn announce_danger_confirm(summary)) {
            en: "Danger confirmation required: {summary}",
            zh_cn: "危险操作确认：{summary}",
        },

        // Bounded output deltas
        AnnounceOutputLines => "announce.output_lines" (fn announce_output_lines(lines, preview)) {
            en: "{lines} new lines of output: {preview}",
            zh_cn: "新增 {lines} 行输出：{preview}",
        },

        // Focus / dialog announcements
        AnnounceModalOpened => "announce.modal_opened" (fn announce_modal_opened(title)) {
            en: "Dialog opened: {title}",
            zh_cn: "已打开对话框：{title}",
        },
        AnnounceModalClosed => "announce.modal_closed" {
            en: "Dialog closed",
            zh_cn: "已关闭对话框",
        },

        // Root workbench chrome accessible labels
        ChromeNewTab => "chrome.new_tab" {
            en: "New Local Tab",
            zh_cn: "新建本地标签页",
        },
        ChromeSettings => "chrome.settings" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },

        // Preferences modal accessible scope labels
        ModalSettingsTitle => "modal.settings.title" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        ModalSettingsNav => "modal.settings.nav" {
            en: "Settings navigation",
            zh_cn: "设置分类",
        },
        ModalSettingsContent => "modal.settings.content" {
            en: "Settings panel",
            zh_cn: "设置选项",
        },
        ModalSettingsClose => "modal.settings.close" {
            en: "Close",
            zh_cn: "关闭",
        },

        // Plugin Z5 overlay modal accessible scope labels
        ModalOverlayInput => "modal.overlay.input" {
            en: "Search input",
            zh_cn: "搜索输入",
        },
        ModalOverlayList => "modal.overlay.list" {
            en: "Results list",
            zh_cn: "结果列表",
        },
        ModalOverlayClose => "modal.overlay.close" {
            en: "Close",
            zh_cn: "关闭",
        },

        // Dangerous Command Guard modal accessible scope labels
        ModalGuardInput => "modal.guard.input" {
            en: "Confirmation phrase",
            zh_cn: "确认短语输入",
        },
        ModalGuardClear => "modal.guard.clear" {
            en: "Clear Line & Cancel",
            zh_cn: "清空命令行并取消",
        },
        ModalGuardCancel => "modal.guard.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ModalGuardExecute => "modal.guard.execute" {
            en: "Execute Anyway",
            zh_cn: "仍要执行",
        },

        // Multi-line Paste Confirmation modal accessible scope labels
        ModalPasteTitle => "modal.paste.title" {
            en: "Confirm Multi-Line Paste",
            zh_cn: "确认多行粘贴",
        },
        ModalPasteCancel => "modal.paste.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ModalPasteSingle => "modal.paste.single" {
            en: "Paste Single Line",
            zh_cn: "合并单行粘贴",
        },
        ModalPasteConfirm => "modal.paste.confirm" {
            en: "Paste",
            zh_cn: "直接粘贴",
        },
    }
}

impl A11yKey {
    /// Maps a bare (`"role.button"`) or qualified (`"a11y.role.button"`) key string in `O(1)`
    /// to its typed [`A11yKey`] variant.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        let bare = key.strip_prefix("a11y.").unwrap_or(key);
        match bare {
            "role.window" => Some(Self::RoleWindow),
            "role.terminal" => Some(Self::RoleTerminal),
            "role.document" => Some(Self::RoleDocument),
            "role.dialog" => Some(Self::RoleDialog),
            "role.navigation" => Some(Self::RoleNavigation),
            "role.toolbar" => Some(Self::RoleToolbar),
            "role.tab_list" => Some(Self::RoleTabList),
            "role.tab" => Some(Self::RoleTab),
            "role.button" => Some(Self::RoleButton),
            "role.text_field" => Some(Self::RoleTextField),
            "role.checkbox" => Some(Self::RoleCheckbox),
            "role.list" => Some(Self::RoleList),
            "role.list_item" => Some(Self::RoleListItem),
            "role.status" => Some(Self::RoleStatus),
            "role.alert" => Some(Self::RoleAlert),
            "role.live_region" => Some(Self::RoleLiveRegion),
            "role.region" => Some(Self::RoleRegion),
            "terminal.default_label" => Some(Self::TerminalDefaultLabel),
            "terminal.cursor_pos" => Some(Self::TerminalCursorPos),
            "terminal.cursor_char" => Some(Self::TerminalCursorChar),
            "terminal.cursor_blank" => Some(Self::TerminalCursorBlank),
            "terminal.hyperlink" => Some(Self::TerminalHyperlink),
            "terminal.vi_active" => Some(Self::TerminalViActive),
            "terminal.hints_active" => Some(Self::TerminalHintsActive),
            "terminal.selection_inline" => Some(Self::TerminalSelectionInline),
            "terminal.selection_multiline" => Some(Self::TerminalSelectionMultiline),
            "announce.command_ok" => Some(Self::AnnounceCommandOk),
            "announce.command_ok_named" => Some(Self::AnnounceCommandOkNamed),
            "announce.command_exit" => Some(Self::AnnounceCommandExit),
            "announce.command_exit_named" => Some(Self::AnnounceCommandExitNamed),
            "announce.notification_body" => Some(Self::AnnounceNotificationBody),
            "announce.notification_titled" => Some(Self::AnnounceNotificationTitled),
            "announce.vi_entered" => Some(Self::AnnounceViEntered),
            "announce.vi_exited" => Some(Self::AnnounceViExited),
            "announce.hints_entered" => Some(Self::AnnounceHintsEntered),
            "announce.hints_entered_empty" => Some(Self::AnnounceHintsEnteredEmpty),
            "announce.hints_exited" => Some(Self::AnnounceHintsExited),
            "announce.alt_screen_entered" => Some(Self::AnnounceAltScreenEntered),
            "announce.alt_screen_exited" => Some(Self::AnnounceAltScreenExited),
            "announce.paste_confirm" => Some(Self::AnnouncePasteConfirm),
            "announce.danger_confirm" => Some(Self::AnnounceDangerConfirm),
            "announce.output_lines" => Some(Self::AnnounceOutputLines),
            "announce.modal_opened" => Some(Self::AnnounceModalOpened),
            "announce.modal_closed" => Some(Self::AnnounceModalClosed),
            "chrome.new_tab" => Some(Self::ChromeNewTab),
            "chrome.settings" => Some(Self::ChromeSettings),
            "modal.settings.title" => Some(Self::ModalSettingsTitle),
            "modal.settings.nav" => Some(Self::ModalSettingsNav),
            "modal.settings.content" => Some(Self::ModalSettingsContent),
            "modal.settings.close" => Some(Self::ModalSettingsClose),
            "modal.overlay.input" => Some(Self::ModalOverlayInput),
            "modal.overlay.list" => Some(Self::ModalOverlayList),
            "modal.overlay.close" => Some(Self::ModalOverlayClose),
            "modal.guard.input" => Some(Self::ModalGuardInput),
            "modal.guard.clear" => Some(Self::ModalGuardClear),
            "modal.guard.cancel" => Some(Self::ModalGuardCancel),
            "modal.guard.execute" => Some(Self::ModalGuardExecute),
            "modal.paste.title" => Some(Self::ModalPasteTitle),
            "modal.paste.cancel" => Some(Self::ModalPasteCancel),
            "modal.paste.single" => Some(Self::ModalPasteSingle),
            "modal.paste.confirm" => Some(Self::ModalPasteConfirm),
            _ => None,
        }
    }
}

/// English (`en`) accessibility translation bundle (`a11y.*` namespace).
pub const A11Y_BUNDLE_EN: TranslationBundle = A11yKey::BUNDLE_EN;

/// Simplified Chinese (`zh-CN`) accessibility translation bundle (`a11y.*` namespace).
pub const A11Y_BUNDLE_ZH_CN: TranslationBundle = A11yKey::BUNDLE_ZH_CN;

/// Combined bilingual (`en` + `zh-CN`) accessibility bundles.
pub const A11Y_BUNDLES: &[TranslationBundle] = A11yKey::BUNDLES;

/// Looks up a static accessibility string in `locale` (accepting either `"role.button"` or
/// `"a11y.role.button"`), falling back cleanly to `key` when unrecognized.
#[inline]
#[must_use]
pub fn a11y_text(locale: Locale, key: &str) -> &str {
    A11yKey::from_key(key).map_or(key, |k| k.resolve(locale))
}

/// Resolves and interpolates a bilingual accessibility template with `{name}` arguments.
#[must_use]
pub fn a11y_format(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    let template = a11y_text(locale, key);
    interpolate_template(template, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_bundles_have_complete_key_parity() {
        pawsh_core::assert_catalog_valid!(A11yKey);
        for &variant in A11yKey::ALL {
            assert_eq!(A11yKey::from_key(variant.key()), Some(variant));
            let bare = variant.key().strip_prefix("a11y.").unwrap();
            assert_eq!(A11yKey::from_key(bare), Some(variant));
        }
    }

    #[test]
    fn a11y_format_interpolates_english_and_chinese() {
        assert_eq!(
            a11y_format(Locale::En, "announce.command_exit", &[("code", "127")]),
            "Command exited with code 127"
        );
        assert_eq!(
            a11y_format(
                Locale::ZhCn,
                "a11y.announce.command_exit",
                &[("code", "127")]
            ),
            "命令已退出，退出码 127"
        );
        assert_eq!(
            A11yKey::ModalGuardExecute.resolve(Locale::ZhCn),
            "仍要执行"
        );
        assert_eq!(
            A11yKey::announce_command_exit(127i32).format_static(Locale::ZhCn),
            "命令已退出，退出码 127"
        );
    }
}
