//! Bilingual (`en` + `zh-CN`) accessibility role names, labels, modal focus-scope copy,
//! and screen-reader announcements.
//!
//! Backed by a compile-time checked [`A11yKey`] catalog (`a11y.*` namespace) with `O(1)`
//! `const fn` lookup and zero-allocation static [`TranslationBundle`]s ready for registration
//! into [`pawsh_core::I18nRegistry`].

use pawsh_core::{FormatArg, Locale, TranslationBundle, interpolate_template};

pawsh_core::define_catalog! {
    /// Compile-time typed bilingual accessibility message keys (`a11y.*` namespace).
    pub catalog A11yKey (namespace = "a11y", catalog = "a11y") {
        // Role names
        RoleWindow => "role.window",
        RoleTerminal => "role.terminal",
        RoleDocument => "role.document",
        RoleDialog => "role.dialog",
        RoleNavigation => "role.navigation",
        RoleToolbar => "role.toolbar",
        RoleTabList => "role.tab_list",
        RoleTab => "role.tab",
        RoleButton => "role.button",
        RoleTextField => "role.text_field",
        RoleCheckbox => "role.checkbox",
        RoleList => "role.list",
        RoleListItem => "role.list_item",
        RoleStatus => "role.status",
        RoleAlert => "role.alert",
        RoleLiveRegion => "role.live_region",
        RoleRegion => "role.region",

        // Terminal cursor & selection summaries
        TerminalDefaultLabel => "terminal.default_label",
        TerminalCursorPos => "terminal.cursor_pos" (fn terminal_cursor_pos(row, col)),
        TerminalCursorChar => "terminal.cursor_char" (fn terminal_cursor_char(ch)),
        TerminalCursorBlank => "terminal.cursor_blank",
        TerminalHyperlink => "terminal.hyperlink" (fn terminal_hyperlink(uri)),
        TerminalViActive => "terminal.vi_active",
        TerminalHintsActive => "terminal.hints_active",
        TerminalSelectionInline => "terminal.selection_inline" (fn terminal_selection_inline(chars, preview)),
        TerminalSelectionMultiline => "terminal.selection_multiline" (fn terminal_selection_multiline(chars, lines)),

        // Command completion
        AnnounceCommandOk => "announce.command_ok",
        AnnounceCommandOkNamed => "announce.command_ok_named" (fn announce_command_ok_named(cmd)),
        AnnounceCommandExit => "announce.command_exit" (fn announce_command_exit(code)),
        AnnounceCommandExitNamed => "announce.command_exit_named" (fn announce_command_exit_named(cmd, code)),

        // Terminal notifications (OSC 9 / 99 / 777)
        AnnounceNotificationBody => "announce.notification_body" (fn announce_notification_body(body)),
        AnnounceNotificationTitled => "announce.notification_titled" (fn announce_notification_titled(title, body)),

        // Mode transitions
        AnnounceViEntered => "announce.vi_entered",
        AnnounceViExited => "announce.vi_exited",
        AnnounceHintsEntered => "announce.hints_entered" (fn announce_hints_entered(count)),
        AnnounceHintsEnteredEmpty => "announce.hints_entered_empty",
        AnnounceHintsExited => "announce.hints_exited",
        AnnounceAltScreenEntered => "announce.alt_screen_entered",
        AnnounceAltScreenExited => "announce.alt_screen_exited",

        // Confirmations
        AnnouncePasteConfirm => "announce.paste_confirm" (fn announce_paste_confirm(lines, chars)),
        AnnounceDangerConfirm => "announce.danger_confirm" (fn announce_danger_confirm(summary)),

        // Bounded output deltas
        AnnounceOutputLines => "announce.output_lines" (fn announce_output_lines(lines, preview)),

        // Focus / dialog announcements
        AnnounceModalOpened => "announce.modal_opened" (fn announce_modal_opened(title)),
        AnnounceModalClosed => "announce.modal_closed",

        // Root workbench chrome accessible labels
        ChromeNewTab => "chrome.new_tab",
        ChromeSettings => "chrome.settings",

        // Preferences modal accessible scope labels
        ModalSettingsTitle => "modal.settings.title",
        ModalSettingsNav => "modal.settings.nav",
        ModalSettingsContent => "modal.settings.content",
        ModalSettingsClose => "modal.settings.close",

        // Plugin Z5 overlay modal accessible scope labels
        ModalOverlayInput => "modal.overlay.input",
        ModalOverlayList => "modal.overlay.list",
        ModalOverlayClose => "modal.overlay.close",

        // Dangerous Command Guard modal accessible scope labels
        ModalGuardInput => "modal.guard.input",
        ModalGuardClear => "modal.guard.clear",
        ModalGuardCancel => "modal.guard.cancel",
        ModalGuardExecute => "modal.guard.execute",

        // Multi-line Paste Confirmation modal accessible scope labels
        ModalPasteTitle => "modal.paste.title",
        ModalPasteCancel => "modal.paste.cancel",
        ModalPasteSingle => "modal.paste.single",
        ModalPasteConfirm => "modal.paste.confirm",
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

/// Resolves and interpolates a localized accessibility Fluent message with named arguments.
#[must_use]
pub fn a11y_format(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    if let Some(a11y_key) = A11yKey::from_key(key) {
        let format_args: Vec<(&str, FormatArg<'_>)> =
            args.iter().map(|&(k, v)| (k, FormatArg::from(v))).collect();
        return a11y_key.format_args(locale, &format_args);
    }
    interpolate_template(key, args)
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
        assert_eq!(A11yKey::ModalGuardExecute.resolve(Locale::ZhCn), "仍然执行");
        assert_eq!(
            A11yKey::announce_command_exit(127i32).format_static(Locale::ZhCn),
            "命令已退出，退出码 127"
        );
    }
}
