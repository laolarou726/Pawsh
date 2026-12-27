//! Bilingual (`en` & `zh-CN`) translation catalogs for `pawsh.shortcuts_hud` with strict 1:1 parity.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.shortcuts_hud` (`shortcuts_hud.*`).
    pub catalog ShortcutsHudKey (namespace = "shortcuts_hud", catalog = "shortcuts_hud") {
        // Settings tab & controls
        SettingsTabLabel => "settings.tab_label",
        SettingsSectionHold => "settings.section.hold",
        SettingsEnabledTitle => "settings.enabled.title",
        SettingsTriggerTitle => "settings.trigger.title",
        SettingsDelayTitle => "settings.delay.title",
        SettingsSectionDisplay => "settings.section.display",
        SettingsShowUnboundTitle => "settings.show_unbound.title",
        SettingsPreviewBtn => "settings.preview_btn",
        SettingsResetDefaults => "settings.reset_defaults",

        // Trigger key labels
        TriggerCtrl => "trigger.ctrl",
        TriggerAlt => "trigger.alt",
        TriggerCmd => "trigger.cmd",
        TriggerWin => "trigger.win",
        TriggerSuper => "trigger.super",
        TriggerCtrlShift => "trigger.ctrl_shift",

        // Overlay HUD chrome
        HudTitle => "hud.title",
        HudReleaseToDismiss => "hud.release_to_dismiss",
        HudPinnedBadge => "hud.pinned_badge",
        HudPinBtn => "hud.pin_btn",
        HudPinTooltip => "hud.pin_tooltip",
        HudSettingsTooltip => "hud.settings_tooltip",
        HudCloseTooltip => "hud.close_tooltip",
        HudSearchPlaceholder => "hud.search_placeholder",
        HudClearFilter => "hud.clear_filter",
        HudCountBadge => "hud.count_badge" (fn hud_count_badge(n)),
        HudConflictBadge => "hud.conflict_badge" (fn hud_conflict_badge(n)),
        HudConflictRowBadge => "hud.conflict_row_badge",
        HudCustomRowBadge => "hud.custom_row_badge",
        HudEditKeybindingsBtn => "hud.edit_keybindings_btn",
        HudEditKeybindingsTooltip => "hud.edit_keybindings_tooltip",
        HudUnboundDash => "hud.unbound_dash",
        HudFooterHold => "hud.footer.hold",
        HudFooterPinned => "hud.footer.pinned" (fn hud_footer_pinned(trigger)),
        HudEmptyTitle => "hud.empty.title",

        // Categories
        CategoryTabs => "category.tabs",
        CategorySplitPanes => "category.split_panes",
        CategoryTerminalClipboard => "category.terminal_clipboard",
        CategorySearchNavigation => "category.search_navigation",
        CategorySshRemote => "category.ssh_remote",
        CategoryAppearanceTools => "category.appearance_tools",

        // Collapsed / terminal-behavior synthetic entries
        EntryProfiles19Title => "entry.profiles_1_9.title",
        EntryProfiles19Desc => "entry.profiles_1_9.desc",
        EntrySmartCtrlCTitle => "entry.smart_ctrl_c.title",
        EntrySmartCtrlCDesc => "entry.smart_ctrl_c.desc",
        EntryCtrlVPasteTitle => "entry.ctrl_v_paste.title",
        EntryCtrlVPasteDesc => "entry.ctrl_v_paste.desc",
        EntryLegacyCopyTitle => "entry.legacy_copy.title",
        EntryLegacyCopyDesc => "entry.legacy_copy.desc",
        EntryLegacyPasteTitle => "entry.legacy_paste.title",
        EntryLegacyPasteDesc => "entry.legacy_paste.desc",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.shortcuts_hud` (`cmd.*`).
    pub catalog ShortcutsHudCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "shortcuts_hud.toggle.title",
        ToggleDesc => "shortcuts_hud.toggle.desc",
        OpenSettingsTitle => "shortcuts_hud.open_settings.title",
        OpenSettingsDesc => "shortcuts_hud.open_settings.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(ShortcutsHudKey::BUNDLES, ShortcutsHudCmdKey::BUNDLES);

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
