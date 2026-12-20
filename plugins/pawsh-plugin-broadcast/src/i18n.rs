//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.broadcast`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "broadcast",
    Locale::En,
    &[
        ("plugin.name", "Command Broadcast"),
        (
            "plugin.description",
            "Select multiple terminal panes across tabs and windows and broadcast commands from a unified input bar.",
        ),
        ("cmd.toggle", "Toggle Broadcast Mode"),
        (
            "cmd.toggle_desc",
            "Open or close the multi-window command broadcast bar",
        ),
        ("cmd.select_all", "Broadcast: Select All Terminals"),
        (
            "cmd.select_all_desc",
            "Select every open terminal pane across all windows as broadcast targets",
        ),
        (
            "cmd.select_window",
            "Broadcast: Select Current Window Terminals",
        ),
        (
            "cmd.select_window_desc",
            "Select all terminal panes in the current window for broadcasting",
        ),
        ("cmd.clear_targets", "Broadcast: Clear Selected Targets"),
        ("cmd.clear_targets_desc", "Deselect all broadcast targets"),
        ("titlebar.label", "Broadcast"),
        ("bar.badge", "BROADCAST"),
        ("bar.selected_count", "{selected} / {total} targets"),
        ("bar.windows_count", "{windows} windows"),
        ("bar.select_all", "All"),
        ("bar.select_none", "None"),
        ("bar.select_window", "Current Window"),
        ("bar.select_non_prod", "Non-Prod"),
        ("bar.no_targets", "No open terminal targets"),
        (
            "bar.placeholder",
            "Broadcast command to {count} terminal(s)… (Enter: send, Shift+Enter: no CR, ↑↓: history)",
        ),
        (
            "bar.placeholder_empty",
            "Select one or more terminals above to broadcast commands…",
        ),
        ("bar.send", "Send"),
        ("bar.ctrl_c", "Ctrl+C"),
        ("bar.clear", "Clear"),
        ("bar.close", "Close"),
        ("bar.sent_summary", "Sent {bytes}B → {count}"),
        (
            "bar.prod_warning",
            "Production target(s) selected ({count}). Arm confirmation before broadcasting.",
        ),
        ("bar.prod_confirm", "Confirm Prod"),
        ("bar.prod_armed", "Prod Armed ✓"),
        ("overlay.badge", "BROADCAST"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "broadcast",
    Locale::ZhCn,
    &[
        ("plugin.name", "多窗口命令广播"),
        (
            "plugin.description",
            "跨标签页与多窗口多选终端窗格，通过统一输入框同步广播命令。",
        ),
        ("cmd.toggle", "切换命令广播模式"),
        ("cmd.toggle_desc", "打开或关闭多窗口命令广播栏"),
        ("cmd.select_all", "广播：全选所有终端"),
        (
            "cmd.select_all_desc",
            "将所有窗口中的全部终端窗格设为广播目标",
        ),
        ("cmd.select_window", "广播：选择当前窗口终端"),
        (
            "cmd.select_window_desc",
            "将当前窗口中的所有终端窗格设为广播目标",
        ),
        ("cmd.clear_targets", "广播：清空已选目标"),
        ("cmd.clear_targets_desc", "取消所有已选中的广播目标"),
        ("titlebar.label", "广播"),
        ("bar.badge", "广播"),
        ("bar.selected_count", "已选 {selected} / {total} 个目标"),
        ("bar.windows_count", "{windows} 个窗口"),
        ("bar.select_all", "全选"),
        ("bar.select_none", "清空"),
        ("bar.select_window", "当前窗口"),
        ("bar.select_non_prod", "仅非生产"),
        ("bar.no_targets", "当前没有可用终端目标"),
        (
            "bar.placeholder",
            "向 {count} 个终端广播命令…（Enter 发送，Shift+Enter 不带回车，↑↓ 历史）",
        ),
        (
            "bar.placeholder_empty",
            "请先在上方选择一个或多个终端作为广播目标…",
        ),
        ("bar.send", "发送"),
        ("bar.ctrl_c", "Ctrl+C"),
        ("bar.clear", "清除"),
        ("bar.close", "关闭"),
        ("bar.sent_summary", "已发送 {bytes}B → {count} 个终端"),
        (
            "bar.prod_warning",
            "已选中 {count} 个生产环境终端，请先开启生产确认开关后再发送。",
        ),
        ("bar.prod_confirm", "确认生产发送"),
        ("bar.prod_armed", "生产已确认 ✓"),
        ("overlay.badge", "广播中"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("broadcast.toggle.title", "Toggle Broadcast Mode"),
        (
            "broadcast.toggle.desc",
            "Open or close the multi-window command broadcast bar",
        ),
        (
            "broadcast.select_all.title",
            "Broadcast: Select All Terminals",
        ),
        (
            "broadcast.select_all.desc",
            "Select every open terminal pane across all windows as broadcast targets",
        ),
        (
            "broadcast.select_window.title",
            "Broadcast: Select Current Window Terminals",
        ),
        (
            "broadcast.select_window.desc",
            "Select all terminal panes in the current window for broadcasting",
        ),
        (
            "broadcast.clear_targets.title",
            "Broadcast: Clear Selected Targets",
        ),
        (
            "broadcast.clear_targets.desc",
            "Deselect all broadcast targets",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("broadcast.toggle.title", "切换命令广播模式"),
        ("broadcast.toggle.desc", "打开或关闭多窗口命令广播栏"),
        ("broadcast.select_all.title", "广播：全选所有终端"),
        (
            "broadcast.select_all.desc",
            "将所有窗口中的全部终端窗格设为广播目标",
        ),
        ("broadcast.select_window.title", "广播：选择当前窗口终端"),
        (
            "broadcast.select_window.desc",
            "将当前窗口中的所有终端窗格设为广播目标",
        ),
        ("broadcast.clear_targets.title", "广播：清空已选目标"),
        ("broadcast.clear_targets.desc", "取消所有已选中的广播目标"),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
