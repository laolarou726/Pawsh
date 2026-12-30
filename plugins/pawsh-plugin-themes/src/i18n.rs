//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.themes`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `themes.*` namespace.
    pub catalog ThemesKey (namespace = "themes", catalog = "themes") {
        TabThemes => "tab.themes",
        TabThemesDesc => "tab.themes.desc",
        TabColors => "tab.colors",
        TabColorsDesc => "tab.colors.desc",
        SubGalleryTitle => "sub.gallery.title",
        SubGalleryDesc => "sub.gallery.desc",
        SubManageTitle => "sub.manage.title",
        SubManageDesc => "sub.manage.desc",
        OverviewTotals => "overview.totals" (fn overview_totals(builtin, custom)),
        OverviewFollowSystemOn => "overview.follow_system.on",
        OverviewFollowSystemOff => "overview.follow_system.off",
        OverviewAccentOn => "overview.accent.on",
        OverviewAccentOnHex => "overview.accent.on_hex" (fn overview_accent_on_hex(hex)),
        OverviewAccentOff => "overview.accent.off",
        FilterAll => "filter.all" (fn filter_all(count)),
        FilterDark => "filter.dark",
        FilterLight => "filter.light",
        FilterHighContrast => "filter.high_contrast",
        FilterHighContrastTooltip => "filter.high_contrast_tooltip",
        FilterCustom => "filter.custom",
        AutoHighContrastTitle => "high_contrast.auto_title",
        AutoHighContrastDetectedActive => "high_contrast.detected_active" (fn hc_detected_active(tone)),
        AutoHighContrastDetectedInactive => "high_contrast.detected_inactive",
        AutoHighContrastDarkTheme => "high_contrast.dark_theme",
        AutoHighContrastLightTheme => "high_contrast.light_theme",
        BadgeHighContrast => "badge.high_contrast",
        BadgeActive => "badge.active",
        BadgeInactive => "badge.inactive",
        MetaHcDark => "meta.hc_dark",
        MetaHcLight => "meta.hc_light",
        PopoverAutoHighContrast => "popover.auto_high_contrast",
        FollowSystemSection => "follow_system.section",
        FollowSystemTitle => "follow_system.title",
        FollowSystemLightTheme => "follow_system.light_theme",
        FollowSystemDarkTheme => "follow_system.dark_theme",
        FollowSystemBadge => "follow_system.badge",
        FollowSystemActiveHint => "follow_system.active_hint" (fn follow_system_active_hint(tone)),
        SystemAccentTitle => "system_accent.title",
        SystemAccentDetected => "system_accent.detected",
        SystemAccentUnavailable => "system_accent.unavailable",
        SystemAccentEditingHint => "system_accent.editing_hint",
        ToneLight => "tone.light",
        ToneDark => "tone.dark",
        EmptyCustomTitle => "empty.custom.title",
        EmptyCustomAction => "empty.custom.action",
        SectionActiveTheme => "section.active_theme",
        SectionCommunityImport => "section.community_import",
        ImportFormatLabel => "import.format_label",
        ImportFormatAuto => "import.format.auto",
        ImportFormatIterm2 => "import.format.iterm2",
        ImportFormatAlacritty => "import.format.alacritty",
        ImportFormatKitty => "import.format.kitty",
        ImportFormatBase16 => "import.format.base16",
        ImportFormatWindowsTerminal => "import.format.windows_terminal",
        ImportFormatPawshToml => "import.format.pawsh_toml",
        ImportFormatPawshJson => "import.format.pawsh_json",
        ImportPathPlaceholder => "import.path_placeholder",
        ImportBtnFile => "import.btn_file",
        ImportBtnClipboard => "import.btn_clipboard",
        ImportDetectedSummary => "import.detected_summary" (fn import_detected_summary(format, term, ui)),
        ImportAdjustedSlots => "import.adjusted_slots" (fn import_adjusted_slots(count)),
        ImportWarningLowTerm => "import.warning.low_term" (fn import_warning_low_term(ratio)),
        ImportWarningLowUi => "import.warning.low_ui" (fn import_warning_low_ui(ratio)),
        ImportPathEmpty => "import.path_empty",
        BadgeModified => "badge.modified",
        BadgeCustom => "badge.custom",
        BtnDuplicate => "btn.duplicate",
        BtnDelete => "btn.delete",
        BtnReset => "btn.reset",
        BtnCopyToml => "btn.copy_toml",
        BtnCopyJson => "btn.copy_json",
        BtnPaste => "btn.paste",
        MetaCustom => "meta.custom" (fn meta_custom(pct)),
        MetaLight => "meta.light" (fn meta_light(pct)),
        MetaDark => "meta.dark" (fn meta_dark(pct)),
        PopoverTitle => "popover.title",
        PopoverCustomizeColors => "popover.customize_colors",
        PopoverFollowSystem => "popover.follow_system",
        PopoverSystemAccent => "popover.system_accent",
        PopoverOn => "popover.on",
        PopoverOff => "popover.off",
        StatusbarTooltip => "statusbar.tooltip",
        ColorsPreviewTitle => "colors.preview.title",
        ColorsPreviewSelected => "colors.preview.selected",
        ColorsSectionTerminalCore => "colors.section.terminal_core",
        ColorsSectionUiChrome => "colors.section.ui_chrome",
        ColorsSectionAnsi => "colors.section.ansi",
        ColorsSectionAnsiHint => "colors.section.ansi_hint",
        ColorsEnter => "colors.enter",
        ColorsHex => "colors.hex",
        ColorsInvalidHex => "colors.invalid_hex",
        ColorsPlaceholderHex => "colors.placeholder_hex",
        TooltipRevertColor => "tooltip.revert_color",
        TooltipOriginalColor => "tooltip.original_color" (fn tooltip_original_color(hex)),
        TooltipCurrentColor => "tooltip.current_color" (fn tooltip_current_color(hex)),
        TooltipClose => "tooltip.close",
        TooltipDecrease => "tooltip.decrease",
        TooltipIncrease => "tooltip.increase",
        SlotBg => "slot.bg",
        SlotSurface => "slot.surface",
        SlotElevated => "slot.elevated",
        SlotBorder => "slot.border",
        SlotText => "slot.text",
        SlotTextMuted => "slot.text_muted",
        SlotAccent => "slot.accent",
        SlotSuccess => "slot.success",
        SlotWarning => "slot.warning",
        SlotDanger => "slot.danger",
        SlotTermBg => "slot.term_bg",
        SlotTermFg => "slot.term_fg",
        SlotCursor => "slot.cursor",
        SlotCursorText => "slot.cursor_text",
        SlotSelectionBg => "slot.selection_bg",
        SlotSelectionFg => "slot.selection_fg",
        SlotAnsi0 => "slot.ansi.0",
        SlotAnsi1 => "slot.ansi.1",
        SlotAnsi2 => "slot.ansi.2",
        SlotAnsi3 => "slot.ansi.3",
        SlotAnsi4 => "slot.ansi.4",
        SlotAnsi5 => "slot.ansi.5",
        SlotAnsi6 => "slot.ansi.6",
        SlotAnsi7 => "slot.ansi.7",
        SlotAnsi8 => "slot.ansi.8",
        SlotAnsi9 => "slot.ansi.9",
        SlotAnsi10 => "slot.ansi.10",
        SlotAnsi11 => "slot.ansi.11",
        SlotAnsi12 => "slot.ansi.12",
        SlotAnsi13 => "slot.ansi.13",
        SlotAnsi14 => "slot.ansi.14",
        SlotAnsi15 => "slot.ansi.15",
        ToastImported => "toast.imported" (fn toast_imported(name)),
        ToastImportedWithFormat => "toast.imported_with_format" (fn toast_imported_with_format(name, format)),
        ToastImportFailed => "toast.import_failed" (fn toast_import_failed(err)),
        ToastCreatedCustom => "toast.created_custom" (fn toast_created_custom(name)),
        ToastResetBuiltin => "toast.reset_builtin" (fn toast_reset_builtin(name)),
        ToastDeletedCustom => "toast.deleted_custom",
        ToastCopiedToml => "toast.copied_toml" (fn toast_copied_toml(name)),
        ToastCopiedJson => "toast.copied_json" (fn toast_copied_json(name)),
        ToastExportFailed => "toast.export_failed" (fn toast_export_failed(err)),
        ToastClipboardEmpty => "toast.clipboard_empty",
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.themes` under the `cmd.*` namespace.
    pub catalog ThemesCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleSwitcherTitle => "pawsh.themes.toggle_switcher.title",
        ToggleSwitcherDesc => "pawsh.themes.toggle_switcher.desc",
        NextThemeTitle => "pawsh.themes.next_theme.title",
        NextThemeDesc => "pawsh.themes.next_theme.desc",
        ToggleFollowSystemTitle => "pawsh.themes.toggle_follow_system.title",
        ToggleFollowSystemDesc => "pawsh.themes.toggle_follow_system.desc",
        ToggleSystemAccentTitle => "themes.toggle_system_accent.title",
        ToggleSystemAccentDesc => "themes.toggle_system_accent.desc",
        ToggleAutoHighContrastTitle => "pawsh.themes.toggle_auto_high_contrast.title",
        ToggleAutoHighContrastDesc => "pawsh.themes.toggle_auto_high_contrast.desc",
        OpenSettingsTitle => "pawsh.themes.open_settings.title",
        OpenSettingsDesc => "pawsh.themes.open_settings.desc",
        OpenColorsTitle => "pawsh.themes.open_colors.title",
        OpenColorsDesc => "pawsh.themes.open_colors.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = ThemesKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = ThemesKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = ThemesCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = ThemesCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(ThemesKey::BUNDLES, ThemesCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn themes_catalogs_are_valid_and_pluralize_adjusted_slots() {
        pawsh_core::assert_catalog_valid!(ThemesKey);
        pawsh_core::assert_catalog_valid!(ThemesCmdKey);

        assert_eq!(
            ThemesKey::import_adjusted_slots(1usize).format_static(Locale::En),
            "Adjusted 1 UI slot for contrast"
        );
        assert_eq!(
            ThemesKey::import_adjusted_slots(3usize).format_static(Locale::En),
            "Adjusted 3 UI slots for contrast"
        );
        assert_eq!(
            ThemesKey::import_adjusted_slots(2usize).format_static(Locale::ZhCn),
            "已调整 2 个界面槽位以提高对比度"
        );
    }
}
