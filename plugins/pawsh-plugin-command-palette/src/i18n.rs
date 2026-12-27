//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.command_palette`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.command_palette` (`palette.*`).
    pub catalog PaletteKey (namespace = "palette", catalog = "palette") {
        PlaceholderWithProviders => "placeholder.with_providers",
        PlaceholderCommandsOnly => "placeholder.commands_only",
        EmptyTitle => "empty.title",
        EmptyWithProviders => "empty.with_providers",
        SectionDirectConnect => "section.direct_connect",
        SectionQuickConnect => "section.quick_connect",
        SectionSnippets => "section.snippets",
        SectionCommands => "section.commands",
        BadgeSnippet => "badge.snippet",
        FooterWithProviders => "footer.with_providers",
        FooterWithProvidersNoSplit => "footer.with_providers_no_split",
        FooterCommandsOnly => "footer.commands_only",
        FooterCommandsPrefix => "footer.commands_prefix",
        LocalTabTitle => "local_tab.title",
        LocalTabDesc => "local_tab.desc",
        TooltipOpenInSplit => "tooltip.open_in_split",
        TooltipClear => "tooltip.clear",
        TooltipPinToTopBar => "tooltip.pin_to_top_bar",
        TooltipUnpinFromTopBar => "tooltip.unpin_from_top_bar",
        TooltipPinnedLimitReached => "tooltip.pinned_limit_reached",
        TooltipPinnedCommandHint => "tooltip.pinned_command_hint" (fn tooltip_pinned_command_hint(title)),
        TitlebarSearchLabel => "titlebar.search_label",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata and shared command category translations (`cmd.*`).
    ///
    /// Note: `"cmd.category.ssh"` is owned by `pawsh-plugin-ssh` and intentionally omitted here.
    pub catalog PaletteCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "palette.toggle.title",
        ToggleDesc => "palette.toggle.desc",
        ClearPinnedTitle => "palette.clear_pinned.title",
        ClearPinnedDesc => "palette.clear_pinned.desc",
        CategoryAppearance => "category.appearance",
        CategoryLayout => "category.layout",
        CategoryView => "category.view",
        CategoryNavigation => "category.navigation",
        CategoryTerminal => "category.terminal",
        CategorySession => "category.session",
        CategoryUtility => "category.utility",
    }
}

pub const BUNDLE_EN: TranslationBundle = PaletteKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = PaletteKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = PaletteCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = PaletteCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(PaletteKey::BUNDLES, PaletteCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_exclude_duplicate_ssh_category() {
        pawsh_core::assert_catalog_valid!(PaletteKey);
        pawsh_core::assert_catalog_valid!(PaletteCmdKey);

        assert_eq!(
            PaletteKey::LocalTabDesc.resolve(Locale::En),
            "Open a new local terminal tab"
        );
        assert_eq!(
            PaletteKey::LocalTabDesc.resolve(Locale::ZhCn),
            "打开新的本地终端标签页"
        );
        assert!(
            PaletteCmdKey::ALL
                .iter()
                .all(|k| k.key() != "cmd.category.ssh"),
            "cmd.category.ssh is owned by pawsh-plugin-ssh"
        );
    }
}
