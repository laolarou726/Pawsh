//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.broadcast`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.broadcast` (`broadcast.*`).
    pub catalog BroadcastKey (namespace = "broadcast", catalog = "broadcast") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        CmdToggle => "cmd.toggle",
        CmdToggleDesc => "cmd.toggle_desc",
        CmdSelectAll => "cmd.select_all",
        CmdSelectAllDesc => "cmd.select_all_desc",
        CmdSelectWindow => "cmd.select_window",
        CmdSelectWindowDesc => "cmd.select_window_desc",
        CmdClearTargets => "cmd.clear_targets",
        CmdClearTargetsDesc => "cmd.clear_targets_desc",
        TitlebarLabel => "titlebar.label",
        BarBadge => "bar.badge",
        BarSelectedCount => "bar.selected_count" (fn bar_selected_count(selected, total)),
        BarWindowsCount => "bar.windows_count" (fn bar_windows_count(windows)),
        BarSelectAll => "bar.select_all",
        BarSelectNone => "bar.select_none",
        BarSelectWindow => "bar.select_window",
        BarSelectNonProd => "bar.select_non_prod",
        BarNoTargets => "bar.no_targets",
        BarPlaceholder => "bar.placeholder" (fn bar_placeholder(count)),
        BarPlaceholderEmpty => "bar.placeholder_empty",
        BarSend => "bar.send",
        BarCtrlC => "bar.ctrl_c",
        BarClear => "bar.clear",
        BarClose => "bar.close",
        BarSentSummary => "bar.sent_summary" (fn bar_sent_summary(bytes, count)),
        BarProdWarning => "bar.prod_warning" (fn bar_prod_warning(count)),
        BarProdConfirmed => "bar.prod_confirmed" (fn bar_prod_confirmed(count)),
        BarProdConfirm => "bar.prod_confirm",
        BarProdArmed => "bar.prod_armed",
        OverlayBadge => "overlay.badge",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.broadcast` (`cmd.*`).
    pub catalog BroadcastCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "broadcast.toggle.title",
        ToggleDesc => "broadcast.toggle.desc",
        SelectAllTitle => "broadcast.select_all.title",
        SelectAllDesc => "broadcast.select_all.desc",
        SelectWindowTitle => "broadcast.select_window.title",
        SelectWindowDesc => "broadcast.select_window.desc",
        ClearTargetsTitle => "broadcast.clear_targets.title",
        ClearTargetsDesc => "broadcast.clear_targets.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = BroadcastKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = BroadcastKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = BroadcastCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = BroadcastCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(BroadcastKey::BUNDLES, BroadcastCmdKey::BUNDLES);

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
            "Broadcast to 1 terminal…"
        );
        assert_eq!(
            BroadcastKey::bar_placeholder(3usize).format_static(Locale::En),
            "Broadcast to 3 terminals…"
        );
        assert_eq!(
            BroadcastKey::bar_prod_warning(1usize).format_static(Locale::En),
            "1 production target selected. Confirm to broadcast."
        );
        assert_eq!(
            BroadcastKey::bar_prod_warning(2usize).format_static(Locale::En),
            "2 production targets selected. Confirm to broadcast."
        );
    }
}
