//! Compile-time checked Core Preferences & Settings translation catalog (`core.*` namespace).
//!
//! Covers all built-in Preferences tabs (`Terminal`, `Keybindings`, `Workspace & Window`,
//! `Plugins`, `About & Updates`) plus settings tooltips and absorbed bilingual controls
//! (OpenType ligatures/features, OSC 52 clipboard read policy, multi-line paste safety,
//! and audio bell settings).

pawsh_core::define_catalog! {
    /// Typed Core Preferences & Settings translation keys under namespace `"core"`.
    pub catalog AppSettingsKey (namespace = "core") {
        // Preferences modal header subtitles
        SubtitleCoreMode => "subtitle.core_mode" (fn subtitle_core_mode(theme)) {
            en: "{theme} · Core Mode",
            zh_cn: "{theme} · 纯核心模式",
        },
        SubtitleOnePlugin => "subtitle.one_plugin" (fn subtitle_one_plugin(theme)) {
            en: "{theme} · 1 plugin active",
            zh_cn: "{theme} · 已启用 1 个插件",
        },
        SubtitleManyPlugins => "subtitle.many_plugins" (fn subtitle_many_plugins(theme, count)) {
            en: "{theme} · {count} plugins active",
            zh_cn: "{theme} · 已启用 {count} 个插件",
        },
        SubtitlePlugins => "subtitle.plugins" (fn subtitle_plugins(theme, count)) {
            en: "{theme} · {count, plural, =0 {Core Mode} one {# plugin active} other {# plugins active}}",
            zh_cn: "{theme} · {count, plural, =0 {纯核心模式} other {已启用 # 个插件}}",
        },

        // Preferences navigation rail groups & built-in tabs
        PrefsGroupGeneral => "prefs.group.general" {
            en: "GENERAL",
            zh_cn: "通用",
        },
        PrefsGroupAppearance => "prefs.group.appearance" {
            en: "APPEARANCE",
            zh_cn: "外观",
        },
        PrefsGroupTools => "prefs.group.tools" {
            en: "TERMINAL & TOOLS",
            zh_cn: "终端增强",
        },
        PrefsGroupRemote => "prefs.group.remote" {
            en: "REMOTE & SECURITY",
            zh_cn: "远程与安全",
        },
        PrefsGroupExtensions => "prefs.group.extensions" {
            en: "EXTENSIONS",
            zh_cn: "扩展插件",
        },
        TabAbout => "tab.about" {
            en: "About",
            zh_cn: "关于",
        },
        TabKeybindings => "tab.keybindings" {
            en: "Keybindings",
            zh_cn: "快捷键",
        },
        TabWorkspace => "tab.workspace" {
            en: "Workspace & Window",
            zh_cn: "工作区与窗口",
        },

        // Generic settings action
        ActionApply => "action.apply" {
            en: "Apply",
            zh_cn: "应用",
        },

        // Language section
        LanguageSection => "language.section" {
            en: "INTERFACE LANGUAGE",
            zh_cn: "界面语言",
        },
        LanguageAutoHint => "language.auto_hint" (fn language_auto_hint(locale)) {
            en: "Auto ({locale})",
            zh_cn: "自动 ({locale})",
        },

        // Default local terminal profile & profile switcher popover
        ProfilesSection => "profiles.section" {
            en: "DEFAULT TERMINAL PROFILE",
            zh_cn: "默认终端配置文件",
        },
        ProfilesPopoverTitle => "profiles.popover_title" {
            en: "TERMINAL PROFILES",
            zh_cn: "终端配置文件",
        },
        ProfilesAutoDefault => "profiles.auto_default" {
            en: "Auto (System Default)",
            zh_cn: "自动（系统默认）",
        },
        ProfilesSourceWt => "profiles.source.wt" (fn profiles_source_wt(count)) {
            en: "Windows Terminal · {count}",
            zh_cn: "Windows Terminal · {count}",
        },
        ProfilesSourceSystem => "profiles.source.system" (fn profiles_source_system(count)) {
            en: "System · {count}",
            zh_cn: "系统检测 · {count}",
        },
        ProfilesRefresh => "profiles.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        ProfilesManage => "profiles.manage" {
            en: "Configure Default Profile…",
            zh_cn: "配置默认配置文件…",
        },
        ProfilesEmpty => "profiles.empty" {
            en: "No local profiles detected",
            zh_cn: "未检测到本地配置文件",
        },
        ProfileAppearanceCustomize => "profiles.appearance.customize" {
            en: "Customize Profile Appearance",
            zh_cn: "自定义配置文件外观",
        },
        ProfileAppearanceTitle => "profiles.appearance.title" (fn profile_appearance_title(name)) {
            en: "Profile Appearance · {name}",
            zh_cn: "配置文件外观 · {name}",
        },
        ProfileAppearanceCustomBadge => "profiles.appearance.custom_badge" {
            en: "Custom",
            zh_cn: "自定义",
        },
        ProfileAppearanceSave => "profiles.appearance.save" {
            en: "Save Appearance",
            zh_cn: "保存外观设置",
        },
        ProfileAppearanceCancel => "profiles.appearance.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ProfileAppearanceBgPickerPrompt => "profiles.appearance.bg_picker_prompt" {
            en: "Choose Terminal Background Image",
            zh_cn: "选择终端背景图片",
        },

        // New local session starting working folder
        WorkingDirSection => "working_dir.section" {
            en: "NEW SESSION WORKING FOLDER",
            zh_cn: "新建会话工作目录",
        },
        WorkingDirModeLabel => "working_dir.mode.label" {
            en: "Starting Folder",
            zh_cn: "起始工作目录",
        },
        WorkingDirModeProfileDefault => "working_dir.mode.profile_default" {
            en: "Default",
            zh_cn: "默认",
        },
        WorkingDirModeReuseCurrent => "working_dir.mode.reuse_current" {
            en: "Current",
            zh_cn: "当前目录",
        },
        WorkingDirModeCustom => "working_dir.mode.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        WorkingDirModeAskEveryTime => "working_dir.mode.ask" {
            en: "Ask",
            zh_cn: "每次询问",
        },
        WorkingDirModeDescProfileDefault => "working_dir.mode.desc.profile_default" {
            en: "Use the selected profile or shell default directory",
            zh_cn: "使用所选配置文件或系统 Shell 的默认目录",
        },
        WorkingDirModeDescReuseCurrent => "working_dir.mode.desc.reuse_current" {
            en: "Reuse the active local terminal tab's current working folder",
            zh_cn: "沿用当前活动本地终端标签页所在的工作目录",
        },
        WorkingDirModeDescCustom => "working_dir.mode.desc.custom" {
            en: "Start new local terminal sessions in the custom folder below",
            zh_cn: "新建本地终端会话时在下方指定的自定义目录中打开",
        },
        WorkingDirModeDescAskEveryTime => "working_dir.mode.desc.ask" {
            en: "Prompt with the folder picker whenever creating a new local session",
            zh_cn: "每次新建本地终端会话时弹出文件夹选择器",
        },
        WorkingDirCustomLabel => "working_dir.custom.label" {
            en: "Custom Working Folder",
            zh_cn: "自定义工作目录",
        },
        WorkingDirCustomPlaceholder => "working_dir.custom.placeholder" {
            en: "Path to starting folder…",
            zh_cn: "输入起始工作目录路径…",
        },
        WorkingDirBrowse => "working_dir.browse" {
            en: "Browse…",
            zh_cn: "浏览…",
        },
        WorkingDirReset => "working_dir.reset" {
            en: "Clear",
            zh_cn: "清除",
        },
        WorkingDirPickerPrompt => "working_dir.picker_prompt" {
            en: "Choose Default Working Folder",
            zh_cn: "选择默认工作目录",
        },
        WorkingDirSaved => "working_dir.saved" {
            en: "Saved custom working folder",
            zh_cn: "已保存自定义工作目录",
        },
        WorkingDirCleared => "working_dir.cleared" {
            en: "Cleared custom working folder",
            zh_cn: "已清除自定义工作目录",
        },
        WorkingDirInvalid => "working_dir.invalid" (fn working_dir_invalid(path)) {
            en: "Folder does not exist: {path}",
            zh_cn: "文件夹不存在：{path}",
        },

        // Automatic shell-integration injection & legacy rc-patch migration
        ShellIntegrationSection => "shell_integration.section" {
            en: "SHELL INTEGRATION",
            zh_cn: "Shell 集成",
        },
        ShellIntegrationModeLabel => "shell_integration.mode.label" {
            en: "Injection Mode",
            zh_cn: "注入模式",
        },
        ShellIntegrationModeAuto => "shell_integration.mode.auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        ShellIntegrationModeManual => "shell_integration.mode.manual" {
            en: "Manual",
            zh_cn: "手动",
        },
        ShellIntegrationModeOff => "shell_integration.mode.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        ShellIntegrationModeDescAuto => "shell_integration.mode.desc.auto" {
            en: "Automatically injects OSC 133, OSC 7, and OSC 1337 hooks for zsh, bash, fish, pwsh, and nu at spawn time without modifying ~/.zshrc or ~/.bashrc. Applies to new tabs.",
            zh_cn: "在启动终端时自动为 zsh、bash、fish、pwsh 与 nu 注入 OSC 133 / OSC 7 / OSC 1337 集成，无需修改 ~/.zshrc 或 ~/.bashrc。新建标签页生效。",
        },
        ShellIntegrationModeDescManual => "shell_integration.mode.desc.manual" {
            en: "Skips automatic injection; use manual rc-file configuration (such as the Command Blocks plugin).",
            zh_cn: "跳过自动注入；改用手动配置文件方式（例如命令块插件中的脚本安装功能）。",
        },
        ShellIntegrationModeDescOff => "shell_integration.mode.desc.off" {
            en: "Disables automatic shell-integration injection for new local terminal tabs.",
            zh_cn: "为新建本地终端标签页禁用自动 Shell 集成注入。",
        },
        ShellIntegrationLegacyLabel => "shell_integration.legacy.label" {
            en: "Legacy RC-File Patches",
            zh_cn: "旧版 RC 配置文件补丁",
        },
        ShellIntegrationLegacySubtitle => "shell_integration.legacy.subtitle" {
            en: "Safely detect and remove old Pawsh OSC 133 blocks from ~/.zshrc, ~/.bashrc, fish, and PowerShell profiles without touching any other settings.",
            zh_cn: "安全检测并原子化清理 ~/.zshrc、~/.bashrc、fish 与 PowerShell 配置中旧版 Pawsh OSC 133 代码块，保留所有其他用户配置。",
        },
        ShellIntegrationScanBtn => "shell_integration.legacy.scan_btn" {
            en: "Scan RC Files",
            zh_cn: "扫描配置文件",
        },
        ShellIntegrationRescanBtn => "shell_integration.legacy.rescan_btn" {
            en: "Rescan",
            zh_cn: "重新扫描",
        },
        ShellIntegrationScanning => "shell_integration.legacy.scanning" {
            en: "Scanning…",
            zh_cn: "正在扫描…",
        },
        ShellIntegrationRemoveBtn => "shell_integration.legacy.remove_btn" {
            en: "Remove Old RC Patches",
            zh_cn: "移除旧版 RC 补丁",
        },
        ShellIntegrationRemoving => "shell_integration.legacy.removing" {
            en: "Removing…",
            zh_cn: "正在移除…",
        },
        ShellIntegrationLegacyNoneFound => "shell_integration.legacy.none_found" {
            en: "No old Pawsh rc-file patches found. Your shell profiles are already clean.",
            zh_cn: "未检测到旧版 Pawsh 配置文件补丁，你的 Shell 配置已经很干净。",
        },
        ShellIntegrationLegacyFoundSummary => "shell_integration.legacy.found_summary" (fn shell_integration_legacy_found_summary(count)) {
            en: "{count, plural, one {Found # rc file with an old Pawsh patch ready for safe removal.} other {Found # rc files with old Pawsh patches ready for safe removal.}}",
            zh_cn: "检测到 {count} 个包含旧版 Pawsh 补丁的配置文件，可安全移除。",
        },
        ShellIntegrationLegacyMalformedBadge => "shell_integration.legacy.malformed_badge" {
            en: "Unclosed marker (skipped)",
            zh_cn: "标记未闭合（已跳过）",
        },
        ShellIntegrationLegacyLinesBadge => "shell_integration.legacy.lines_badge" (fn shell_integration_legacy_lines_badge(lines)) {
            en: "{lines, plural, one {# line} other {# lines}}",
            zh_cn: "{lines} 行",
        },
        ShellIntegrationLegacyRemoved => "shell_integration.legacy.removed" (fn shell_integration_legacy_removed(files)) {
            en: "Cleanly removed old Pawsh patches from {files}. All other settings were preserved.",
            zh_cn: "已安全移除 {files} 中的旧版 Pawsh 补丁，其余配置均原样保留。",
        },
        ShellIntegrationLegacyError => "shell_integration.legacy.error" (fn shell_integration_legacy_error(path, error)) {
            en: "Could not update {path}: {error}",
            zh_cn: "无法更新 {path}：{error}",
        },

        // Font fallback chain, typography & OpenType ligatures/features
        FontSection => "font.section" {
            en: "FONTS",
            zh_cn: "字体",
        },
        FontInputPlaceholder => "font.input_placeholder" {
            en: "Add custom font family…",
            zh_cn: "添加自定义字体名称…",
        },
        FontAdd => "font.add" {
            en: "Add",
            zh_cn: "添加",
        },
        FontGroupIcon => "font.group.icon" {
            en: "Icon Font",
            zh_cn: "图标字体",
        },
        FontGroupMono => "font.group.mono" {
            en: "Monospace",
            zh_cn: "等宽字体",
        },
        FontGroupCjk => "font.group.cjk" {
            en: "Chinese / CJK",
            zh_cn: "中文 / CJK 字体",
        },
        FontSpecimenTitle => "font.specimen.title" {
            en: "PREVIEW",
            zh_cn: "预览",
        },
        FontRolePrimary => "font.role.primary" {
            en: "Primary",
            zh_cn: "主字体",
        },
        FontRoleIcon => "font.role.icon" {
            en: "Icon",
            zh_cn: "图标",
        },
        FontRoleCjk => "font.role.cjk" {
            en: "CJK",
            zh_cn: "中文",
        },
        FontRoleEmoji => "font.role.emoji" {
            en: "Emoji",
            zh_cn: "表情",
        },
        FontRoleFallback => "font.role.fallback" {
            en: "Fallback",
            zh_cn: "回退",
        },
        FontSizeSection => "font.size_section" {
            en: "Font Size",
            zh_cn: "字体大小",
        },
        FontLineHeightSection => "font.line_height_section" {
            en: "Line Height",
            zh_cn: "行高",
        },
        FontLigatures => "font.ligatures" {
            en: "Font Ligatures",
            zh_cn: "字体连字",
        },
        FontOpenTypeFeatures => "font.opentype_features" {
            en: "OpenType Features",
            zh_cn: "OpenType 特性",
        },
        FontFeatureCalt => "font.feature.calt" {
            en: "Contextual Alternates",
            zh_cn: "上下文替代",
        },
        FontFeatureLiga => "font.feature.liga" {
            en: "Standard Ligatures",
            zh_cn: "标准连字",
        },
        FontFeatureSs01 => "font.feature.ss01" {
            en: "Stylistic Set 01",
            zh_cn: "样式集 01",
        },
        FontFeatureSs02 => "font.feature.ss02" {
            en: "Stylistic Set 02",
            zh_cn: "样式集 02",
        },
        FontFeatureZero => "font.feature.zero" {
            en: "Slashed Zero",
            zh_cn: "斜杠零 0",
        },
        FontFeatureCv01 => "font.feature.cv01" {
            en: "Character Variant 01",
            zh_cn: "字形变体 01",
        },
        FontFeatureDlig => "font.feature.dlig" {
            en: "Discretionary Ligatures",
            zh_cn: "可选连字",
        },

        // Cursor style & blink
        CursorSection => "cursor.section" {
            en: "CURSOR",
            zh_cn: "光标",
        },
        CursorStyleSection => "cursor.style_section" {
            en: "Cursor Shape",
            zh_cn: "光标形状",
        },
        CursorShapeBlock => "cursor.shape.block" {
            en: "Block",
            zh_cn: "方块",
        },
        CursorShapeBeam => "cursor.shape.beam" {
            en: "Beam",
            zh_cn: "竖线",
        },
        CursorShapeUnderline => "cursor.shape.underline" {
            en: "Underline",
            zh_cn: "下划线",
        },
        CursorBlinkSection => "cursor.blink_section" {
            en: "Blink Style",
            zh_cn: "闪烁方式",
        },
        CursorBlinkRateSection => "cursor.blink_rate_section" {
            en: "Blink Rate",
            zh_cn: "闪烁频率",
        },

        // Terminal behavior toggles
        ToggleBoldAsBright => "toggle.bold_as_bright" {
            en: "Bold as Bright",
            zh_cn: "粗体高亮",
        },
        ToggleCopyOnSelect => "toggle.copy_on_select" {
            en: "Copy on Select",
            zh_cn: "选中即复制",
        },
        ToggleSmartCtrlC => "toggle.smart_ctrl_c" {
            en: "Smart Ctrl+C",
            zh_cn: "智能 Ctrl+C",
        },
        ToggleSmartCtrlCDesc => "toggle.smart_ctrl_c_desc" {
            en: "Copy when selected, otherwise send SIGINT",
            zh_cn: "有选区时复制，否则发送 SIGINT",
        },
        ToggleCtrlVPaste => "toggle.ctrl_v_paste" {
            en: "Paste with Ctrl+V",
            zh_cn: "Ctrl+V 粘贴",
        },
        ToggleOsc52Clipboard => "toggle.osc52_clipboard" {
            en: "Allow OSC 52 Clipboard Write",
            zh_cn: "允许 OSC 52 写入剪贴板",
        },
        ToggleShowRunningCommandInTitle => "toggle.show_running_command_in_title" {
            en: "Show Running Command in Title",
            zh_cn: "在会话标题中显示当前运行命令",
        },

        // Keyboard / macOS Option-as-Alt
        KeyboardSection => "keyboard.section" {
            en: "KEYBOARD",
            zh_cn: "键盘",
        },
        KeyboardOptionAsAltLabel => "keyboard.option_as_alt.label" {
            en: "Use Option as Meta/Alt",
            zh_cn: "将 Option 键作为 Meta/Alt",
        },
        KeyboardOptionAsAltOff => "keyboard.option_as_alt.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        KeyboardOptionAsAltLeft => "keyboard.option_as_alt.left" {
            en: "Left",
            zh_cn: "左 Option",
        },
        KeyboardOptionAsAltRight => "keyboard.option_as_alt.right" {
            en: "Right",
            zh_cn: "右 Option",
        },
        KeyboardOptionAsAltBoth => "keyboard.option_as_alt.both" {
            en: "Both",
            zh_cn: "两侧",
        },
        KeyboardOptionAsAltDescNone => "keyboard.option_as_alt.desc.none" {
            en: "Compose macOS layout characters (@, €, [, ], \\, |, ~) and dead-key accents",
            zh_cn: "保留 macOS 键盘字符组合（@、€、[、]、\\、|、~）及死键重音输入",
        },
        KeyboardOptionAsAltDescLeft => "keyboard.option_as_alt.desc.left" {
            en: "Left Option sends Meta/Alt escape sequences; Right Option composes layout characters (requires hardware Option flags)",
            zh_cn: "左侧 Option 发送 Meta/Alt 转义序列；右侧 Option 保留字符组合（依赖硬件修饰键标志）",
        },
        KeyboardOptionAsAltDescRight => "keyboard.option_as_alt.desc.right" {
            en: "Right Option sends Meta/Alt escape sequences; Left Option composes layout characters (requires hardware Option flags)",
            zh_cn: "右侧 Option 发送 Meta/Alt 转义序列；左侧 Option 保留字符组合（依赖硬件修饰键标志）",
        },
        KeyboardOptionAsAltDescBoth => "keyboard.option_as_alt.desc.both" {
            en: "Both Option keys send Meta/Alt escape sequences (ESC + key or Kitty CSI u Alt modifier)",
            zh_cn: "两侧 Option 均发送 Meta/Alt 转义序列（ESC + 按键或 Kitty CSI u Alt 修饰符）",
        },

        // Clipboard & mouse + OSC 52 read policy
        ClipboardSection => "clipboard.section" {
            en: "CLIPBOARD & MOUSE",
            zh_cn: "剪贴板与鼠标",
        },
        ClipboardRightClickLabel => "clipboard.right_click_label" {
            en: "Right-Click Behavior",
            zh_cn: "右键点击行为",
        },
        ClipboardRightClickContextMenu => "clipboard.right_click.context_menu" {
            en: "Context Menu",
            zh_cn: "右键菜单",
        },
        ClipboardRightClickQuickCopyPaste => "clipboard.right_click.quick_copy_paste" {
            en: "Quick Copy / Paste",
            zh_cn: "快捷复制 / 粘贴",
        },
        ClipboardRightClickPaste => "clipboard.right_click.paste" {
            en: "Paste",
            zh_cn: "直接粘贴",
        },
        ClipboardMiddleClickLabel => "clipboard.middle_click_label" {
            en: "Middle-Click Behavior",
            zh_cn: "中键点击行为",
        },
        ClipboardMiddleClickOff => "clipboard.middle_click.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        ClipboardMiddleClickPaste => "clipboard.middle_click.paste" {
            en: "Paste",
            zh_cn: "直接粘贴",
        },
        ClipboardMiddleClickContextMenu => "clipboard.middle_click.context_menu" {
            en: "Context Menu",
            zh_cn: "右键菜单",
        },
        ClipboardClickMoveCursorLabel => "clipboard.click_move_cursor_label" {
            en: "Click to Move Cursor",
            zh_cn: "鼠标点击移动光标",
        },
        ClipboardClickMoveCursorOff => "clipboard.click_move_cursor.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        ClipboardClickMoveCursorAlt => "clipboard.click_move_cursor.alt_click" {
            en: "Alt+Click",
            zh_cn: "Alt+点击",
        },
        ClipboardClickMoveCursorOption => "clipboard.click_move_cursor.option_click" {
            en: "Option+Click",
            zh_cn: "Option+点击",
        },
        ClipboardClickMoveCursorClick => "clipboard.click_move_cursor.click" {
            en: "Click",
            zh_cn: "左键点击",
        },
        ClipboardReadPolicyLabel => "clipboard.read_policy.label" {
            en: "Clipboard Read Policy",
            zh_cn: "剪贴板读取策略",
        },
        ClipboardReadPolicyDisabled => "clipboard.read_policy.disabled" {
            en: "Disabled",
            zh_cn: "禁用",
        },
        ClipboardReadPolicyPrompt => "clipboard.read_policy.prompt" {
            en: "Prompt",
            zh_cn: "每次询问",
        },
        ClipboardReadPolicyAllow => "clipboard.read_policy.allow" {
            en: "Allow",
            zh_cn: "允许",
        },

        // Multi-line paste safety settings
        PasteSafetySection => "paste_safety.section" {
            en: "MULTI-LINE PASTE",
            zh_cn: "多行粘贴",
        },
        PasteSafetyConfirmMultiline => "paste_safety.confirm_multiline" {
            en: "Confirm Multi-Line Paste",
            zh_cn: "多行粘贴前弹窗确认",
        },
        PasteSafetyThresholdLabel => "paste_safety.threshold_label" {
            en: "Line Threshold",
            zh_cn: "触发行数阈值",
        },
        PasteSafetyLines => "paste_safety.lines" (fn paste_safety_lines(count)) {
            en: "{count, plural, one {# line} other {# lines}}",
            zh_cn: "{count} 行",
        },
        PasteSafetySkipBracketed => "paste_safety.skip_bracketed" {
            en: "Skip in Bracketed Paste Mode",
            zh_cn: "括号粘贴模式跳过确认",
        },
        PasteSafetyAlwaysProtected => "paste_safety.always_protected" {
            en: "Always Confirm in Protected Environments",
            zh_cn: "受保护环境中始终确认",
        },

        // Bell settings (visual + audio)
        AudioBellSection => "audio_bell.section" {
            en: "BELL",
            zh_cn: "终端响铃",
        },
        VisualBellTitle => "bell.visual_bell.title" {
            en: "Visual Bell",
            zh_cn: "视觉响铃",
        },
        VisualBellSubtitle => "bell.visual_bell.subtitle" {
            en: "Briefly highlight the terminal pane border when a bell (BEL) is received",
            zh_cn: "收到终端响铃 (BEL) 时在对应窗格边缘短暂高亮提示",
        },
        AudioBellModeLabel => "audio_bell.mode_label" {
            en: "Sound",
            zh_cn: "提示音",
        },
        AudioBellModeOff => "audio_bell.mode.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        AudioBellModeSystem => "audio_bell.mode.system" {
            en: "System",
            zh_cn: "系统提示音",
        },
        AudioBellModeCustom => "audio_bell.mode.custom" {
            en: "Custom",
            zh_cn: "自定义音频",
        },
        AudioBellCustomFile => "audio_bell.custom_file" {
            en: "Custom Sound File",
            zh_cn: "自定义音频文件",
        },
        AudioBellPathPlaceholder => "audio_bell.path_placeholder" {
            en: "/path/to/bell.wav",
            zh_cn: "/path/to/bell.wav",
        },

        // Window settings
        WindowSection => "window.section" {
            en: "WINDOW & SESSION TITLE",
            zh_cn: "窗口与会话标题",
        },
        WindowCloseBehaviorLabel => "window.close_behavior_label" {
            en: "On Close with Active Sessions",
            zh_cn: "存在活动会话时关闭窗口",
        },
        WindowCloseBehaviorConfirm => "window.close_behavior.confirm" {
            en: "Ask for Confirmation",
            zh_cn: "询问确认",
        },
        WindowCloseBehaviorExitNow => "window.close_behavior.exit_now" {
            en: "Exit Immediately",
            zh_cn: "直接退出",
        },

        // Scrollback
        ScrollbackSection => "scrollback.section" {
            en: "SCROLLBACK HISTORY",
            zh_cn: "回滚历史行数",
        },
        ScrollbackLines => "scrollback.lines" (fn scrollback_lines(count)) {
            en: "{count, plural, one {# line} other {# lines}}",
            zh_cn: "{count} 行",
        },

        // Application logging
        LoggingSection => "logging.section" {
            en: "APPLICATION LOGGING",
            zh_cn: "应用日志",
        },
        LoggingEnabled => "logging.enabled" {
            en: "File Logging",
            zh_cn: "写入日志文件",
        },
        LoggingLevelError => "logging.level.error" {
            en: "Error",
            zh_cn: "错误",
        },
        LoggingLevelWarn => "logging.level.warn" {
            en: "Warn",
            zh_cn: "警告",
        },
        LoggingLevelInfo => "logging.level.info" {
            en: "Info",
            zh_cn: "信息",
        },
        LoggingLevelDebug => "logging.level.debug" {
            en: "Debug",
            zh_cn: "调试",
        },
        LoggingLevelTrace => "logging.level.trace" {
            en: "Trace",
            zh_cn: "追踪",
        },
        LoggingDirLabel => "logging.dir_label" {
            en: "Log directory",
            zh_cn: "日志目录",
        },
        LoggingDirPlaceholder => "logging.dir_placeholder" {
            en: "Default log directory",
            zh_cn: "默认日志目录",
        },
        LoggingDirBrowse => "logging.dir_browse" {
            en: "Browse…",
            zh_cn: "浏览…",
        },
        LoggingDirPickerPrompt => "logging.dir_picker_prompt" {
            en: "Select Log Directory",
            zh_cn: "选择日志目录",
        },
        LoggingDirReset => "logging.dir_reset" {
            en: "Reset to Default",
            zh_cn: "恢复默认",
        },
        LoggingDirSwitchedLive => "logging.dir_switched_live" {
            en: "Log directory updated live (no restart required).",
            zh_cn: "日志目录已实时切换（无需重启）。",
        },
        LoggingDirResetLive => "logging.dir_reset_live" {
            en: "Reset to default log directory (active now).",
            zh_cn: "已恢复默认日志目录（实时生效）。",
        },
        LoggingDirInvalid => "logging.dir_invalid" (fn logging_dir_invalid(error)) {
            en: "Cannot use this log directory ({error}). Keeping current directory.",
            zh_cn: "无法使用该日志目录（{error}），将继续使用当前目录。",
        },
        LoggingDirFallbackWarning => "logging.dir_fallback_warning" (fn logging_dir_fallback_warning(path, error)) {
            en: "Configured log directory \"{path}\" is unavailable ({error}); using default directory.",
            zh_cn: "配置的日志目录“{path}”不可用（{error}），已回退到默认目录。",
        },

        // Setup wizard (OOBE launcher)
        OobeSection => "oobe.section" {
            en: "SETUP WIZARD",
            zh_cn: "初始设置向导",
        },
        OobeRunBtn => "oobe.run_btn" {
            en: "Run Setup Wizard",
            zh_cn: "重新运行初始向导",
        },

        // About & Updates tab and notifications
        AboutTagline => "about.tagline" {
            en: "Terminal emulator and SSH client",
            zh_cn: "终端模拟器与 SSH 客户端",
        },
        AboutInfoSection => "about.info_section" {
            en: "BUILD & ENVIRONMENT",
            zh_cn: "构建与环境信息",
        },
        AboutWhatsNewSection => "about.whats_new_section" {
            en: "WHAT'S NEW",
            zh_cn: "版本更新日志",
        },
        AboutFullChangelog => "about.full_changelog" {
            en: "Full Changelog",
            zh_cn: "完整更新日志",
        },
        AboutReleaseNotesEmpty => "about.release_notes_empty" {
            en: "No release notes embedded for this build.",
            zh_cn: "当前构建未内置更新日志。",
        },
        AboutCopyInfo => "about.copy_info" {
            en: "Copy Info",
            zh_cn: "复制信息",
        },
        AboutVersion => "about.version" {
            en: "Version",
            zh_cn: "版本",
        },
        AboutTarget => "about.target" {
            en: "Target",
            zh_cn: "目标平台",
        },
        AboutDistribution => "about.distribution" {
            en: "Distribution",
            zh_cn: "分发格式",
        },
        AboutPlugins => "about.plugins" {
            en: "Plugins",
            zh_cn: "插件",
        },
        AboutPluginsActive => "about.plugins_active" (fn about_plugins_active(active, total)) {
            en: "{active} / {total} active",
            zh_cn: "已启用 {active} / {total}",
        },
        AboutPluginsPureCore => "about.plugins_pure_core" {
            en: "Core Only",
            zh_cn: "仅核心",
        },
        AboutLicense => "about.license" {
            en: "License",
            zh_cn: "开源协议",
        },
        AboutLicenseValue => "about.license_value" {
            en: "MIT License",
            zh_cn: "MIT 许可证",
        },
        AboutLinkWebsite => "about.link.website" {
            en: "Website",
            zh_cn: "官方网站",
        },
        AboutLinkGithub => "about.link.github" {
            en: "GitHub",
            zh_cn: "GitHub",
        },
        AboutLinkReleases => "about.link.releases" {
            en: "Releases",
            zh_cn: "版本发布",
        },
        AboutLinkIssues => "about.link.issues" {
            en: "Report Issue",
            zh_cn: "问题反馈",
        },
        UpdatesBadgeAvailable => "updates.badge_available" (fn updates_badge_available(version)) {
            en: "v{version} available",
            zh_cn: "v{version} 可用",
        },
        UpdatesBadgeReady => "updates.badge_ready" {
            en: "Ready to install",
            zh_cn: "可立即安装",
        },
        UpdatesBadgeInstalling => "updates.badge_installing" {
            en: "Installing…",
            zh_cn: "正在安装…",
        },
        UpdatesIdleDesc => "updates.idle_desc" {
            en: "Check GitHub Releases for updates",
            zh_cn: "从 GitHub Releases 检查更新",
        },
        UpdatesChecking => "updates.checking" {
            en: "Checking GitHub Releases…",
            zh_cn: "正在检查 GitHub Releases…",
        },
        UpdatesUpToDate => "updates.up_to_date" {
            en: "You're up to date",
            zh_cn: "当前已是最新版本",
        },
        UpdatesLastChecked => "updates.last_checked" (fn updates_last_checked(time)) {
            en: "Last checked: {time}",
            zh_cn: "上次检查：{time}",
        },
        UpdatesCheckNow => "updates.check_now" {
            en: "Check for Updates",
            zh_cn: "立即检查",
        },
        UpdatesAvailableTitle => "updates.available_title" (fn updates_available_title(current, latest)) {
            en: "Update available: v{current} → v{latest}",
            zh_cn: "发现新版本：v{current} → v{latest}",
        },
        UpdatesPrereleaseBadge => "updates.prerelease_badge" {
            en: "BETA",
            zh_cn: "测试版",
        },
        UpdatesShaPresent => "updates.sha_present" {
            en: "SHA-256 verified manifest",
            zh_cn: "已附 SHA-256 校验",
        },
        UpdatesShaMissing => "updates.sha_missing" {
            en: "Checksum missing",
            zh_cn: "缺少校验和",
        },
        UpdatesDownloadBtn => "updates.download_btn" {
            en: "Download Update",
            zh_cn: "下载更新",
        },
        UpdatesReleaseNotes => "updates.release_notes" {
            en: "Release Notes",
            zh_cn: "更新日志",
        },
        UpdatesSkipVersion => "updates.skip_version" {
            en: "Skip Version",
            zh_cn: "跳过此版本",
        },
        UpdatesDownloading => "updates.downloading" (fn updates_downloading(version)) {
            en: "Downloading v{version}…",
            zh_cn: "正在下载 v{version}…",
        },
        UpdatesReadyTitle => "updates.ready_title" (fn updates_ready_title(version)) {
            en: "v{version} Ready to Install",
            zh_cn: "v{version} 已就绪",
        },
        UpdatesInstallRestart => "updates.install_restart" {
            en: "Install & Restart",
            zh_cn: "安装并重启",
        },
        UpdatesPrepareManual => "updates.prepare_manual" {
            en: "Prepare Update",
            zh_cn: "准备更新",
        },
        UpdatesRevealFile => "updates.reveal_file" {
            en: "Reveal File",
            zh_cn: "打开文件位置",
        },
        UpdatesCopyCommand => "updates.copy_command" {
            en: "Copy Command",
            zh_cn: "复制命令",
        },
        UpdatesInstalling => "updates.installing" (fn updates_installing(version)) {
            en: "Installing v{version} and restarting…",
            zh_cn: "正在安装 v{version} 并重启…",
        },
        UpdatesErrorPrefix => "updates.error_prefix" (fn updates_error_prefix(error)) {
            en: "Update error: {error}",
            zh_cn: "更新出错：{error}",
        },
        UpdatesRetry => "updates.retry" {
            en: "Retry",
            zh_cn: "重试",
        },
        UpdatesOpenReleases => "updates.open_releases" {
            en: "Open GitHub Releases",
            zh_cn: "打开 GitHub Releases",
        },
        UpdatesRepoLabel => "updates.repo_label" (fn updates_repo_label(repo)) {
            en: "Source: github.com/{repo}",
            zh_cn: "更新源：github.com/{repo}",
        },
        UpdatesAutoCheck => "updates.auto_check" {
            en: "Automatic Update Checks",
            zh_cn: "自动检查更新",
        },
        UpdatesChannelSection => "updates.channel.section" {
            en: "Release Channel",
            zh_cn: "发布渠道",
        },
        UpdatesChannelStable => "updates.channel.stable" {
            en: "Stable",
            zh_cn: "稳定版",
        },
        UpdatesChannelPrerelease => "updates.channel.prerelease" {
            en: "Beta",
            zh_cn: "测试版",
        },
        UpdatesIntervalSection => "updates.interval.section" {
            en: "Check Frequency",
            zh_cn: "检查频率",
        },
        UpdatesInterval6h => "updates.interval.6h" {
            en: "Every 6h",
            zh_cn: "每 6 小时",
        },
        UpdatesInterval24h => "updates.interval.24h" {
            en: "Daily",
            zh_cn: "每天",
        },
        UpdatesInterval168h => "updates.interval.168h" {
            en: "Weekly",
            zh_cn: "每周",
        },
        UpdatesSkippedHint => "updates.skipped_hint" (fn updates_skipped_hint(version)) {
            en: "Skipped v{version}",
            zh_cn: "已跳过 v{version}",
        },
        UpdatesClearSkipped => "updates.clear_skipped" {
            en: "Clear",
            zh_cn: "恢复提醒",
        },
        UpdatesToastMessage => "updates.toast_message" (fn updates_toast_message(version)) {
            en: "Pawsh v{version} is available",
            zh_cn: "发现新版本 Pawsh v{version}",
        },
        UpdatesToastAction => "updates.toast_action" {
            en: "Update",
            zh_cn: "去更新",
        },
        UpdatesInstallKindWindowsInstaller => "updates.install_kind.windows_installer" {
            en: "Windows Installer",
            zh_cn: "Windows 安装版",
        },
        UpdatesInstallKindWindowsPortable => "updates.install_kind.windows_portable" {
            en: "Windows Portable",
            zh_cn: "Windows 便携版",
        },
        UpdatesInstallKindMacOsApp => "updates.install_kind.macos_app" {
            en: "macOS App Bundle",
            zh_cn: "macOS 应用包",
        },
        UpdatesInstallKindLinuxAppImage => "updates.install_kind.linux_appimage" {
            en: "Linux AppImage",
            zh_cn: "Linux AppImage",
        },
        UpdatesInstallKindLinuxTarball => "updates.install_kind.linux_tarball" {
            en: "Linux Tarball",
            zh_cn: "Linux 便携包",
        },
        UpdatesInstallKindLinuxFlatpak => "updates.install_kind.linux_flatpak" {
            en: "Linux Flatpak",
            zh_cn: "Linux Flatpak",
        },
        UpdatesInstallKindLinuxRpm => "updates.install_kind.linux_rpm" {
            en: "Linux RPM Package",
            zh_cn: "Linux RPM 包",
        },
        UpdatesInstallKindLinuxDeb => "updates.install_kind.linux_deb" {
            en: "Linux Debian Package",
            zh_cn: "Linux Debian 包",
        },
        UpdatesInstallKindLinuxAur => "updates.install_kind.linux_aur" {
            en: "Linux AUR Package",
            zh_cn: "Linux AUR 包",
        },
        UpdatesInstallKindLinuxNix => "updates.install_kind.linux_nix" {
            en: "Linux Nix Flake",
            zh_cn: "Linux Nix 套件",
        },
        UpdatesPkgManagedBadge => "updates.pkg_managed.badge" {
            en: "Package Manager",
            zh_cn: "系统包管理器",
        },
        UpdatesInstallKindDevelopment => "updates.install_kind.development" {
            en: "Development Build",
            zh_cn: "开发构建",
        },
        UpdatesInstallKindManual => "updates.install_kind.manual" {
            en: "Manual Install",
            zh_cn: "手动安装",
        },

        // Plugins tab
        PluginsSection => "plugins.section" {
            en: "INSTALLED PLUGINS",
            zh_cn: "已安装插件",
        },
        PluginsSummaryCoreOnly => "plugins.summary.core_only" (fn plugins_summary_core_only(total)) {
            en: "0 of {total} active",
            zh_cn: "已启用 0 / {total}",
        },
        PluginsSummaryActive => "plugins.summary.active" (fn plugins_summary_active(active, total)) {
            en: "{active} of {total} active",
            zh_cn: "已启用 {active} / {total}",
        },
        PluginsPureCoreTitle => "plugins.pure_core.title" {
            en: "No Optional Plugins",
            zh_cn: "无可选插件",
        },
        PluginsPureCoreDesc => "plugins.pure_core.desc" {
            en: "This build includes core terminal features only.",
            zh_cn: "当前构建仅包含核心终端功能。",
        },
        PluginsErrorPrefix => "plugins.error_prefix" (fn plugins_error_prefix(reason)) {
            en: "Error: {reason}",
            zh_cn: "错误：{reason}",
        },
        PluginsCapTransport => "plugins.cap.transport" {
            en: "Transport",
            zh_cn: "传输协议",
        },
        PluginsCapLayout => "plugins.cap.layout" {
            en: "Layout",
            zh_cn: "布局",
        },
        PluginsCapSidebar => "plugins.cap.sidebar" {
            en: "Sidebar",
            zh_cn: "侧边栏",
        },
        PluginsCapStatusBar => "plugins.cap.status_bar" {
            en: "Status Bar",
            zh_cn: "状态栏",
        },
        PluginsCapOverlay => "plugins.cap.overlay" {
            en: "Overlay",
            zh_cn: "浮层",
        },
        PluginsCapThemes => "plugins.cap.themes" {
            en: "Themes",
            zh_cn: "主题",
        },
        PluginsCapWindowFx => "plugins.cap.window_fx" {
            en: "Window FX",
            zh_cn: "窗口特效",
        },
        PluginsCapMotion => "plugins.cap.motion" {
            en: "Motion",
            zh_cn: "动效",
        },
        PluginsCapSettings => "plugins.cap.settings" {
            en: "Settings",
            zh_cn: "设置页",
        },
        PluginsCapTerminalBar => "plugins.cap.terminal_bar" {
            en: "Terminal Bar",
            zh_cn: "终端信息栏",
        },
        PluginsCapPaneOverlay => "plugins.cap.pane_overlay" {
            en: "Pane Overlay",
            zh_cn: "窗格覆盖层",
        },
        PluginsCapWorkspaceView => "plugins.cap.workspace_view" {
            en: "Workspace View",
            zh_cn: "工作区视图",
        },
        PluginsCapHighlighter => "plugins.cap.highlighter" {
            en: "Highlighter",
            zh_cn: "输出高亮",
        },
        PluginsCapEnvIsolation => "plugins.cap.env_isolation" {
            en: "Env Isolation",
            zh_cn: "环境隔离",
        },
        PluginsCapFileDrop => "plugins.cap.file_drop" {
            en: "File Drop",
            zh_cn: "文件拖放",
        },
        PluginsCapServices => "plugins.cap.services" {
            en: "Services",
            zh_cn: "服务",
        },
        PluginsCatTransport => "plugins.cat.transport" {
            en: "Transport",
            zh_cn: "传输协议",
        },
        PluginsCatLayout => "plugins.cat.layout" {
            en: "Layout",
            zh_cn: "布局",
        },
        PluginsCatAppearance => "plugins.cat.appearance" {
            en: "Appearance",
            zh_cn: "外观",
        },
        PluginsCatChrome => "plugins.cat.chrome" {
            en: "Interface",
            zh_cn: "界面",
        },
        PluginsCatNavigation => "plugins.cat.navigation" {
            en: "Navigation",
            zh_cn: "导航",
        },
        PluginsCatUtility => "plugins.cat.utility" {
            en: "Utility",
            zh_cn: "实用工具",
        },
        PluginsSearchPlaceholder => "plugins.search_placeholder" {
            en: "Search plugins…",
            zh_cn: "搜索插件…",
        },
        PluginsClearSearch => "plugins.clear_search" {
            en: "Clear Search",
            zh_cn: "清空搜索",
        },
        PluginsFilterAll => "plugins.filter.all" {
            en: "All",
            zh_cn: "全部",
        },
        PluginsGroupAppearance => "plugins.group.appearance" {
            en: "Appearance",
            zh_cn: "外观",
        },
        PluginsGroupProductivity => "plugins.group.productivity" {
            en: "Productivity",
            zh_cn: "效率",
        },
        PluginsGroupRemote => "plugins.group.remote" {
            en: "Remote & Transports",
            zh_cn: "远程与传输",
        },
        PluginsGroupWorkspace => "plugins.group.workspace" {
            en: "Workspace",
            zh_cn: "工作区",
        },
        PluginsGroupCount => "plugins.group.count" (fn plugins_group_count(active, total)) {
            en: "{active} / {total}",
            zh_cn: "{active} / {total}",
        },
        PluginsNoMatches => "plugins.no_matches" {
            en: "No matching plugins",
            zh_cn: "无匹配的插件",
        },
        PluginsNoMatchesDesc => "plugins.no_matches_desc" {
            en: "Try another search term or switch categories.",
            zh_cn: "请尝试其他关键词或切换分类。",
        },
        PluginsResetFilters => "plugins.reset_filters" {
            en: "Reset Filters",
            zh_cn: "重置筛选",
        },

        // Settings icon-button tooltips
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        TooltipFontMoveUp => "tooltip.font_move_up" {
            en: "Move Up",
            zh_cn: "上移",
        },
        TooltipFontMoveDown => "tooltip.font_move_down" {
            en: "Move Down",
            zh_cn: "下移",
        },
        TooltipFontRemove => "tooltip.font_remove" {
            en: "Remove Font",
            zh_cn: "移除字体",
        },
        TooltipDecrease => "tooltip.decrease" {
            en: "Decrease",
            zh_cn: "减小",
        },
        TooltipIncrease => "tooltip.increase" {
            en: "Increase",
            zh_cn: "增大",
        },
        TooltipClear => "tooltip.clear" {
            en: "Clear",
            zh_cn: "清除",
        },

        // Keybindings editor
        KeybindingsSection => "keybindings.section" {
            en: "KEYBOARD SHORTCUTS",
            zh_cn: "键盘快捷键",
        },
        KeybindingsResetAll => "keybindings.reset_all" {
            en: "Reset All",
            zh_cn: "全部重置",
        },
        KeybindingsConflictBanner => "keybindings.conflict_banner" (fn keybindings_conflict_banner(count)) {
            en: "{count, plural, one {# shortcut conflict} other {# shortcut conflicts}}",
            zh_cn: "{count} 处快捷键冲突",
        },
        KeybindingsSearchPlaceholder => "keybindings.search_placeholder" {
            en: "Search shortcuts…",
            zh_cn: "搜索快捷键…",
        },
        KeybindingsClearSearch => "keybindings.clear_search" {
            en: "Clear Search",
            zh_cn: "清空搜索",
        },
        KeybindingsFilterAll => "keybindings.filter.all" {
            en: "All",
            zh_cn: "全部",
        },
        KeybindingsFilterCustomized => "keybindings.filter.customized" {
            en: "Customized",
            zh_cn: "已自定义",
        },
        KeybindingsFilterConflicts => "keybindings.filter.conflicts" {
            en: "Conflicts",
            zh_cn: "有冲突",
        },
        KeybindingsRecordingTitle => "keybindings.recording_title" {
            en: "Recording Shortcut",
            zh_cn: "正在录制快捷键",
        },
        KeybindingsRecordingHint => "keybindings.recording_hint" (fn keybindings_recording_hint(action)) {
            en: "Press keys for {action} · Esc to cancel",
            zh_cn: "按下 {action} 的快捷键 · Esc 取消",
        },
        KeybindingsPressKeys => "keybindings.press_keys" {
            en: "Press keys…",
            zh_cn: "请按键…",
        },
        KeybindingsRecord => "keybindings.record" {
            en: "Record",
            zh_cn: "录制",
        },
        KeybindingsCancelRecord => "keybindings.cancel_record" {
            en: "Cancel",
            zh_cn: "取消",
        },
        KeybindingsUnbind => "keybindings.unbind" {
            en: "Unbind Shortcut",
            zh_cn: "解绑快捷键",
        },
        KeybindingsUnboundLabel => "keybindings.unbound_label" {
            en: "Unbound",
            zh_cn: "未绑定",
        },
        KeybindingsReset => "keybindings.reset" {
            en: "Reset to Default",
            zh_cn: "恢复默认",
        },
        KeybindingsBadgeConflict => "keybindings.badge.conflict" {
            en: "Conflict",
            zh_cn: "冲突",
        },
        KeybindingsBadgeCustom => "keybindings.badge.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        KeybindingsBadgeUnbound => "keybindings.badge.unbound" {
            en: "Unbound",
            zh_cn: "已解绑",
        },
        KeybindingsEmpty => "keybindings.empty" {
            en: "No matching shortcuts",
            zh_cn: "无匹配的快捷键",
        },

        // Workspace & Window settings tab
        // Workspace & Window tab
        WorkspaceSectionUiScale => "workspace.section.ui_scale" {
            en: "INTERFACE SCALING & DENSITY",
            zh_cn: "界面缩放与风格",
        },
        WorkspaceUiScaleTitle => "workspace.ui_scale.title" {
            en: "Overall UI Scale",
            zh_cn: "整体界面缩放",
        },
        WorkspaceUiScaleDesc => "workspace.ui_scale.desc" {
            en: "Scales chrome, status bar, settings, tooltips, and command block action pills independently of terminal font size",
            zh_cn: "独立于终端字体大小，整体缩放顶栏、状态栏、设置面板、提示框与命令块操作按钮",
        },
        WorkspaceUiScaleReset => "workspace.ui_scale.reset" {
            en: "Reset (100%)",
            zh_cn: "重置 (100%)",
        },
        WorkspaceUiDensityTitle => "workspace.ui_density.title" {
            en: "Interface Density",
            zh_cn: "界面紧凑风格",
        },
        WorkspaceUiDensityDesc => "workspace.ui_density.desc" {
            en: "Choose Comfortable for generous spacing or Compact for tighter bars, controls, and dialogs",
            zh_cn: "标准模式提供舒适留白；紧凑模式减小顶栏、状态栏、控件与弹窗间距",
        },
        WorkspaceUiDensityComfortable => "workspace.ui_density.comfortable" {
            en: "Comfortable",
            zh_cn: "标准",
        },
        WorkspaceUiDensityCompact => "workspace.ui_density.compact" {
            en: "Compact",
            zh_cn: "紧凑",
        },
        WorkspaceSectionTitlebarButtons => "workspace.section.titlebar_buttons" {
            en: "TITLEBAR BUTTONS",
            zh_cn: "顶部标题栏按钮",
        },
        WorkspaceTitlebarButtonsSearchTitle => "workspace.titlebar_buttons.search_title" {
            en: "Titlebar Buttons",
            zh_cn: "标题栏按钮",
        },
        WorkspaceTitlebarButtonsLeftTitle => "workspace.titlebar_buttons.left_title" {
            en: "Left Area",
            zh_cn: "左侧区域",
        },
        WorkspaceTitlebarButtonsRightTitle => "workspace.titlebar_buttons.right_title" {
            en: "Right Area",
            zh_cn: "右侧区域",
        },
        WorkspaceTitlebarButtonsDesc => "workspace.titlebar_buttons.desc" {
            en: "Click to show or hide individual titlebar buttons. The Preferences button always stays visible.",
            zh_cn: "点击可单独显示或隐藏顶部标题栏按钮，偏好设置按钮始终保留。",
        },
        WorkspaceTitlebarButtonsShowAll => "workspace.titlebar_buttons.show_all" {
            en: "Show All",
            zh_cn: "全部显示",
        },
        WorkspaceTitlebarButtonHideTip => "workspace.titlebar_buttons.hide_tip" {
            en: "Shown in titlebar — click to hide",
            zh_cn: "当前显示在标题栏中 — 点击隐藏",
        },
        WorkspaceTitlebarButtonShowTip => "workspace.titlebar_buttons.show_tip" {
            en: "Hidden from titlebar — click to show",
            zh_cn: "当前已从标题栏隐藏 — 点击显示",
        },
        WorkspaceSectionSession => "workspace.section.session" {
            en: "WORKSPACE RESTORATION",
            zh_cn: "工作区会话恢复",
        },
        WorkspaceRestoreTitle => "workspace.restore.title" {
            en: "Restore Workspace on Startup",
            zh_cn: "启动时恢复工作区",
        },
        WorkspaceRestoreBoundsTitle => "workspace.restore_bounds.title" {
            en: "Restore Window Bounds",
            zh_cn: "恢复窗口位置与尺寸",
        },
        WorkspaceClosedHistoryTitle => "workspace.closed_history.title" {
            en: "Closed Tab History",
            zh_cn: "已关闭标签页历史",
        },
        WorkspaceSectionStartupSize => "workspace.section.startup_size" {
            en: "STARTING WINDOW SIZE",
            zh_cn: "启动窗口尺寸",
        },
        WorkspaceStartupSizeModeLabel => "workspace.startup_size.mode_label" {
            en: "Startup Size",
            zh_cn: "启动尺寸模式",
        },
        WorkspaceStartupSizeModeRemember => "workspace.startup_size.mode.remember" {
            en: "Remember Last",
            zh_cn: "记住上次",
        },
        WorkspaceStartupSizeModeCustom => "workspace.startup_size.mode.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        WorkspaceStartupSizeModeMaximized => "workspace.startup_size.mode.maximized" {
            en: "Maximized",
            zh_cn: "最大化",
        },
        WorkspaceStartupSizeDimensionsLabel => "workspace.startup_size.dimensions_label" {
            en: "Default Size (px)",
            zh_cn: "默认尺寸（像素）",
        },
        WorkspaceStartupSizeWidthPlaceholder => "workspace.startup_size.width_placeholder" {
            en: "Width",
            zh_cn: "宽度",
        },
        WorkspaceStartupSizeHeightPlaceholder => "workspace.startup_size.height_placeholder" {
            en: "Height",
            zh_cn: "高度",
        },
        WorkspaceStartupSizeUseCurrent => "workspace.startup_size.use_current" {
            en: "Use Current Size",
            zh_cn: "使用当前尺寸",
        },
        WorkspaceStartupSizeApplyNow => "workspace.startup_size.apply_now" {
            en: "Apply Now",
            zh_cn: "立即应用",
        },
        WorkspaceStartupSizeReset => "workspace.startup_size.reset" {
            en: "Reset",
            zh_cn: "重置",
        },
        WorkspaceStartupSizeMemorized => "workspace.startup_size.memorized" (fn workspace_startup_size_memorized(width, height)) {
            en: "Memorized: {width} × {height} px",
            zh_cn: "已记住：{width} × {height} px",
        },
        WorkspaceStartupSizeMemorizedMax => "workspace.startup_size.memorized_max" (fn workspace_startup_size_memorized_max(width, height)) {
            en: "Memorized: {width} × {height} px (Maximized)",
            zh_cn: "已记住：{width} × {height} px（最大化）",
        },
        WorkspaceStartupSizeNotMemorized => "workspace.startup_size.not_memorized" {
            en: "Memorizes automatically when you resize the window",
            zh_cn: "调整窗口大小时将自动记住",
        },
        WorkspaceStartupSizeCurrent => "workspace.startup_size.current" (fn workspace_startup_size_current(width, height)) {
            en: "Current window: {width} × {height} px",
            zh_cn: "当前窗口：{width} × {height} px",
        },
        WorkspaceSectionWindow => "workspace.section.window" {
            en: "WINDOW MODES & AUDIO",
            zh_cn: "窗口模式与提示音",
        },
        WorkspaceActiveSessionsDisplayTitle => "workspace.active_sessions_display.title" {
            en: "Active Sessions Location",
            zh_cn: "活动会话显示位置",
        },
        WorkspaceActiveSessionsTopTab => "workspace.active_sessions_display.top_tab" {
            en: "Top Tab Bar",
            zh_cn: "顶部标签栏",
        },
        WorkspaceActiveSessionsLeftList => "workspace.active_sessions_display.left_list" {
            en: "Left Sidebar",
            zh_cn: "左侧列表",
        },
        WorkspaceActiveSessionsBoth => "workspace.active_sessions_display.both" {
            en: "Both",
            zh_cn: "两者都显示",
        },
        WorkspaceAlwaysOnTopTitle => "workspace.always_on_top.title" {
            en: "Always on Top",
            zh_cn: "窗口置顶",
        },
        WorkspaceMinimizeToTrayTitle => "workspace.minimize_to_tray.title" {
            en: "Minimize to System Tray",
            zh_cn: "最小化到系统托盘",
        },
        WorkspaceAudioBellTitle => "workspace.audio_bell.title" {
            en: "Terminal Audio Bell",
            zh_cn: "终端铃声提示音",
        },
        WorkspaceSectionQuake => "workspace.section.quake" {
            en: "QUAKE DROP-DOWN WINDOW",
            zh_cn: "QUAKE 下拉窗口",
        },
        WorkspaceQuakeEnabledTitle => "workspace.quake.enabled.title" {
            en: "Enable Quake Drop-Down",
            zh_cn: "启用 Quake 下拉窗口",
        },
        WorkspaceQuakeEnabledSubtitle => "workspace.quake.enabled.subtitle" {
            en: "Toggle with Ctrl+`",
            zh_cn: "Ctrl+` 切换",
        },
        WorkspaceQuakeEdgeLabel => "workspace.quake.edge.label" {
            en: "Screen Edge",
            zh_cn: "停靠边缘",
        },
        WorkspaceQuakeEdgeTop => "workspace.quake.edge.top" {
            en: "Top",
            zh_cn: "顶部",
        },
        WorkspaceQuakeEdgeBottom => "workspace.quake.edge.bottom" {
            en: "Bottom",
            zh_cn: "底部",
        },
        WorkspaceQuakeEdgeLeft => "workspace.quake.edge.left" {
            en: "Left",
            zh_cn: "左侧",
        },
        WorkspaceQuakeEdgeRight => "workspace.quake.edge.right" {
            en: "Right",
            zh_cn: "右侧",
        },
        WorkspaceQuakeHeightLabel => "workspace.quake.height.label" {
            en: "Window Size",
            zh_cn: "窗口占比",
        },
        WorkspaceQuakeWidthLabel => "workspace.quake.width.label" {
            en: "Cross Span",
            zh_cn: "副轴宽度",
        },
        WorkspaceQuakeMarginLabel => "workspace.quake.margin.label" {
            en: "Edge Margin",
            zh_cn: "边缘间距",
        },
        WorkspaceQuakeMonitorLabel => "workspace.quake.monitor.label" {
            en: "Monitor",
            zh_cn: "显示器",
        },
        WorkspaceQuakeMonitorActive => "workspace.quake.monitor.active" {
            en: "Active",
            zh_cn: "当前",
        },
        WorkspaceQuakeMonitorPrimary => "workspace.quake.monitor.primary" {
            en: "Primary",
            zh_cn: "主屏",
        },
        WorkspaceQuakeMonitorCustom => "workspace.quake.monitor.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        WorkspaceQuakeHideOnBlurTitle => "workspace.quake.hide_on_blur.title" {
            en: "Hide on Focus Loss",
            zh_cn: "失焦自动隐藏",
        },
        WorkspaceSectionMcpServer => "workspace.section.mcp_server" {
            en: "MCP SERVER (EXTERNAL AGENTS)",
            zh_cn: "MCP 服务器（外部智能体）",
        },
        WorkspaceMcpServerEnabledTitle => "workspace.mcp_server.enabled.title" {
            en: "Enable Pawsh MCP Server (pawsh mcp)",
            zh_cn: "启用 Pawsh MCP 服务器（pawsh mcp）",
        },
        WorkspaceMcpServerEnabledDesc => "workspace.mcp_server.enabled.desc" {
            en: "Opt-in local IPC bridge for external MCP clients (list_sessions, redacted read_scrollback, send_text). Every tool call requires explicit in-app approval.",
            zh_cn: "按需开启本地 IPC 桥接以供外部 MCP 客户端调用（list_sessions、脱敏 read_scrollback、send_text）。每次工具调用均需应用内明确批准。",
        },
        WorkspaceSectionQuakeLayout => "workspace.section.quake_layout" {
            en: "QUAKE UI LAYOUT",
            zh_cn: "QUAKE 界面布局",
        },
        WorkspaceQuakePresetLabel => "workspace.quake.preset.label" {
            en: "Layout Preset",
            zh_cn: "布局预设",
        },
        WorkspaceQuakePresetStandard => "workspace.quake.preset.standard" {
            en: "Standard",
            zh_cn: "标准",
        },
        WorkspaceQuakePresetBottomTabs => "workspace.quake.preset.bottom_tabs" {
            en: "Bottom Tabs",
            zh_cn: "底置标签",
        },
        WorkspaceQuakePresetMinimal => "workspace.quake.preset.minimal" {
            en: "Minimal",
            zh_cn: "精简",
        },
        WorkspaceQuakePresetZen => "workspace.quake.preset.zen" {
            en: "Zen",
            zh_cn: "专注",
        },
        WorkspaceQuakeSwapBarsTitle => "workspace.quake.swap_bars.title" {
            en: "Swap Tab Bar & Status Bar",
            zh_cn: "互换标签栏与状态栏位置",
        },
        WorkspaceQuakeCompactBarsTitle => "workspace.quake.compact_bars.title" {
            en: "Compact Chrome Bars",
            zh_cn: "紧凑顶栏与底栏",
        },
        WorkspaceQuakeTabBarLabel => "workspace.quake.tab_bar.label" {
            en: "Tab Bar",
            zh_cn: "标签栏",
        },
        WorkspaceQuakeTabBarAlways => "workspace.quake.tab_bar.always" {
            en: "Always",
            zh_cn: "始终",
        },
        WorkspaceQuakeTabBarMulti => "workspace.quake.tab_bar.multi" {
            en: "2+ Tabs",
            zh_cn: "多标签",
        },
        WorkspaceQuakeTabBarHidden => "workspace.quake.tab_bar.hidden" {
            en: "Hidden",
            zh_cn: "隐藏",
        },
        WorkspaceQuakeStatusBarLabel => "workspace.quake.status_bar.label" {
            en: "Status Bar",
            zh_cn: "状态栏",
        },
        WorkspaceQuakeStatusBarFull => "workspace.quake.status_bar.full" {
            en: "Full",
            zh_cn: "完整",
        },
        WorkspaceQuakeStatusBarMinimal => "workspace.quake.status_bar.minimal" {
            en: "Minimal",
            zh_cn: "精简",
        },
        WorkspaceQuakeStatusBarHidden => "workspace.quake.status_bar.hidden" {
            en: "Hidden",
            zh_cn: "隐藏",
        },
        WorkspaceQuakeHideWinControlsTitle => "workspace.quake.hide_window_controls.title" {
            en: "Hide Window Controls",
            zh_cn: "隐藏窗口控制按钮",
        },
        WorkspaceQuakeHideToolbarTitle => "workspace.quake.hide_toolbar_actions.title" {
            en: "Hide Toolbar Actions",
            zh_cn: "隐藏工具栏操作按钮",
        },
        WorkspaceQuakeHideSidebarsTitle => "workspace.quake.hide_sidebars.title" {
            en: "Hide Sidebars & Drawers",
            zh_cn: "隐藏侧边栏与抽屉",
        },
        WorkspaceQuakeHideAccessoryBarsTitle => "workspace.quake.hide_accessory_bars.title" {
            en: "Hide Accessory Bars",
            zh_cn: "隐藏附加信息栏",
        },

        // Global Preferences search
        SettingsSearchPlaceholder => "prefs.search.placeholder" {
            en: "Search settings…",
            zh_cn: "搜索任意设置…",
        },
        SettingsSearchClear => "prefs.search.clear" {
            en: "Clear search",
            zh_cn: "清除搜索",
        },
        SettingsSearchResultsTab => "prefs.search.results_tab" {
            en: "Search Results",
            zh_cn: "搜索结果",
        },
        SettingsSearchResultsHeading => "prefs.search.results_heading" (fn settings_search_results_heading(count, query)) {
            en: "{count, plural, one {# result} other {# results}} for \"{query}\"",
            zh_cn: "找到 {count} 项关于“{query}”的设置",
        },
        SettingsSearchTruncatedHint => "prefs.search.truncated_hint" (fn settings_search_truncated_hint(shown, total)) {
            en: "Showing top {shown} of {total} matches — type more to narrow down",
            zh_cn: "已显示前 {shown} / {total} 项匹配，继续输入可精确筛选",
        },
        SettingsSearchEmptyTitle => "prefs.search.empty.title" {
            en: "No matching settings",
            zh_cn: "未找到匹配的设置",
        },
        SettingsSearchEmptyDesc => "prefs.search.empty.desc" {
            en: "Try different keywords, a tab name, an option label, or a shortcut.",
            zh_cn: "可尝试其他关键词、标签页名称、选项文本或快捷键。",
        },
        SettingsSearchResetBtn => "prefs.search.reset_btn" {
            en: "Clear Search",
            zh_cn: "清除搜索",
        },
        SettingsSearchScopeAll => "prefs.search.scope.all" {
            en: "All",
            zh_cn: "全部",
        },
        SettingsSearchScopeSettings => "prefs.search.scope.settings" {
            en: "Settings",
            zh_cn: "设置项",
        },
        SettingsSearchScopeKeybindings => "prefs.search.scope.keybindings" {
            en: "Keybindings",
            zh_cn: "快捷键",
        },
        SettingsSearchScopePlugins => "prefs.search.scope.plugins" {
            en: "Plugins",
            zh_cn: "插件",
        },
        SettingsSearchBackToResults => "prefs.search.back_to_results" {
            en: "Back to results",
            zh_cn: "返回结果",
        },
        SettingsSearchMatchedPrefix => "prefs.search.matched_prefix" {
            en: "Matched:",
            zh_cn: "匹配：",
        },
        SettingsSearchPluginActive => "prefs.search.plugin_active" {
            en: "Active",
            zh_cn: "已启用",
        },
        SettingsSearchPluginInactive => "prefs.search.plugin_inactive" {
            en: "Inactive",
            zh_cn: "未启用",
        },
        SettingsSearchOpenHint => "prefs.search.open_hint" {
            en: "Open",
            zh_cn: "前往",
        },

        // Core Terminal -> Command History & Ghost Text settings (P2.4)
        HistorySection => "history.section" {
            en: "COMMAND HISTORY & GHOST TEXT",
            zh_cn: "命令历史与幽灵建议",
        },
        HistoryEnabledTitle => "history.enabled.title" {
            en: "Record Command History",
            zh_cn: "记录命令历史",
        },
        HistoryEnabledSubtitle => "history.enabled.subtitle" {
            en: "Store completed OSC 133 commands locally with automatic secret redaction",
            zh_cn: "本地存储已完成的 OSC 133 命令并自动脱敏敏感凭据",
        },
        HistoryGhostTextTitle => "history.ghost_text.title" {
            en: "Fish-Style Ghost Text Suggestions",
            zh_cn: "Fish 风格幽灵文本自动建议",
        },
        HistoryGhostTextSubtitle => "history.ghost_text.subtitle" {
            en: "Show dimmed inline suffix after cursor (Right/End to accept, Alt+Right for next word)",
            zh_cn: "在光标后显示半透明建议后缀（Right/End 接受全部，Alt+Right 逐词接受）",
        },
        HistoryCtrlRModeTitle => "history.ctrl_r_mode.title" {
            en: "Ctrl+R Behavior",
            zh_cn: "Ctrl+R 快捷键行为",
        },
        HistoryCtrlRModeSubtitle => "history.ctrl_r_mode.subtitle" {
            en: "Intercept Ctrl+R for Pawsh's fuzzy history search, or pass through to your shell",
            zh_cn: "拦截 Ctrl+R 打开 Pawsh 模糊历史搜索，或透传给 Shell 原生搜索",
        },
        HistoryCtrlRModeIntercept => "history.ctrl_r_mode.intercept" {
            en: "Pawsh Search",
            zh_cn: "Pawsh 搜索",
        },
        HistoryCtrlRModeOff => "history.ctrl_r_mode.off" {
            en: "Shell Native",
            zh_cn: "透传至 Shell",
        },
        HistoryIgnoreSpaceTitle => "history.ignore_space.title" {
            en: "Ignore Leading Space",
            zh_cn: "忽略前导空格命令",
        },
        HistoryIgnoreSpaceSubtitle => "history.ignore_space.subtitle" {
            en: "Skip recording commands whose raw input starts with a space character",
            zh_cn: "以空格开头的命令不会被记录到历史存储中",
        },
        HistoryMaxEntriesTitle => "history.max_entries.title" {
            en: "History Retention Cap",
            zh_cn: "历史记录上限",
        },
        HistoryMaxEntriesSubtitle => "history.max_entries.subtitle" {
            en: "Automatically prune oldest entries when this limit is exceeded",
            zh_cn: "超出上限时自动清理最早的历史记录",
        },
        HistoryExcludeTitle => "history.exclude.title" {
            en: "Exclude Regex Patterns",
            zh_cn: "排除正则表达式",
        },
        HistoryExcludeSubtitle => "history.exclude.subtitle" {
            en: "Commands matching any pattern below are never saved (secrets are always redacted automatically)",
            zh_cn: "匹配以下任意正则的命令均不记录（内置密钥脱敏始终自动启用）",
        },
        HistoryExcludePlaceholder => "history.exclude.placeholder" {
            en: "Add regex pattern (e.g. ^mysql\\s+-p)…",
            zh_cn: "添加正则表达式（如 ^mysql\\s+-p）…",
        },
        HistoryExcludeAdd => "history.exclude.add" {
            en: "Add",
            zh_cn: "添加",
        },
        HistoryClearTitle => "history.clear.title" {
            en: "Clear Local History",
            zh_cn: "清空本地历史记录",
        },
        HistoryClearSubtitle => "history.clear.subtitle" (fn history_clear_subtitle(count)) {
            en: "{count, plural, one {# command stored locally} other {# commands stored locally}}",
            zh_cn: "本地已存储 {count} 条命令记录",
        },
        HistoryClearButton => "history.clear.button" {
            en: "Clear History…",
            zh_cn: "清空历史…",
        },

        // Terminal Emulation, Selection & Readability (P2.5)
        EmulationSection => "terminal.emulation.section" {
            en: "EMULATION & READABILITY",
            zh_cn: "终端仿真与可读性",
        },
        TerminalTermTitle => "terminal.emulation.term.title" {
            en: "Terminal Type (TERM)",
            zh_cn: "终端类型 (TERM)",
        },
        TerminalTermDesc => "terminal.emulation.term.desc" {
            en: "Advertised to local PTY and SSH sessions (embedded pawsh terminfo supported)",
            zh_cn: "通告给本地 PTY 与 SSH 会话（已内置 pawsh terminfo 数据库）",
        },
        TerminalTermPlaceholder => "terminal.emulation.term.placeholder" {
            en: "xterm-256color",
            zh_cn: "xterm-256color",
        },
        WordSeparatorsTitle => "terminal.emulation.word_separators.title" {
            en: "Word Separators",
            zh_cn: "双击分词符",
        },
        WordSeparatorsDesc => "terminal.emulation.word_separators.desc" {
            en: "Characters that delimit words on double-click selection",
            zh_cn: "双击选词时用于界定单词边界的分隔字符",
        },
        WordSeparatorsReset => "terminal.emulation.word_separators.reset" {
            en: "Reset",
            zh_cn: "重置",
        },
        AmbiguousWidthTitle => "terminal.emulation.ambiguous_width.title" {
            en: "East Asian Ambiguous Width",
            zh_cn: "东亚模糊宽度字符",
        },
        AmbiguousWidthDesc => "terminal.emulation.ambiguous_width.desc" {
            en: "Cell width for ambiguous Unicode characters (α, ─, ★, …)",
            zh_cn: "控制模糊宽度 Unicode 字符（α、─、★、…）占用的单元格宽度",
        },
        AmbiguousWidthNarrow => "terminal.emulation.ambiguous_width.narrow" {
            en: "Narrow (1)",
            zh_cn: "窄（1 列）",
        },
        AmbiguousWidthWide => "terminal.emulation.ambiguous_width.wide" {
            en: "Wide (2)",
            zh_cn: "宽（2 列）",
        },
        MinimumContrastTitle => "terminal.emulation.minimum_contrast.title" {
            en: "Minimum Contrast",
            zh_cn: "最低对比度",
        },
        MinimumContrastDesc => "terminal.emulation.minimum_contrast.desc" {
            en: "Auto-adjust foreground colors to meet WCAG luminance contrast floors",
            zh_cn: "自动调整前景色以满足 WCAG 最低对比度标准（保持高对比度主题不变）",
        },
        MinimumContrastOff => "terminal.emulation.minimum_contrast.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        MinimumContrastAa => "terminal.emulation.minimum_contrast.aa" {
            en: "4.5 AA",
            zh_cn: "4.5 AA",
        },
        MinimumContrastAaa => "terminal.emulation.minimum_contrast.aaa" {
            en: "7.0 AAA",
            zh_cn: "7.0 AAA",
        },
        ExperimentalBidiTitle => "terminal.emulation.experimental_bidi.title" {
            en: "Experimental Bidi / RTL",
            zh_cn: "实验性双向文本（Bidi / RTL）",
        },
        ExperimentalBidiDesc => "terminal.emulation.experimental_bidi.desc" {
            en: "Per-row UAX #9 visual reordering for Hebrew and Arabic scripts",
            zh_cn: "对希伯来语与阿拉伯语等脚本启用实验性逐行 UAX #9 视觉重排",
        },

        // Workspace Scrollback Persistence (P2.5)
        WorkspacePersistScrollbackTitle => "workspace.persist_scrollback.title" {
            en: "Persist Scrollback on Restore",
            zh_cn: "恢复工作区时保留滚动历史",
        },
        WorkspacePersistScrollbackDesc => "workspace.persist_scrollback.desc" {
            en: "Save compressed per-pane scrollback history for workspace restore",
            zh_cn: "按窗格压缩保存滚动历史并在恢复工作区时还原",
        },
        WorkspaceScrollbackMaxLinesTitle => "workspace.scrollback_max_lines.title" {
            en: "Saved Scrollback Limit",
            zh_cn: "保存的滚动历史行数",
        },
        WorkspaceEncryptScrollbackTitle => "workspace.encrypt_scrollback.title" {
            en: "Encrypt Scrollback at Rest",
            zh_cn: "静态加密滚动历史",
        },
        WorkspaceEncryptScrollbackDesc => "workspace.encrypt_scrollback.desc" {
            en: "Encrypt saved scrollback with AES-256-GCM using an OS keychain key",
            zh_cn: "使用系统钥匙串密钥通过 AES-256-GCM 加密本地滚动历史",
        },

        // Workspace Side Panel Positions (Left / Right) (P5.7)
        WorkspaceSectionPanelPositions => "workspace.section.panel_positions" {
            en: "PANEL POSITIONS (LEFT / RIGHT)",
            zh_cn: "侧边栏位置（左侧 / 右侧）",
        },
        WorkspacePanelPositionsSearchTitle => "workspace.panel_positions.search_title" {
            en: "Plugin Side-Panel Dock Positions",
            zh_cn: "插件侧边栏停靠位置",
        },
        WorkspacePanelPositionsDesc => "workspace.panel_positions.desc" {
            en: "Choose whether each active side-panel plugin docks on the left or right edge of the workspace",
            zh_cn: "为每个已启用的侧边栏插件选择停靠在工作区左侧或右侧",
        },
        WorkspacePanelPositionsReset => "workspace.panel_positions.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
        WorkspacePanelPositionsEmpty => "workspace.panel_positions.empty" {
            en: "No side-panel plugins are currently active",
            zh_cn: "当前没有已启用的侧边栏插件",
        },
        WorkspacePanelDockLeft => "workspace.panel_positions.left" {
            en: "Left",
            zh_cn: "左侧",
        },
        WorkspacePanelDockRight => "workspace.panel_positions.right" {
            en: "Right",
            zh_cn: "右侧",
        },

        // About / Advanced: Settings Export, Import Preview Diff, and Reset All Settings (P6.4)
        AboutSettingsBundleSection => "about.settings_bundle.section" {
            en: "BACKUP & RESET",
            zh_cn: "备份与重置",
        },
        AboutSettingsBundleTitle => "about.settings_bundle.title" {
            en: "Settings Backup & Portability",
            zh_cn: "配置备份与迁移",
        },
        AboutSettingsBundleDesc => "about.settings_bundle.desc" {
            en: "Export or import settings bundles (.zip) with secrets excluded, or reset config.toml to defaults with automatic backup.",
            zh_cn: "导出或导入不含敏感凭据的配置包（.zip），或自动备份后将 config.toml 重置为默认配置。",
        },
        AboutSettingsBundleExport => "about.settings_bundle.export" {
            en: "Export Settings…",
            zh_cn: "导出配置…",
        },
        AboutSettingsBundleImport => "about.settings_bundle.import" {
            en: "Import Settings…",
            zh_cn: "导入配置…",
        },
        AboutSettingsBundleReset => "about.settings_bundle.reset" {
            en: "Reset All Settings…",
            zh_cn: "重置所有设置…",
        },
        AboutSettingsBundleImportModalTitle => "about.settings_bundle.import_modal.title" {
            en: "Import Settings Preview",
            zh_cn: "导入配置预览",
        },
        AboutSettingsBundleImportModalMeta => "about.settings_bundle.import_modal.meta" (fn about_settings_bundle_import_modal_meta(version, exported_at)) {
            en: "Exported from Pawsh v{version} · {exported_at}",
            zh_cn: "导出自 Pawsh v{version} · {exported_at}",
        },
        AboutSettingsBundleImportModalFilesHeading => "about.settings_bundle.import_modal.files_heading" {
            en: "FILES IN BUNDLE",
            zh_cn: "配置包内文件",
        },
        AboutSettingsBundleImportModalChangesHeading => "about.settings_bundle.import_modal.changes_heading" {
            en: "CONFIG.TOML CHANGES",
            zh_cn: "CONFIG.TOML 变更详情",
        },
        AboutSettingsBundleImportModalNoChanges => "about.settings_bundle.import_modal.no_changes" {
            en: "No config.toml value differences detected.",
            zh_cn: "未检测到 config.toml 配置值差异。",
        },
        AboutSettingsBundleImportModalBackupNote => "about.settings_bundle.import_modal.backup_note" {
            en: "A timestamped backup of your current settings will be saved automatically before applying.",
            zh_cn: "应用导入前将自动保存当前配置的时间戳备份。",
        },
        AboutSettingsBundleImportModalApply => "about.settings_bundle.import_modal.apply" {
            en: "Apply Import",
            zh_cn: "确认导入",
        },
        AboutSettingsBundleImportModalFileAdded => "about.settings_bundle.import_modal.file_added" {
            en: "Added",
            zh_cn: "新增",
        },
        AboutSettingsBundleImportModalFileModified => "about.settings_bundle.import_modal.file_modified" {
            en: "Modified",
            zh_cn: "修改",
        },
        AboutSettingsBundleImportModalFileUnchanged => "about.settings_bundle.import_modal.file_unchanged" {
            en: "Unchanged",
            zh_cn: "无变化",
        },
        AboutSettingsBundleImportModalDiffAdded => "about.settings_bundle.import_modal.diff_added" {
            en: "Added",
            zh_cn: "新增",
        },
        AboutSettingsBundleImportModalDiffChanged => "about.settings_bundle.import_modal.diff_changed" {
            en: "Changed",
            zh_cn: "变更",
        },
        AboutSettingsBundleImportModalDiffRemoved => "about.settings_bundle.import_modal.diff_removed" {
            en: "Removed",
            zh_cn: "移除",
        },
        AboutSettingsBundleImportWarningUnknown => "about.settings_bundle.import_modal.warn_unknown" (fn about_settings_bundle_import_warning_unknown(count, keys)) {
            en: "{count, plural, one {# unknown key} other {# unknown keys}} will be ignored: {keys}",
            zh_cn: "将忽略 {count} 个未知配置项：{keys}",
        },
        AboutSettingsBundleImportWarningMigration => "about.settings_bundle.import_modal.warn_migration" (fn about_settings_bundle_import_warning_migration(from_ver, to_ver)) {
            en: "Config schema will be upgraded automatically from v{from_ver} to v{to_ver}.",
            zh_cn: "配置架构将自动从 v{from_ver} 升级至 v{to_ver}。",
        },
        AboutSettingsBundleImportWarningFuture => "about.settings_bundle.import_modal.warn_future" (fn about_settings_bundle_import_warning_future(file_ver, supported_ver)) {
            en: "Bundle uses newer config schema v{file_ver} (supported: v{supported_ver}); loaded best-effort.",
            zh_cn: "配置包使用更新的架构版本 v{file_ver}（当前支持 v{supported_ver}），将尽力加载。",
        },
        AboutSettingsBundleImportWarningRedacted => "about.settings_bundle.import_modal.warn_redacted" (fn about_settings_bundle_import_warning_redacted(count)) {
            en: "Bundle contains {count, plural, one {# redacted placeholder} other {# redacted placeholders}} where secrets were excluded on export.",
            zh_cn: "配置包包含 {count} 处导出时自动脱敏的占位符，导入后请按需重新填写凭据。",
        },
        AboutSettingsBundleResetModalTitle => "about.settings_bundle.reset_modal.title" {
            en: "Reset All Settings?",
            zh_cn: "重置所有设置？",
        },
        AboutSettingsBundleResetModalBody => "about.settings_bundle.reset_modal.body" {
            en: "This restores config.toml to clean Pawsh defaults (schema v2). A timestamped backup of your current config.toml will be created automatically before resetting.",
            zh_cn: "此操作会将 config.toml 恢复为干净的 Pawsh 默认配置（架构 v2）。重置前将自动为当前的 config.toml 创建时间戳备份。",
        },
        AboutSettingsBundleResetModalConfirm => "about.settings_bundle.reset_modal.confirm" {
            en: "Reset to Defaults",
            zh_cn: "恢复默认设置",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn app_settings_catalog_is_valid_and_pluralizes_cleanly() {
        pawsh_core::assert_catalog_valid!(AppSettingsKey);
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(1usize).format_static(Locale::En),
            "1 shortcut conflict"
        );
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(3usize).format_static(Locale::En),
            "3 shortcut conflicts"
        );
        assert_eq!(
            AppSettingsKey::keybindings_conflict_banner(3usize).format_static(Locale::ZhCn),
            "3 处快捷键冲突"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 0usize).format_static(Locale::En),
            "Obsidian · Core Mode"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 1usize).format_static(Locale::En),
            "Obsidian · 1 plugin active"
        );
        assert_eq!(
            AppSettingsKey::subtitle_plugins("Obsidian", 5usize).format_static(Locale::ZhCn),
            "Obsidian · 已启用 5 个插件"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(1usize).format_static(Locale::En),
            "1 line"
        );
        assert_eq!(
            AppSettingsKey::paste_safety_lines(5usize).format_static(Locale::ZhCn),
            "5 行"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirBrowse.resolve(Locale::En),
            "Browse…"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirBrowse.resolve(Locale::ZhCn),
            "浏览…"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirReset.resolve(Locale::En),
            "Reset to Default"
        );
        assert_eq!(
            AppSettingsKey::LoggingDirReset.resolve(Locale::ZhCn),
            "恢复默认"
        );
        assert!(
            AppSettingsKey::logging_dir_invalid("permission denied")
                .format_static(Locale::En)
                .contains("permission denied")
        );
        assert!(
            AppSettingsKey::logging_dir_fallback_warning("/bad/logs", "not found")
                .format_static(Locale::ZhCn)
                .contains("/bad/logs")
        );
        assert_eq!(
            AppSettingsKey::KeyboardSection.resolve(Locale::En),
            "KEYBOARD"
        );
        assert_eq!(
            AppSettingsKey::KeyboardSection.resolve(Locale::ZhCn),
            "键盘"
        );
        assert_eq!(
            AppSettingsKey::KeyboardOptionAsAltLeft.resolve(Locale::ZhCn),
            "左 Option"
        );
    }
}
