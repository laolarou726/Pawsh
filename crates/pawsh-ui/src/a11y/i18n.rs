//! Bilingual (`en` + `zh-CN`) accessibility role names, labels, and screen-reader announcements.
//!
//! Provides static [`TranslationBundle`]s ready for registration with
//! [`pawsh_core::I18nRegistry`] alongside lock-free direct lookup helpers keyed by
//! [`pawsh_core::Locale`] so accessibility output works identically even before an
//! application-wide i18n registry is initialized.

use pawsh_core::{Locale, TranslationBundle, interpolate_template};

const EN_ENTRIES: &[(&str, &str)] = &[
    // Role names
    ("role.window", "Window"),
    ("role.terminal", "Terminal"),
    ("role.document", "Document"),
    ("role.dialog", "Dialog"),
    ("role.navigation", "Navigation"),
    ("role.toolbar", "Toolbar"),
    ("role.tab_list", "Tab bar"),
    ("role.tab", "Tab"),
    ("role.button", "Button"),
    ("role.text_field", "Text field"),
    ("role.checkbox", "Checkbox"),
    ("role.list", "List"),
    ("role.list_item", "List item"),
    ("role.status", "Status bar"),
    ("role.alert", "Alert"),
    ("role.live_region", "Live region"),
    ("role.region", "Region"),
    // Terminal cursor & selection summaries
    ("terminal.default_label", "Terminal viewport"),
    ("terminal.cursor_pos", "Row {row}, column {col}"),
    ("terminal.cursor_char", "character \"{ch}\""),
    ("terminal.cursor_blank", "blank"),
    ("terminal.hyperlink", "link {uri}"),
    ("terminal.vi_active", "Vi mode"),
    ("terminal.hints_active", "Hints mode"),
    (
        "terminal.selection_inline",
        "selected {chars} characters: {preview}",
    ),
    (
        "terminal.selection_multiline",
        "selected {chars} characters across {lines} lines",
    ),
    // Command completion
    ("announce.command_ok", "Command succeeded"),
    ("announce.command_ok_named", "Command \"{cmd}\" succeeded"),
    ("announce.command_exit", "Command exited with code {code}"),
    (
        "announce.command_exit_named",
        "Command \"{cmd}\" exited with code {code}",
    ),
    // Terminal notifications (OSC 9 / 99 / 777)
    (
        "announce.notification_body",
        "Terminal notification: {body}",
    ),
    (
        "announce.notification_titled",
        "Terminal notification: {title} — {body}",
    ),
    // Mode transitions
    ("announce.vi_entered", "Entered Copy / Vi mode"),
    ("announce.vi_exited", "Exited Copy / Vi mode"),
    (
        "announce.hints_entered",
        "Entered Quick Select Hints mode ({count} hints)",
    ),
    (
        "announce.hints_entered_empty",
        "Entered Quick Select Hints mode",
    ),
    ("announce.hints_exited", "Exited Quick Select Hints mode"),
    (
        "announce.alt_screen_entered",
        "Entered full-screen terminal application",
    ),
    (
        "announce.alt_screen_exited",
        "Returned to primary terminal buffer",
    ),
    // Confirmations
    (
        "announce.paste_confirm",
        "Multi-line paste confirmation: {lines} lines, {chars} characters",
    ),
    (
        "announce.danger_confirm",
        "Danger confirmation required: {summary}",
    ),
    // Bounded output deltas
    (
        "announce.output_lines",
        "{lines} new lines of output: {preview}",
    ),
    // Focus / dialog announcements
    ("announce.modal_opened", "Dialog opened: {title}"),
    ("announce.modal_closed", "Dialog closed"),
];

