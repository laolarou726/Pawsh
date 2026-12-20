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
        ("badge.running", "Running"),
        ("badge.collapsed_lines", "+{count} lines"),
        ("action.collapse", "Collapse"),
        ("action.expand", "Expand"),
        ("action.copy_cmd", "Cmd"),
        ("action.copy_output", "Output"),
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
            "Display elapsed command runtime (e.g. 12ms, 2.4s) once finished",
        ),
        ("settings.timestamp.title", "Show Start Timestamp"),
        (
            "settings.timestamp.subtitle",
            "Display UTC start time (HH:MM:SS) inside each command pill",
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
            "Add the snippet below to your shell profile so Pawsh detects prompts, commands, exit codes, and CWD automatically.",
        ),
        ("settings.shell.copy", "Copy Snippet"),
        ("settings.shell.copied", "Copied!"),
        ("settings.reset", "Reset Defaults"),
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
        ("badge.running", "运行中"),
        ("badge.collapsed_lines", "已折叠 {count} 行"),
        ("action.collapse", "折叠"),
        ("action.expand", "展开"),
        ("action.copy_cmd", "复制命令"),
        ("action.copy_output", "复制输出"),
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
            "命令完成后显示运行时长（如 12ms、2.4s）",
        ),
        ("settings.timestamp.title", "显示开始时间戳"),
        (
            "settings.timestamp.subtitle",
            "在命令操作栏中显示命令开始时间（HH:MM:SS）",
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
            "将以下脚本添加到对应 Shell 配置文件中，Pawsh 即可自动识别提示符、命令边界、退出码与当前目录。",
        ),
        ("settings.shell.copy", "复制脚本"),
        ("settings.shell.copied", "已复制！"),
        ("settings.reset", "恢复默认"),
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
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
