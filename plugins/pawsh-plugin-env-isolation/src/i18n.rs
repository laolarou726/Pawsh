//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.env_isolation`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "env_isolation",
    Locale::En,
    &[
        ("plugin.name", "Visual Environment Isolation"),
        (
            "plugin.description",
            "Color-coded window top bars, highlighted borders, subtle watermarks, and per-pane badges for Prod, Staging, Dev, and custom environments.",
        ),
        ("tab.title", "Environment Isolation"),
        ("cmd.toggle", "Toggle Visual Environment Isolation"),
        (
            "cmd.toggle_desc",
            "Enable or disable environment top-bar tinting, borders, and watermarks",
        ),
        ("cmd.toggle_watermark", "Toggle Environment Watermark"),
        (
            "cmd.toggle_watermark_desc",
            "Show or hide subtle terminal environment watermarks",
        ),
        ("cmd.open_settings", "Open Environment Isolation Settings"),
        (
            "cmd.open_settings_desc",
            "Configure Prod/Staging/Dev visual isolation presets and custom host rules",
        ),
        ("settings.section.visuals", "ISOLATION VISUAL LAYERS"),
        (
            "settings.enabled.title",
            "Enable Visual Environment Isolation",
        ),
        (
            "settings.enabled.subtitle",
            "Automatically differentiate Production, Staging, Development, and custom hosts",
        ),
        ("settings.titlebar_tint.title", "Window Top-Bar Tint"),
        (
            "settings.titlebar_tint.subtitle",
            "Blend an environment color wash into the titlebar when the active pane matches a rule",
        ),
        ("settings.border.title", "Highlighted Window & Pane Borders"),
        (
            "settings.border.subtitle",
            "Draw a colored perimeter border around matched windows and split panes",
        ),
        ("settings.watermark.title", "Subtle Terminal Watermark"),
        (
            "settings.watermark.subtitle",
            "Render a low-contrast environment watermark inside the terminal canvas",
        ),
        ("settings.watermark_opacity", "WATERMARK INTENSITY"),
        ("settings.tab_accent.title", "Tab Pill Accent Indicator"),
        (
            "settings.tab_accent.subtitle",
            "Color-code matching tab pills so environments remain visible across tabs",
        ),
        (
            "settings.pane_badge.title",
            "Per-Pane Corner Environment Badge",
        ),
        (
            "settings.pane_badge.subtitle",
            "Show a non-interactive environment pill in each split pane corner",
        ),
        ("settings.section.rules", "ENVIRONMENT RULES & PRESETS"),
        ("settings.add_rule", "Add Environment"),
        ("settings.reset_presets", "Reset Presets"),
        ("settings.rule.edit", "Edit"),
        ("settings.rule.done", "Done"),
        ("settings.rule.delete", "Delete"),
        ("settings.rule.enabled", "Enabled"),
        ("settings.rule.disabled", "Disabled"),
        ("settings.rule.guard_badge", "Broadcast Guard"),
        (
            "settings.rule.guard_toggle",
            "Require confirmation before command broadcast",
        ),
        ("settings.rule.field_name", "Display Name"),
        ("settings.rule.field_badge", "Badge & Watermark Label"),
        ("settings.rule.field_tags", "Tag Aliases (comma-separated)"),
        (
            "settings.rule.field_patterns",
            "Host / Label Glob Patterns (comma-separated)",
        ),
        ("settings.rule.field_color", "Accent Color Preset"),
        ("settings.rule.patterns_empty", "Tag match only"),
        ("settings.opacity.subtle", "Subtle"),
        ("settings.opacity.default", "Default"),
        ("settings.opacity.clear", "Clear"),
        ("settings.opacity.strong", "Strong"),
        // Dangerous-command guard settings
        ("settings.section.guard", "DANGEROUS COMMAND PROTECTION"),
        ("settings.guard.enabled.title", "Protect High-Risk Commands"),
        (
            "settings.guard.enabled.subtitle",
            "Require explicit confirmation before executing destructive commands in protected environments",
        ),
        ("settings.guard.envs_label", "Protected Environments"),
        (
            "settings.guard.add_placeholder",
            "Add dangerous command pattern (e.g. helm uninstall or (?i)flushall)…",
        ),
        ("settings.guard.regex_toggle", "Regex"),
        ("settings.guard.mode_regex", "Regex"),
        ("settings.guard.mode_text", "Match"),
        ("settings.guard.add_btn", "Add Rule"),
        ("settings.guard.reset_btn", "Reset Rules"),
        ("settings.guard.severity.warning", "Warning"),
        ("settings.guard.severity.high", "High"),
        ("settings.guard.severity.critical", "Critical"),
        (
            "settings.guard.rules_empty",
            "No dangerous command rules configured",
        ),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "env_isolation",
    Locale::ZhCn,
    &[
        ("plugin.name", "环境视觉隔离"),
        (
            "plugin.description",
            "按 Prod / Staging / Dev 及自定义环境自动应用顶部栏着色、高亮边框、低干扰水印与窗格环境标签，防止误操作。",
        ),
        ("tab.title", "环境视觉隔离"),
        ("cmd.toggle", "切换环境视觉隔离"),
        (
            "cmd.toggle_desc",
            "启用或禁用环境顶部栏着色、高亮边框与背景水印",
        ),
        ("cmd.toggle_watermark", "切换环境水印显示"),
        (
            "cmd.toggle_watermark_desc",
            "显示或隐藏终端背景中的低干扰环境水印",
        ),
        ("cmd.open_settings", "打开环境视觉隔离设置"),
        (
            "cmd.open_settings_desc",
            "配置生产/预发/开发环境预设与自定义主机匹配规则",
        ),
        ("settings.section.visuals", "视觉隔离层级"),
        ("settings.enabled.title", "启用环境视觉隔离"),
        (
            "settings.enabled.subtitle",
            "自动按环境标签或主机规则区分生产、预发、开发及自定义主机",
        ),
        ("settings.titlebar_tint.title", "窗口顶部栏着色"),
        (
            "settings.titlebar_tint.subtitle",
            "当前终端匹配环境规则时为标题栏叠加醒目环境色",
        ),
        ("settings.border.title", "高亮窗口与窗格边框"),
        (
            "settings.border.subtitle",
            "在匹配环境的窗口与分屏窗格四周绘制高亮识别边框",
        ),
        ("settings.watermark.title", "低干扰终端水印"),
        (
            "settings.watermark.subtitle",
            "在终端画布背景中渲染低对比度环境标识水印，保持文字清晰可读",
        ),
        ("settings.watermark_opacity", "水印强度"),
        ("settings.tab_accent.title", "标签页环境色标识"),
        (
            "settings.tab_accent.subtitle",
            "在标签页胶囊上显示对应环境色条，便于多标签切换时辨识",
        ),
        ("settings.pane_badge.title", "窗格角落环境徽章"),
        (
            "settings.pane_badge.subtitle",
            "在每个分屏窗格角落显示不拦截交互的环境标签徽章",
        ),
        ("settings.section.rules", "环境规则与预设"),
        ("settings.add_rule", "新增自定义环境"),
        ("settings.reset_presets", "恢复内置预设"),
        ("settings.rule.edit", "编辑"),
        ("settings.rule.done", "完成"),
        ("settings.rule.delete", "删除"),
        ("settings.rule.enabled", "已启用"),
        ("settings.rule.disabled", "已停用"),
        ("settings.rule.guard_badge", "广播保护"),
        ("settings.rule.guard_toggle", "命令广播发送前需要二次确认"),
        ("settings.rule.field_name", "环境名称"),
        ("settings.rule.field_badge", "徽章与水印文案"),
        ("settings.rule.field_tags", "标签别名（逗号分隔）"),
        (
            "settings.rule.field_patterns",
            "主机 / 标题通配规则（逗号分隔）",
        ),
        ("settings.rule.field_color", "预设配色"),
        ("settings.rule.patterns_empty", "仅匹配显式标签"),
        ("settings.opacity.subtle", "极淡"),
        ("settings.opacity.default", "默认"),
        ("settings.opacity.clear", "清晰"),
        ("settings.opacity.strong", "醒目"),
        // Dangerous-command guard settings
        ("settings.section.guard", "生产高危命令防护"),
        ("settings.guard.enabled.title", "高危命令执行前拦截确认"),
        (
            "settings.guard.enabled.subtitle",
            "在受保护环境中按下回车执行高危破坏性命令前弹出醒目二次确认弹窗",
        ),
        ("settings.guard.envs_label", "受保护环境"),
        (
            "settings.guard.add_placeholder",
            "添加高危命令规则（例如 helm uninstall 或 (?i)flushall）…",
        ),
        ("settings.guard.regex_toggle", "正则"),
        ("settings.guard.mode_regex", "正则"),
        ("settings.guard.mode_text", "文本"),
        ("settings.guard.add_btn", "添加规则"),
        ("settings.guard.reset_btn", "恢复默认规则"),
        ("settings.guard.severity.warning", "警告"),
        ("settings.guard.severity.high", "高危"),
        ("settings.guard.severity.critical", "严重"),
        ("settings.guard.rules_empty", "尚未配置高危命令拦截规则"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "env_isolation.toggle.title",
            "Toggle Visual Environment Isolation",
        ),
        (
            "env_isolation.toggle.desc",
            "Enable or disable environment top-bar tinting, borders, and watermarks",
        ),
        (
            "env_isolation.toggle_watermark.title",
            "Toggle Environment Watermark",
        ),
        (
            "env_isolation.toggle_watermark.desc",
            "Show or hide subtle terminal environment watermarks",
        ),
        (
            "env_isolation.open_settings.title",
            "Open Environment Isolation Settings",
        ),
        (
            "env_isolation.open_settings.desc",
            "Configure Prod/Staging/Dev visual isolation presets and custom host rules",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("env_isolation.toggle.title", "切换环境视觉隔离"),
        (
            "env_isolation.toggle.desc",
            "启用或禁用环境顶部栏着色、高亮边框与背景水印",
        ),
        ("env_isolation.toggle_watermark.title", "切换环境水印显示"),
        (
            "env_isolation.toggle_watermark.desc",
            "显示或隐藏终端背景中的低干扰环境水印",
        ),
        ("env_isolation.open_settings.title", "打开环境视觉隔离设置"),
        (
            "env_isolation.open_settings.desc",
            "配置生产/预发/开发环境预设与自定义主机匹配规则",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
