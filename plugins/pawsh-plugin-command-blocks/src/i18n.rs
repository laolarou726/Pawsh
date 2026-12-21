//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.command_blocks`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "command_blocks",
    Locale::En,
    &[
        ("plugin.name", "Command Blocks (OSC 133)"),
        (
            "plugin.description",
            "Semantic shell prompt/command/output block gutters, exit codes, duration, collapse/expand, and quick copy actions.",
        ),
        ("tab.title", "Command Blocks"),
        ("cmd.toggle", "Toggle Command Blocks"),
        (
            "cmd.toggle_desc",
            "Show or hide OSC 133 semantic command block decorations",
        ),
        ("cmd.open_settings", "Open Command Blocks Settings"),
        (
            "cmd.open_settings_desc",
            "Configure OSC 133 command block display and copy shell integration scripts",
        ),
        (
            "cmd.auto_configure",
            "Auto-Configure Shell Integration (OSC 133)",
        ),
        (
            "cmd.auto_configure_desc",
            "Detect local shells and install Pawsh's OSC 133 command block integration automatically",
        ),
        ("badge.running", "Running"),
        ("badge.collapsed_lines", "+{count} lines"),
        ("action.collapse", "Collapse"),
        ("action.expand", "Expand"),
        ("action.copy_cmd", "Cmd"),
        ("action.copy_output", "Output"),
        ("action.explain_fix", "Explain & Fix"),
        ("settings.section.general", "COMMAND BLOCK DISPLAY"),
        ("settings.enabled.title", "Enable Command Blocks"),
        (
            "settings.enabled.subtitle",
            "Decorate OSC 133 shell commands with status rails, duration chips, and quick actions",
        ),
        ("settings.gutter.title", "Left Gutter Accent Stripe"),
        (
            "settings.gutter.subtitle",
            "Color-code each command block along the left edge (accent while running, green on exit 0, red on error)",
        ),
        ("settings.exit_code.title", "Show Exit Code Badge"),
        (
            "settings.exit_code.subtitle",
            "Display compact ✓ / ✗ exit status indicators on finished blocks",
        ),
        ("settings.duration.title", "Show Execution Duration"),
        (
            "settings.duration.subtitle",
            "Display live elapsed runtime while running and total runtime once finished (e.g. 12ms, 2.4s)",
        ),
        ("settings.timestamp.title", "Show Start Timestamp"),
        (
            "settings.timestamp.subtitle",
            "Display local system start time (HH:MM:SS) inside each command pill",
        ),
        (
            "settings.copy_actions.title",
            "Show Copy Cmd / Output Buttons",
        ),
        (
            "settings.copy_actions.subtitle",
            "Include one-click Copy Command and Copy Output buttons on each block pill",
        ),
        ("settings.running.title", "Show Running Indicator"),
        (
            "settings.running.subtitle",
            "Show a live running badge while a command is still executing",
        ),
        ("settings.section.shell", "SHELL INTEGRATION (OSC 133)"),
        (
            "settings.shell.hint",
            "Install automatically into your detected shell profiles or copy the snippet manually.",
        ),
        ("settings.shell.copy", "Copy Snippet"),
        ("settings.shell.copied", "Copied!"),
        ("settings.shell.auto_card_title", "One-Click Auto Configure"),
        (
            "settings.shell.auto_card_subtitle",
            "Safely appends a Pawsh-managed OSC 133 block without replacing your existing prompt, theme, or aliases. Changes apply to new terminal tabs.",
        ),
        ("settings.shell.auto_all", "Auto Configure All"),
        ("settings.shell.all_configured", "All Configured"),
        (
            "settings.shell.summary_counts",
            "{configured}/{total} detected shells configured",
        ),
        (
            "settings.shell.summary_none_detected",
            "No local shells detected yet — choose a shell below to configure",
        ),
        ("settings.shell.auto_configure", "Auto Configure"),
        ("settings.shell.update", "Update Script"),
        ("settings.shell.remove", "Remove"),
        ("settings.shell.status.configured", "Configured"),
        ("settings.shell.status.outdated", "Update Available"),
        ("settings.shell.status.manual", "Custom OSC 133"),
        ("settings.shell.status.not_configured", "Not Configured"),
        ("settings.shell.status.file_missing", "Profile Not Created"),
        (
            "settings.shell.manual_note",
            "Existing OSC 133 integration was detected in this profile. Auto-configure leaves it untouched to avoid duplicate markers.",
        ),
        (
            "settings.shell.feedback.configured",
            "Configured {targets}. Open a new tab to activate command blocks.",
        ),
        (
            "settings.shell.feedback.updated",
            "Updated {targets}. Open a new tab to reload the integration.",
        ),
        (
            "settings.shell.feedback.already",
            "All selected shell profiles are already up to date.",
        ),
        (
            "settings.shell.feedback.manual",
            "Existing OSC 133 integration detected; no changes were made.",
        ),
        (
            "settings.shell.feedback.removed",
            "Removed Pawsh integration from {targets}.",
        ),
        (
            "settings.shell.feedback.not_installed",
            "No Pawsh-managed integration block was found to remove.",
        ),
        (
            "settings.shell.feedback.error",
            "Failed to update {path}: {error}",
        ),
        ("settings.shell.open_new_tab", "Open New Tab"),
        ("settings.reset", "Reset Defaults"),
        ("tooltip.refresh_profiles", "Refresh Shell Profiles"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "command_blocks",
    Locale::ZhCn,
    &[
        ("plugin.name", "命令块 (OSC 133)"),
        (
            "plugin.description",
            "基于 OSC 133 的语义化命令块边栏、退出码、耗时、折叠展开与一键复制命令/输出。",
        ),
        ("tab.title", "命令块"),
        ("cmd.toggle", "切换命令块显示"),
        ("cmd.toggle_desc", "显示或隐藏 OSC 133 语义命令块装饰"),
        ("cmd.open_settings", "打开命令块设置"),
        (
            "cmd.open_settings_desc",
            "配置 OSC 133 命令块显示选项并复制 Shell 集成脚本",
        ),
        ("cmd.auto_configure", "一键自动配置 Shell 集成 (OSC 133)"),
        (
            "cmd.auto_configure_desc",
            "自动检测本地 Shell 配置文件并写入 Pawsh OSC 133 命令块集成脚本",
        ),
        ("badge.running", "运行中"),
        ("badge.collapsed_lines", "已折叠 {count} 行"),
        ("action.collapse", "折叠"),
        ("action.expand", "展开"),
        ("action.copy_cmd", "复制命令"),
        ("action.copy_output", "复制输出"),
        ("action.explain_fix", "AI 诊断修复"),
        ("settings.section.general", "命令块显示"),
        ("settings.enabled.title", "启用命令块"),
        (
            "settings.enabled.subtitle",
            "为 OSC 133 命令显示状态色条、执行耗时与快捷操作栏",
        ),
        ("settings.gutter.title", "左侧状态色条"),
        (
            "settings.gutter.subtitle",
            "在终端左侧按执行状态着色（运行中为主题色、成功为绿色、失败为红色）",
        ),
        ("settings.exit_code.title", "显示退出码徽章"),
        (
            "settings.exit_code.subtitle",
            "在已完成的命令块上显示 ✓ / ✗ 退出码状态",
        ),
        ("settings.duration.title", "显示执行耗时"),
        (
            "settings.duration.subtitle",
            "运行时实时显示已执行时长，完成后显示总耗时（如 12ms、2.4s）",
        ),
        ("settings.timestamp.title", "显示开始时间戳"),
        (
            "settings.timestamp.subtitle",
            "在命令操作栏中显示本地开始时间（HH:MM:SS）",
        ),
        ("settings.copy_actions.title", "显示复制命令 / 输出按钮"),
        (
            "settings.copy_actions.subtitle",
            "在命令块操作栏提供一键复制命令与复制完整输出按钮",
        ),
        ("settings.running.title", "显示运行中指示器"),
        (
            "settings.running.subtitle",
            "命令正在执行时显示实时运行中徽章",
        ),
        ("settings.section.shell", "SHELL 集成脚本 (OSC 133)"),
        (
            "settings.shell.hint",
            "可一键自动写入已检测的 Shell 配置文件，或手动复制脚本。",
        ),
        ("settings.shell.copy", "复制脚本"),
        ("settings.shell.copied", "已复制！"),
        ("settings.shell.auto_card_title", "一键自动配置"),
        (
            "settings.shell.auto_card_subtitle",
            "安全追加受 Pawsh 管理的 OSC 133 代码块，不会覆盖现有提示符、主题或别名。更改将在新打开的标签页生效。",
        ),
        ("settings.shell.auto_all", "一键配置全部"),
        ("settings.shell.all_configured", "已全部配置"),
        (
            "settings.shell.summary_counts",
            "已配置 {configured}/{total} 个检测到的 Shell",
        ),
        (
            "settings.shell.summary_none_detected",
            "未检测到本地 Shell，请在下方手动选择需要配置的 Shell",
        ),
        ("settings.shell.auto_configure", "自动配置"),
        ("settings.shell.update", "更新脚本"),
        ("settings.shell.remove", "移除"),
        ("settings.shell.status.configured", "已配置"),
        ("settings.shell.status.outdated", "有更新"),
        ("settings.shell.status.manual", "已有自定义集成"),
        ("settings.shell.status.not_configured", "未配置"),
        ("settings.shell.status.file_missing", "配置尚未创建"),
        (
            "settings.shell.manual_note",
            "检测到此配置文件中已存在 OSC 133 集成。自动配置已跳过该文件以避免重复标记。",
        ),
        (
            "settings.shell.feedback.configured",
            "已配置 {targets}。请打开新标签页以启用命令块。",
        ),
        (
            "settings.shell.feedback.updated",
            "已更新 {targets}。请打开新标签页以重新加载集成。",
        ),
        (
            "settings.shell.feedback.already",
            "所有选中的 Shell 配置文件均已是最新状态。",
        ),
        (
            "settings.shell.feedback.manual",
            "检测到已有自定义 OSC 133 集成，未作修改。",
        ),
        (
            "settings.shell.feedback.removed",
            "已从 {targets} 移除 Pawsh 集成脚本。",
        ),
        (
            "settings.shell.feedback.not_installed",
            "未找到可移除的 Pawsh 托管集成代码块。",
        ),
        ("settings.shell.feedback.error", "更新 {path} 失败：{error}"),
        ("settings.shell.open_new_tab", "打开新标签页"),
        ("settings.reset", "恢复默认"),
        ("tooltip.refresh_profiles", "刷新 Shell 配置文件"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("command_blocks.toggle.title", "Toggle Command Blocks"),
        (
            "command_blocks.toggle.desc",
            "Show or hide OSC 133 semantic command block decorations",
        ),
        (
            "command_blocks.open_settings.title",
            "Open Command Blocks Settings",
        ),
        (
            "command_blocks.open_settings.desc",
            "Configure OSC 133 command block display and copy shell integration scripts",
        ),
        (
            "command_blocks.auto_configure.title",
            "Auto-Configure Shell Integration (OSC 133)",
        ),
        (
            "command_blocks.auto_configure.desc",
            "Detect local shells and install Pawsh's OSC 133 command block integration automatically",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("command_blocks.toggle.title", "切换命令块显示"),
        (
            "command_blocks.toggle.desc",
            "显示或隐藏 OSC 133 语义命令块装饰",
        ),
        ("command_blocks.open_settings.title", "打开命令块设置"),
        (
            "command_blocks.open_settings.desc",
            "配置 OSC 133 命令块显示选项并复制 Shell 集成脚本",
        ),
        (
            "command_blocks.auto_configure.title",
            "一键自动配置 Shell 集成 (OSC 133)",
        ),
        (
            "command_blocks.auto_configure.desc",
            "自动检测本地 Shell 配置文件并写入 Pawsh OSC 133 命令块集成脚本",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
