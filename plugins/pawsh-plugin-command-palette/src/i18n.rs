//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.command_palette`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.command_palette` (`palette.*`).
    pub catalog PaletteKey (namespace = "palette") {
        PlaceholderWithProviders => "placeholder.with_providers" {
            en: "Connect, search hosts, or > command…",
            zh_cn: "连接、搜索主机，或 > 命令…",
        },
        PlaceholderCommandsOnly => "placeholder.commands_only" {
            en: "Search commands…",
            zh_cn: "搜索命令…",
        },
        EmptyTitle => "empty.title" {
            en: "No matching results",
            zh_cn: "无匹配结果",
        },
        EmptyWithProviders => "empty.with_providers" {
            en: "Type user@host[:port] to connect.",
            zh_cn: "输入 user@host[:port] 直接连接。",
        },
        SectionDirectConnect => "section.direct_connect" {
            en: "Direct Connect",
            zh_cn: "直连目标",
        },
        SectionQuickConnect => "section.quick_connect" {
            en: "Quick Connect",
            zh_cn: "快速连接",
        },
        SectionSnippets => "section.snippets" {
            en: "Snippets",
            zh_cn: "命令片段",
        },
        SectionCommands => "section.commands" {
            en: "Commands",
            zh_cn: "命令",
        },
        BadgeSnippet => "badge.snippet" {
            en: "Snippet",
            zh_cn: "片段",
        },
        FooterWithProviders => "footer.with_providers" {
            en: "↑↓ Navigate   ↵ Open   ⇧↵ Split   Esc Close",
            zh_cn: "↑↓ 选择   ↵ 打开   ⇧↵ 分屏   Esc 关闭",
        },
        FooterWithProvidersNoSplit => "footer.with_providers_no_split" {
            en: "↑↓ Navigate   ↵ Open   Esc Close",
            zh_cn: "↑↓ 选择   ↵ 打开   Esc 关闭",
        },
        FooterCommandsOnly => "footer.commands_only" {
            en: "↑↓ Navigate   ↵ Run   Esc Close",
            zh_cn: "↑↓ 选择   ↵ 执行   Esc 关闭",
        },
        FooterCommandsPrefix => "footer.commands_prefix" {
            en: "> Commands",
            zh_cn: "> 命令模式",
        },
        LocalTabTitle => "local_tab.title" {
            en: "New Local Tab",
            zh_cn: "新建本地终端标签页",
        },
        LocalTabDesc => "local_tab.desc" {
            en: "Open a new local terminal tab",
            zh_cn: "打开新的本地终端标签页",
        },
        TooltipOpenInSplit => "tooltip.open_in_split" {
            en: "Open in Split Pane",
            zh_cn: "在分屏中打开",
        },
        TooltipClear => "tooltip.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        TooltipPinToTopBar => "tooltip.pin_to_top_bar" {
            en: "Pin to Top Bar",
            zh_cn: "固定到顶栏",
        },
        TooltipUnpinFromTopBar => "tooltip.unpin_from_top_bar" {
            en: "Unpin from Top Bar",
            zh_cn: "取消固定到顶栏",
        },
        TooltipPinnedLimitReached => "tooltip.pinned_limit_reached" {
            en: "Top bar pin limit reached (16)",
            zh_cn: "顶栏固定命令已达上限 (16)",
        },
        TooltipPinnedCommandHint => "tooltip.pinned_command_hint" (fn tooltip_pinned_command_hint(title)) {
            en: "{title} · Right-click to unpin",
            zh_cn: "{title} · 右键取消固定",
        },
        TitlebarSearchLabel => "titlebar.search_label" {
            en: "Command Palette",
            zh_cn: "命令面板",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata and shared command category translations (`cmd.*`).
    ///
    /// Note: `"cmd.category.ssh"` is owned by `pawsh-plugin-ssh` and intentionally omitted here.
    pub catalog PaletteCmdKey (namespace = "cmd") {
        ToggleTitle => "palette.toggle.title" {
            en: "Command Palette & Quick Connect",
            zh_cn: "命令面板与快速连接",
        },
        ToggleDesc => "palette.toggle.desc" {
            en: "Search commands and quick-connect targets",
            zh_cn: "搜索命令与快速连接目标",
        },
        ClearPinnedTitle => "palette.clear_pinned.title" {
            en: "Unpin All Top-Bar Commands",
            zh_cn: "取消固定所有顶栏命令",
        },
        ClearPinnedDesc => "palette.clear_pinned.desc" {
            en: "Remove all pinned command buttons from the top titlebar",
            zh_cn: "移除顶栏中所有已固定的命令按钮",
        },
        CategoryAppearance => "category.appearance" {
            en: "Appearance",
            zh_cn: "外观",
        },
        CategoryLayout => "category.layout" {
            en: "Layout",
            zh_cn: "布局",
        },
        CategoryView => "category.view" {
            en: "View",
            zh_cn: "视图",
        },
        CategoryNavigation => "category.navigation" {
            en: "Navigation",
            zh_cn: "导航",
        },
        CategoryTerminal => "category.terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
        CategorySession => "category.session" {
            en: "Session",
            zh_cn: "会话",
        },
        CategoryUtility => "category.utility" {
            en: "Utility",
            zh_cn: "工具",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = PaletteKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = PaletteKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = PaletteCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = PaletteCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    PaletteKey::BUNDLE_EN,
    PaletteKey::BUNDLE_ZH_CN,
    PaletteCmdKey::BUNDLE_EN,
    PaletteCmdKey::BUNDLE_ZH_CN,
];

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