const ZH_CN_ENTRIES: &[(&str, &str)] = &[
    // Role names
    ("role.window", "窗口"),
    ("role.terminal", "终端"),
    ("role.document", "文档"),
    ("role.dialog", "对话框"),
    ("role.navigation", "导航"),
    ("role.toolbar", "工具栏"),
    ("role.tab_list", "标签栏"),
    ("role.tab", "标签页"),
    ("role.button", "按钮"),
    ("role.text_field", "文本框"),
    ("role.checkbox", "复选框"),
    ("role.list", "列表"),
    ("role.list_item", "列表项"),
    ("role.status", "状态栏"),
    ("role.alert", "警告"),
    ("role.live_region", "实时区域"),
    ("role.region", "区域"),
    // Terminal cursor & selection summaries
    ("terminal.default_label", "终端视口"),
    ("terminal.cursor_pos", "第 {row} 行，第 {col} 列"),
    ("terminal.cursor_char", "字符“{ch}”"),
    ("terminal.cursor_blank", "空白"),
    ("terminal.hyperlink", "链接 {uri}"),
    ("terminal.vi_active", "Vi 模式"),
    ("terminal.hints_active", "快速提示模式"),
    (
        "terminal.selection_inline",
        "已选中 {chars} 个字符：{preview}",
    ),
    (
        "terminal.selection_multiline",
        "已跨 {lines} 行选中 {chars} 个字符",
    ),
    // Command completion
    ("announce.command_ok", "命令执行成功"),
    ("announce.command_ok_named", "命令“{cmd}”执行成功"),
    ("announce.command_exit", "命令已退出，退出码 {code}"),
    (
        "announce.command_exit_named",
        "命令“{cmd}”已退出，退出码 {code}",
    ),
    // Terminal notifications (OSC 9 / 99 / 777)
    ("announce.notification_body", "终端通知：{body}"),
    ("announce.notification_titled", "终端通知：{title} — {body}"),
    // Mode transitions
    ("announce.vi_entered", "已进入复制 / Vi 模式"),
    ("announce.vi_exited", "已退出复制 / Vi 模式"),
    (
        "announce.hints_entered",
        "已进入快速选择提示模式（共 {count} 个提示）",
    ),
    ("announce.hints_entered_empty", "已进入快速选择提示模式"),
    ("announce.hints_exited", "已退出快速选择提示模式"),
    ("announce.alt_screen_entered", "已进入全屏终端应用"),
    ("announce.alt_screen_exited", "已返回主终端缓冲区"),
    // Confirmations
    (
        "announce.paste_confirm",
        "多行粘贴确认：共 {lines} 行，{chars} 个字符",
    ),
    ("announce.danger_confirm", "危险操作确认：{summary}"),
    // Bounded output deltas
    ("announce.output_lines", "新增 {lines} 行输出：{preview}"),
    // Focus / dialog announcements
    ("announce.modal_opened", "已打开对话框：{title}"),
    ("announce.modal_closed", "已关闭对话框"),
];

/// English (`en`) accessibility translation bundle (`a11y.*` namespace).
pub const A11Y_BUNDLE_EN: TranslationBundle =
    TranslationBundle::new("a11y", Locale::En, EN_ENTRIES);

/// Simplified Chinese (`zh-CN`) accessibility translation bundle (`a11y.*` namespace).
pub const A11Y_BUNDLE_ZH_CN: TranslationBundle =
    TranslationBundle::new("a11y", Locale::ZhCn, ZH_CN_ENTRIES);

/// Combined bilingual (`en` + `zh-CN`) accessibility bundles.
pub const A11Y_BUNDLES: &[TranslationBundle] = &[A11Y_BUNDLE_EN, A11Y_BUNDLE_ZH_CN];

/// Looks up a static accessibility string in `locale` (accepting either `"role.button"` or
/// `"a11y.role.button"`), falling back cleanly to English and then to `key`.
#[must_use]
pub fn a11y_text(locale: Locale, key: &str) -> &str {
    let bare = key.strip_prefix("a11y.").unwrap_or(key);
    let primary = match locale {
        Locale::En => EN_ENTRIES,
        Locale::ZhCn => ZH_CN_ENTRIES,
    };
    if let Some(&(_, val)) = primary.iter().find(|&&(k, _)| k == bare) {
        return val;
    }
    if locale != Locale::En
        && let Some(&(_, val)) = EN_ENTRIES.iter().find(|&&(k, _)| k == bare)
    {
        return val;
    }
    key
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
        assert_eq!(EN_ENTRIES.len(), ZH_CN_ENTRIES.len());
        for &(key, en_val) in EN_ENTRIES {
            assert!(!en_val.is_empty(), "empty en value for {key}");
            let zh_val = a11y_text(Locale::ZhCn, key);
            assert_ne!(zh_val, key, "missing zh-CN translation for {key}");
            assert!(!zh_val.is_empty(), "empty zh-CN value for {key}");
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
    }
}
