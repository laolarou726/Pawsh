//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.broadcast`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.broadcast` (`broadcast.*`).
    pub catalog BroadcastKey (namespace = "broadcast") {
        PluginName => "plugin.name" {
            en: "Command Broadcast",
            zh_cn: "多窗口命令广播",
        },
        PluginDescription => "plugin.description" {
            en: "Select multiple terminal panes across tabs and windows and broadcast commands from a unified input bar.",
            zh_cn: "跨标签页与多窗口多选终端窗格，通过统一输入框同步广播命令。",
        },
        CmdToggle => "cmd.toggle" {
            en: "Toggle Broadcast Mode",
            zh_cn: "切换命令广播模式",
        },
        CmdToggleDesc => "cmd.toggle_desc" {
            en: "Open or close the multi-window command broadcast bar",
            zh_cn: "打开或关闭多窗口命令广播栏",
        },
        CmdSelectAll => "cmd.select_all" {
            en: "Broadcast: Select All Terminals",
            zh_cn: "广播：全选所有终端",
        },
        CmdSelectAllDesc => "cmd.select_all_desc" {
            en: "Select every open terminal pane across all windows as broadcast targets",
            zh_cn: "将所有窗口中的全部终端窗格设为广播目标",
        },
        CmdSelectWindow => "cmd.select_window" {
            en: "Broadcast: Select Current Window Terminals",
            zh_cn: "广播：选择当前窗口终端",
        },
        CmdSelectWindowDesc => "cmd.select_window_desc" {
            en: "Select all terminal panes in the current window for broadcasting",
            zh_cn: "将当前窗口中的所有终端窗格设为广播目标",
        },
        CmdClearTargets => "cmd.clear_targets" {
            en: "Broadcast: Clear Selected Targets",
            zh_cn: "广播：清空已选目标",
        },
        CmdClearTargetsDesc => "cmd.clear_targets_desc" {
            en: "Deselect all broadcast targets",
            zh_cn: "取消所有已选中的广播目标",
        },
        TitlebarLabel => "titlebar.label" {
            en: "Broadcast",
            zh_cn: "广播",
        },
        BarBadge => "bar.badge" {
            en: "BROADCAST",
            zh_cn: "广播",
        },
        BarSelectedCount => "bar.selected_count" (fn bar_selected_count(selected, total)) {
            en: "{selected} / {total, plural, one {# target} other {# targets}}",
            zh_cn: "已选 {selected} / {total} 个目标",
        },
        BarWindowsCount => "bar.windows_count" (fn bar_windows_count(windows)) {
            en: "{windows, plural, one {# window} other {# windows}}",
            zh_cn: "{windows} 个窗口",
        },
        BarSelectAll => "bar.select_all" {
            en: "All",
            zh_cn: "全选",
        },
        BarSelectNone => "bar.select_none" {
            en: "None",
            zh_cn: "清空",
        },
        BarSelectWindow => "bar.select_window" {
            en: "Current Window",
            zh_cn: "当前窗口",
        },
        BarSelectNonProd => "bar.select_non_prod" {
            en: "Non-Prod",
            zh_cn: "仅非生产",
        },
        BarNoTargets => "bar.no_targets" {
            en: "No open terminal targets",
            zh_cn: "当前没有可用终端目标",
        },
        BarPlaceholder => "bar.placeholder" (fn bar_placeholder(count)) {
            en: "Broadcast command to {count, plural, one {# terminal} other {# terminals}}… (Enter: send, Shift+Enter: no CR, ↑↓: history)",
            zh_cn: "向 {count} 个终端广播命令…（Enter 发送，Shift+Enter 不带回车，↑↓ 历史）",
        },
        BarPlaceholderEmpty => "bar.placeholder_empty" {
            en: "Select one or more terminals above to broadcast commands…",
            zh_cn: "请先在上方选择一个或多个终端作为广播目标…",
        },
        BarSend => "bar.send" {
            en: "Send",
            zh_cn: "发送",
        },
        BarCtrlC => "bar.ctrl_c" {
            en: "Ctrl+C",
            zh_cn: "Ctrl+C",
        },
        BarClear => "bar.clear" {
            en: "Clear",
            zh_cn: "清除",
        },
        BarClose => "bar.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        BarSentSummary => "bar.sent_summary" (fn bar_sent_summary(bytes, count)) {
            en: "Sent {bytes}B → {count}",
            zh_cn: "已发送 {bytes}B → {count} 个终端",
        },
        BarProdWarning => "bar.prod_warning" (fn bar_prod_warning(count)) {
            en: "{count, plural, one {# production target} other {# production targets}} selected. Arm confirmation before broadcasting.",
            zh_cn: "已选中 {count} 个生产环境终端，请先开启生产确认开关后再发送。",
        },
        BarProdConfirm => "bar.prod_confirm" {
            en: "Confirm Prod",
            zh_cn: "确认生产发送",
        },
        BarProdArmed => "bar.prod_armed" {
            en: "Prod Armed ✓",
            zh_cn: "生产已确认 ✓",
        },
        OverlayBadge => "overlay.badge" {
            en: "BROADCAST",
            zh_cn: "广播中",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.broadcast` (`cmd.*`).
    pub catalog BroadcastCmdKey (namespace = "cmd") {
        ToggleTitle => "broadcast.toggle.title" {
            en: "Toggle Broadcast Mode",
            zh_cn: "切换命令广播模式",
        },
        ToggleDesc => "broadcast.toggle.desc" {
            en: "Open or close the multi-window command broadcast bar",
            zh_cn: "打开或关闭多窗口命令广播栏",
        },
        SelectAllTitle => "broadcast.select_all.title" {
            en: "Broadcast: Select All Terminals",
            zh_cn: "广播：全选所有终端",
        },
        SelectAllDesc => "broadcast.select_all.desc" {
            en: "Select every open terminal pane across all windows as broadcast targets",
            zh_cn: "将所有窗口中的全部终端窗格设为广播目标",
        },
        SelectWindowTitle => "broadcast.select_window.title" {
            en: "Broadcast: Select Current Window Terminals",
            zh_cn: "广播：选择当前窗口终端",
        },
        SelectWindowDesc => "broadcast.select_window.desc" {
            en: "Select all terminal panes in the current window for broadcasting",
            zh_cn: "将当前窗口中的所有终端窗格设为广播目标",
        },
        ClearTargetsTitle => "broadcast.clear_targets.title" {
            en: "Broadcast: Clear Selected Targets",
            zh_cn: "广播：清空已选目标",
        },
        ClearTargetsDesc => "broadcast.clear_targets.desc" {
            en: "Deselect all broadcast targets",
            zh_cn: "取消所有已选中的广播目标",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = BroadcastKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = BroadcastKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = BroadcastCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = BroadcastCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn broadcast_catalogs_and_plurals_are_valid() {
        pawsh_core::assert_catalog_valid!(BroadcastKey);
        pawsh_core::assert_catalog_valid!(BroadcastCmdKey);

        assert_eq!(
            BroadcastKey::bar_placeholder(1usize).format_static(Locale::En),
            "Broadcast command to 1 terminal… (Enter: send, Shift+Enter: no CR, ↑↓: history)"
        );
        assert_eq!(
            BroadcastKey::bar_placeholder(3usize).format_static(Locale::En),
            "Broadcast command to 3 terminals… (Enter: send, Shift+Enter: no CR, ↑↓: history)"
        );
        assert_eq!(
            BroadcastKey::bar_prod_warning(1usize).format_static(Locale::En),
            "1 production target selected. Arm confirmation before broadcasting."
        );
        assert_eq!(
            BroadcastKey::bar_prod_warning(2usize).format_static(Locale::En),
            "2 production targets selected. Arm confirmation before broadcasting."
        );
    }
}
