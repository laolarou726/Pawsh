//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.command_palette`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "palette",
    Locale::En,
    &[
        (
            "placeholder.with_providers",
            "Connect (user@host:port), search hosts, or type > command…",
        ),
        (
            "placeholder.commands_only",
            "Search commands or type > to filter…",
        ),
        ("empty.title", "No matching results"),
        (
            "empty.with_providers",
            "No matching hosts or commands. Type user@host[:port] to connect.",
        ),
        ("empty.commands_only", "No matching commands found."),
        ("section.direct_connect", "Direct Connect"),
        ("section.quick_connect", "Quick Connect"),
        ("section.snippets", "Snippets"),
        ("section.commands", "Commands"),
        ("badge.snippet", "Snippet"),
        (
            "footer.with_providers",
            "↑↓ Navigate   ↵ Open   ⇧↵ Split   Esc Close",
        ),
        (
            "footer.commands_only",
            "↑↓ Navigate   ↵ Run   ⇧↵ Split   Esc Close",
        ),
        ("footer.commands_prefix", "> Commands"),
        ("local_tab.title", "New Local Tab"),
        ("local_tab.desc", "Open a new local PTY shell tab"),
        ("tooltip.open_in_split", "Open in Split Pane"),
        ("tooltip.clear", "Clear"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "palette",
    Locale::ZhCn,
    &[
        (
            "placeholder.with_providers",
            "快速连接 (user@host:port)、搜索主机，或输入 > 搜索命令…",
        ),
        ("placeholder.commands_only", "搜索命令，或输入 > 筛选…"),
        ("empty.title", "无匹配结果"),
        (
            "empty.with_providers",
            "未找到匹配的主机或命令，可直接输入 user@host[:port] 连接。",
        ),
        ("empty.commands_only", "未找到匹配的命令。"),
        ("section.direct_connect", "直连目标"),
        ("section.quick_connect", "快速连接"),
        ("section.snippets", "命令片段"),
        ("section.commands", "命令"),
        ("badge.snippet", "片段"),
        (
            "footer.with_providers",
            "↑↓ 选择   ↵ 打开   ⇧↵ 分屏   Esc 关闭",
        ),
        (
            "footer.commands_only",
            "↑↓ 选择   ↵ 执行   ⇧↵ 分屏   Esc 关闭",
        ),
        ("footer.commands_prefix", "> 命令模式"),
        ("local_tab.title", "新建本地终端标签页"),
        ("local_tab.desc", "打开一个新的本地 PTY 终端标签页"),
        ("tooltip.open_in_split", "在分屏中打开"),
        ("tooltip.clear", "清空"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("palette.toggle.title", "Command Palette & Quick Connect"),
        (
            "palette.toggle.desc",
            "Search active commands and quick-connect targets",
        ),
        ("category.appearance", "Appearance"),
        ("category.layout", "Layout"),
        ("category.view", "View"),
        ("category.navigation", "Navigation"),
        ("category.terminal", "Terminal"),
        ("category.session", "Session"),
        ("category.ssh", "SSH"),
        ("category.utility", "Utility"),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("palette.toggle.title", "命令面板与快速连接"),
        ("palette.toggle.desc", "搜索已启用的命令与快速连接目标"),
        ("category.appearance", "外观"),
        ("category.layout", "布局"),
        ("category.view", "视图"),
        ("category.navigation", "导航"),
        ("category.terminal", "终端"),
        ("category.session", "会话"),
        ("category.ssh", "SSH"),
        ("category.utility", "工具"),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
