//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.themes`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation keys for the `themes.*` namespace.
    pub catalog ThemesKey (namespace = "themes") {
        TabThemes => "tab.themes" {
            en: "Themes",
            zh_cn: "主题",
        },
        TabColors => "tab.colors" {
            en: "Colors",
            zh_cn: "配色",
        },
        FilterAll => "filter.all" (fn filter_all(count)) {
            en: "All ({count})",
            zh_cn: "全部 ({count})",
        },
        FilterDark => "filter.dark" {
            en: "Dark",
            zh_cn: "深色",
        },
        FilterLight => "filter.light" {
            en: "Light",
            zh_cn: "浅色",
        },
        FilterHighContrast => "filter.high_contrast" {
            en: "Contrast",
            zh_cn: "高对比",
        },
        FilterHighContrastTooltip => "filter.high_contrast_tooltip" {
            en: "High Contrast Themes",
            zh_cn: "高对比度主题",
        },
        FilterCustom => "filter.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        AutoHighContrastTitle => "high_contrast.auto_title" {
            en: "Auto-Apply System High Contrast",
            zh_cn: "自动应用系统高对比度主题",
        },
        AutoHighContrastDetectedActive => "high_contrast.detected_active" (fn hc_detected_active(tone)) {
            en: "System High Contrast active ({tone})",
            zh_cn: "检测到系统高对比度（{tone}）",
        },
        AutoHighContrastDetectedInactive => "high_contrast.detected_inactive" {
            en: "System High Contrast inactive",
            zh_cn: "未检测到系统高对比度",
        },
        AutoHighContrastDarkTheme => "high_contrast.dark_theme" {
            en: "High Contrast Dark",
            zh_cn: "深色高对比度主题",
        },
        AutoHighContrastLightTheme => "high_contrast.light_theme" {
            en: "High Contrast Light",
            zh_cn: "浅色高对比度主题",
        },
        BadgeHighContrast => "badge.high_contrast" {
            en: "HC",
            zh_cn: "高对比",
        },
        BadgeActive => "badge.active" {
            en: "Active",
            zh_cn: "已启用",
        },
        BadgeInactive => "badge.inactive" {
            en: "Off",
            zh_cn: "未开启",
        },
        MetaHcDark => "meta.hc_dark" {
            en: "High Contrast · Dark",
            zh_cn: "高对比度 · 深色",
        },
        MetaHcLight => "meta.hc_light" {
            en: "High Contrast · Light",
            zh_cn: "高对比度 · 浅色",
        },
        PopoverAutoHighContrast => "popover.auto_high_contrast" {
            en: "Auto High Contrast",
            zh_cn: "自动高对比度",
        },
        FollowSystemSection => "follow_system.section" {
            en: "SYSTEM APPEARANCE",
            zh_cn: "系统外观",
        },
        FollowSystemTitle => "follow_system.title" {
            en: "Follow System Appearance",
            zh_cn: "跟随系统外观",
        },
        FollowSystemLightTheme => "follow_system.light_theme" {
            en: "Light Theme",
            zh_cn: "浅色主题",
        },
        FollowSystemDarkTheme => "follow_system.dark_theme" {
            en: "Dark Theme",
            zh_cn: "深色主题",
        },
        FollowSystemBadge => "follow_system.badge" {
            en: "Auto",
            zh_cn: "自动",
        },
        FollowSystemActiveHint => "follow_system.active_hint" (fn follow_system_active_hint(tone)) {
            en: "Following system ({tone})",
            zh_cn: "跟随系统（{tone}）",
        },
        SystemAccentTitle => "system_accent.title" {
            en: "Use System Accent Color",
            zh_cn: "跟随系统强调色",
        },
        SystemAccentDetected => "system_accent.detected" {
            en: "Detected OS Accent",
            zh_cn: "当前系统强调色",
        },
        SystemAccentUnavailable => "system_accent.unavailable" {
            en: "Unavailable on this platform",
            zh_cn: "当前平台不支持",
        },
        SystemAccentEditingHint => "system_accent.editing_hint" {
            en: "Editing switches to a custom accent.",
            zh_cn: "编辑将切换为自定义强调色。",
        },
        ToneLight => "tone.light" {
            en: "Light",
            zh_cn: "浅色",
        },
        ToneDark => "tone.dark" {
            en: "Dark",
            zh_cn: "深色",
        },
        EmptyCustomTitle => "empty.custom.title" {
            en: "No custom themes yet",
            zh_cn: "暂无自定义主题",
        },
        EmptyCustomAction => "empty.custom.action" {
            en: "Duplicate Active Theme",
            zh_cn: "复制当前主题",
        },
        SectionActiveTheme => "section.active_theme" {
            en: "ACTIVE THEME",
            zh_cn: "当前主题",
        },
        SectionCommunityImport => "section.community_import" {
            en: "COMMUNITY THEME IMPORT",
            zh_cn: "社区主题导入",
        },
        ImportFormatLabel => "import.format_label" {
            en: "Format",
            zh_cn: "格式",
        },
        ImportFormatAuto => "import.format.auto" {
            en: "Auto",
            zh_cn: "自动识别",
        },
        ImportFormatIterm2 => "import.format.iterm2" {
            en: "iTerm2",
            zh_cn: "iTerm2",
        },
        ImportFormatAlacritty => "import.format.alacritty" {
            en: "Alacritty",
            zh_cn: "Alacritty",
        },
        ImportFormatKitty => "import.format.kitty" {
            en: "Kitty",
            zh_cn: "Kitty",
        },
        ImportFormatBase16 => "import.format.base16" {
            en: "Base16",
            zh_cn: "Base16",
        },
        ImportFormatWindowsTerminal => "import.format.windows_terminal" {
            en: "WinTerm",
            zh_cn: "WinTerminal",
        },
        ImportFormatPawshToml => "import.format.pawsh_toml" {
            en: "Pawsh TOML",
            zh_cn: "Pawsh TOML",
        },
        ImportFormatPawshJson => "import.format.pawsh_json" {
            en: "Pawsh JSON",
            zh_cn: "Pawsh JSON",
        },
        ImportPathPlaceholder => "import.path_placeholder" {
            en: "Path to .itermcolors, .toml, .conf, .yaml, or .json…",
            zh_cn: "输入 .itermcolors / .toml / .conf / .yaml / .json 文件路径…",
        },
        ImportBtnFile => "import.btn_file" {
            en: "Import File",
            zh_cn: "导入文件",
        },
        ImportBtnClipboard => "import.btn_clipboard" {
            en: "Paste Theme",
            zh_cn: "粘贴导入",
        },
        ImportDetectedSummary => "import.detected_summary" (fn import_detected_summary(format, term, ui)) {
            en: "Detected {format} · Terminal {term}:1 · UI {ui}:1",
            zh_cn: "识别为 {format} · 终端对比度 {term}:1 · 界面 {ui}:1",
        },
        ImportAdjustedSlots => "import.adjusted_slots" (fn import_adjusted_slots(count)) {
            en: "{count, plural, one {Adjusted # UI slot for contrast} other {Adjusted # UI slots for contrast}}",
            zh_cn: "已调整 {count} 个界面槽位以提高对比度",
        },
        ImportWarningLowTerm => "import.warning.low_term" (fn import_warning_low_term(ratio)) {
            en: "Low terminal contrast ({ratio}:1)",
            zh_cn: "终端对比度较低（{ratio}:1）",
        },
        ImportWarningLowUi => "import.warning.low_ui" (fn import_warning_low_ui(ratio)) {
            en: "Low UI text contrast ({ratio}:1)",
            zh_cn: "界面文字对比度较低（{ratio}:1）",
        },
        ImportPathEmpty => "import.path_empty" {
            en: "Enter a theme file path first",
            zh_cn: "请先输入主题文件路径",
        },
        BadgeModified => "badge.modified" {
            en: "Modified",
            zh_cn: "已修改",
        },
        BadgeCustom => "badge.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        BtnDuplicate => "btn.duplicate" {
            en: "Duplicate",
            zh_cn: "复制",
        },
        BtnDelete => "btn.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        BtnReset => "btn.reset" {
            en: "Reset",
            zh_cn: "重置",
        },
        BtnCopyToml => "btn.copy_toml" {
            en: "Copy TOML",
            zh_cn: "复制 TOML",
        },
        BtnCopyJson => "btn.copy_json" {
            en: "Copy JSON",
            zh_cn: "复制 JSON",
        },
        BtnPaste => "btn.paste" {
            en: "Paste",
            zh_cn: "粘贴导入",
        },
        MetaCustom => "meta.custom" (fn meta_custom(pct)) {
            en: "Custom · {pct}%",
            zh_cn: "自定义 · {pct}%",
        },
        MetaLight => "meta.light" (fn meta_light(pct)) {
            en: "Light · {pct}%",
            zh_cn: "浅色 · {pct}%",
        },
        MetaDark => "meta.dark" (fn meta_dark(pct)) {
            en: "Dark · {pct}%",
            zh_cn: "深色 · {pct}%",
        },
        PopoverTitle => "popover.title" {
            en: "THEMES",
            zh_cn: "主题切换",
        },
        PopoverCustomizeColors => "popover.customize_colors" {
            en: "Customize Colors…",
            zh_cn: "自定义配色…",
        },
        PopoverFollowSystem => "popover.follow_system" {
            en: "Follow System",
            zh_cn: "跟随系统",
        },
        PopoverSystemAccent => "popover.system_accent" {
            en: "System Accent",
            zh_cn: "系统强调色",
        },
        PopoverOn => "popover.on" {
            en: "On",
            zh_cn: "开",
        },
        PopoverOff => "popover.off" {
            en: "Off",
            zh_cn: "关",
        },
        StatusbarTooltip => "statusbar.tooltip" {
            en: "Switch Theme",
            zh_cn: "切换主题",
        },
        ColorsPreviewTitle => "colors.preview.title" {
            en: "LIVE TERMINAL PREVIEW",
            zh_cn: "终端实时预览",
        },
        ColorsPreviewSelected => "colors.preview.selected" {
            en: "selected",
            zh_cn: "选中文本",
        },
        ColorsSectionTerminalCore => "colors.section.terminal_core" {
            en: "TERMINAL CORE",
            zh_cn: "终端核心",
        },
        ColorsSectionUiChrome => "colors.section.ui_chrome" {
            en: "UI CHROME",
            zh_cn: "界面外观",
        },
        ColorsSectionAnsi => "colors.section.ansi" {
            en: "ANSI PALETTE",
            zh_cn: "ANSI 调色板",
        },
        ColorsSectionAnsiHint => "colors.section.ansi_hint" {
            en: "Normal 0–7 · Bright 8–15",
            zh_cn: "标准 0–7 · 高亮 8–15",
        },
        ColorsEnter => "colors.enter" {
            en: "Enter",
            zh_cn: "回车确认",
        },
        ColorsHex => "colors.hex" {
            en: "HEX",
            zh_cn: "HEX",
        },
        ColorsInvalidHex => "colors.invalid_hex" {
            en: "Invalid",
            zh_cn: "格式无效",
        },
        ColorsPlaceholderHex => "colors.placeholder_hex" {
            en: "#RRGGBB",
            zh_cn: "#RRGGBB",
        },
        TooltipRevertColor => "tooltip.revert_color" {
            en: "Revert to Original",
            zh_cn: "还原为初始颜色",
        },
        TooltipOriginalColor => "tooltip.original_color" (fn tooltip_original_color(hex)) {
            en: "Original {hex} (click to revert)",
            zh_cn: "初始色 {hex}（点击还原）",
        },
        TooltipCurrentColor => "tooltip.current_color" (fn tooltip_current_color(hex)) {
            en: "Current {hex}",
            zh_cn: "当前色 {hex}",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        TooltipDecrease => "tooltip.decrease" {
            en: "Decrease",
            zh_cn: "减少",
        },
        TooltipIncrease => "tooltip.increase" {
            en: "Increase",
            zh_cn: "增加",
        },
        SlotBg => "slot.bg" {
            en: "Window Base",
            zh_cn: "窗口底色",
        },
        SlotSurface => "slot.surface" {
            en: "Chrome Glass",
            zh_cn: "界面玻璃",
        },
        SlotElevated => "slot.elevated" {
            en: "Elevated Surface",
            zh_cn: "浮层表面",
        },
        SlotBorder => "slot.border" {
            en: "Border",
            zh_cn: "边框",
        },
        SlotText => "slot.text" {
            en: "Primary Text",
            zh_cn: "主文字",
        },
        SlotTextMuted => "slot.text_muted" {
            en: "Muted Text",
            zh_cn: "次要文字",
        },
        SlotAccent => "slot.accent" {
            en: "Accent",
            zh_cn: "强调色",
        },
        SlotSuccess => "slot.success" {
            en: "Success",
            zh_cn: "成功",
        },
        SlotWarning => "slot.warning" {
            en: "Warning",
            zh_cn: "警告",
        },
        SlotDanger => "slot.danger" {
            en: "Danger",
            zh_cn: "危险",
        },
        SlotTermBg => "slot.term_bg" {
            en: "Terminal Bg",
            zh_cn: "终端背景",
        },
        SlotTermFg => "slot.term_fg" {
            en: "Terminal Fg",
            zh_cn: "终端前景",
        },
        SlotCursor => "slot.cursor" {
            en: "Cursor",
            zh_cn: "光标",
        },
        SlotCursorText => "slot.cursor_text" {
            en: "Cursor Text",
            zh_cn: "光标文字",
        },
        SlotSelectionBg => "slot.selection_bg" {
            en: "Selection Bg",
            zh_cn: "选区背景",
        },
        SlotSelectionFg => "slot.selection_fg" {
            en: "Selection Fg",
            zh_cn: "选区文字",
        },
        SlotAnsi0 => "slot.ansi.0" {
            en: "ANSI 0 · Black",
            zh_cn: "ANSI 0 · 黑",
        },
        SlotAnsi1 => "slot.ansi.1" {
            en: "ANSI 1 · Red",
            zh_cn: "ANSI 1 · 红",
        },
        SlotAnsi2 => "slot.ansi.2" {
            en: "ANSI 2 · Green",
            zh_cn: "ANSI 2 · 绿",
        },
        SlotAnsi3 => "slot.ansi.3" {
            en: "ANSI 3 · Yellow",
            zh_cn: "ANSI 3 · 黄",
        },
        SlotAnsi4 => "slot.ansi.4" {
            en: "ANSI 4 · Blue",
            zh_cn: "ANSI 4 · 蓝",
        },
        SlotAnsi5 => "slot.ansi.5" {
            en: "ANSI 5 · Magenta",
            zh_cn: "ANSI 5 · 品红",
        },
        SlotAnsi6 => "slot.ansi.6" {
            en: "ANSI 6 · Cyan",
            zh_cn: "ANSI 6 · 青",
        },
        SlotAnsi7 => "slot.ansi.7" {
            en: "ANSI 7 · White",
            zh_cn: "ANSI 7 · 白",
        },
        SlotAnsi8 => "slot.ansi.8" {
            en: "ANSI 8 · Br.Black",
            zh_cn: "ANSI 8 · 亮黑",
        },
        SlotAnsi9 => "slot.ansi.9" {
            en: "ANSI 9 · Br.Red",
            zh_cn: "ANSI 9 · 亮红",
        },
        SlotAnsi10 => "slot.ansi.10" {
            en: "ANSI 10 · Br.Green",
            zh_cn: "ANSI 10 · 亮绿",
        },
        SlotAnsi11 => "slot.ansi.11" {
            en: "ANSI 11 · Br.Yellow",
            zh_cn: "ANSI 11 · 亮黄",
        },
        SlotAnsi12 => "slot.ansi.12" {
            en: "ANSI 12 · Br.Blue",
            zh_cn: "ANSI 12 · 亮蓝",
        },
        SlotAnsi13 => "slot.ansi.13" {
            en: "ANSI 13 · Br.Magenta",
            zh_cn: "ANSI 13 · 亮品红",
        },
        SlotAnsi14 => "slot.ansi.14" {
            en: "ANSI 14 · Br.Cyan",
            zh_cn: "ANSI 14 · 亮青",
        },
        SlotAnsi15 => "slot.ansi.15" {
            en: "ANSI 15 · Br.White",
            zh_cn: "ANSI 15 · 亮白",
        },
        ToastImported => "toast.imported" (fn toast_imported(name)) {
            en: "Imported theme '{name}'",
            zh_cn: "已导入主题“{name}”",
        },
        ToastImportedWithFormat => "toast.imported_with_format" (fn toast_imported_with_format(name, format)) {
            en: "Imported '{name}' ({format})",
            zh_cn: "已导入“{name}”（{format}）",
        },
        ToastImportFailed => "toast.import_failed" (fn toast_import_failed(err)) {
            en: "Import failed: {err}",
            zh_cn: "导入失败：{err}",
        },
        ToastCreatedCustom => "toast.created_custom" (fn toast_created_custom(name)) {
            en: "Created custom theme '{name}'",
            zh_cn: "已创建自定义主题“{name}”",
        },
        ToastResetBuiltin => "toast.reset_builtin" (fn toast_reset_builtin(name)) {
            en: "Reset '{name}' to built-in defaults",
            zh_cn: "已将“{name}”重置为默认配色",
        },
        ToastDeletedCustom => "toast.deleted_custom" {
            en: "Deleted custom theme",
            zh_cn: "已删除自定义主题",
        },
        ToastCopiedToml => "toast.copied_toml" (fn toast_copied_toml(name)) {
            en: "Copied '{name}' TOML",
            zh_cn: "已复制“{name}”的 TOML",
        },
        ToastCopiedJson => "toast.copied_json" (fn toast_copied_json(name)) {
            en: "Copied '{name}' JSON",
            zh_cn: "已复制“{name}”的 JSON",
        },
        ToastExportFailed => "toast.export_failed" (fn toast_export_failed(err)) {
            en: "Export failed: {err}",
            zh_cn: "导出失败：{err}",
        },
        ToastClipboardEmpty => "toast.clipboard_empty" {
            en: "Clipboard is empty",
            zh_cn: "剪贴板为空",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command palette localization keys for `pawsh.themes` under the `cmd.*` namespace.
    pub catalog ThemesCmdKey (namespace = "cmd") {
        ToggleSwitcherTitle => "pawsh.themes.toggle_switcher.title" {
            en: "Toggle Theme Switcher",
            zh_cn: "切换主题弹窗",
        },
        ToggleSwitcherDesc => "pawsh.themes.toggle_switcher.desc" {
            en: "Open the Quick Theme Switcher popover",
            zh_cn: "打开快速主题切换浮窗",
        },
        NextThemeTitle => "pawsh.themes.next_theme.title" {
            en: "Cycle Next Theme",
            zh_cn: "切换到下一个主题",
        },
        NextThemeDesc => "pawsh.themes.next_theme.desc" {
            en: "Switch to the next theme in your catalog",
            zh_cn: "在主题目录中轮换至下一个主题",
        },
        ToggleFollowSystemTitle => "pawsh.themes.toggle_follow_system.title" {
            en: "Toggle Follow System Appearance",
            zh_cn: "切换跟随系统外观",
        },
        ToggleFollowSystemDesc => "pawsh.themes.toggle_follow_system.desc" {
            en: "Automatically switch between Light and Dark themes with the OS",
            zh_cn: "随系统浅色/深色模式自动切换对应主题",
        },
        ToggleSystemAccentTitle => "themes.toggle_system_accent.title" {
            en: "Toggle System Accent Color",
            zh_cn: "切换系统强调色",
        },
        ToggleSystemAccentDesc => "themes.toggle_system_accent.desc" {
            en: "Use the operating system accent color for UI highlights and controls",
            zh_cn: "使用操作系统强调色作为界面高亮与控件配色",
        },
        ToggleAutoHighContrastTitle => "pawsh.themes.toggle_auto_high_contrast.title" {
            en: "Toggle Auto High Contrast Theme",
            zh_cn: "切换自动高对比度主题",
        },
        ToggleAutoHighContrastDesc => "pawsh.themes.toggle_auto_high_contrast.desc" {
            en: "Automatically switch to a high-contrast theme when OS High Contrast is active",
            zh_cn: "当系统开启高对比度模式时自动切换至高对比度主题",
        },
        OpenSettingsTitle => "pawsh.themes.open_settings.title" {
            en: "Open Themes Settings",
            zh_cn: "打开主题设置",
        },
        OpenSettingsDesc => "pawsh.themes.open_settings.desc" {
            en: "Open Themes preferences",
            zh_cn: "打开主题偏好设置",
        },
        OpenColorsTitle => "pawsh.themes.open_colors.title" {
            en: "Customize Theme Colors",
            zh_cn: "自定义主题配色",
        },
        OpenColorsDesc => "pawsh.themes.open_colors.desc" {
            en: "Open the color editor",
            zh_cn: "打开配色编辑器",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = ThemesKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = ThemesKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = ThemesCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = ThemesCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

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
