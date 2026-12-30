//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.status_bar`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.status_bar` (`status_bar.*`).
    pub catalog StatusBarKey (namespace = "status_bar", catalog = "status_bar") {
        NoSession => "no_session",
        SettingsTooltip => "settings_tooltip",
        ResetZoomTooltip => "reset_zoom_tooltip",
        ProgressBusyLabel => "progress.busy_label",
        ProgressErrorLabel => "progress.error_label",
        ProgressPausedLabel => "progress.paused_label",
        ProgressTooltipNormal => "progress.tooltip.normal" (fn progress_tooltip_normal(pct)),
        ProgressTooltipNormalUnknown => "progress.tooltip.normal_unknown",
        ProgressTooltipError => "progress.tooltip.error" (fn progress_tooltip_error(pct)),
        ProgressTooltipErrorUnknown => "progress.tooltip.error_unknown",
        ProgressTooltipIndeterminate => "progress.tooltip.indeterminate",
        ProgressTooltipPaused => "progress.tooltip.paused" (fn progress_tooltip_paused(pct)),
        ProgressTooltipPausedUnknown => "progress.tooltip.paused_unknown",
        ActionReconnect => "action.reconnect",
        ActionReconnectNow => "action.reconnect_now",
        ActionRestart => "action.restart",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.status_bar` (`cmd.*`).
    pub catalog StatusBarCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "status_bar.toggle.title",
        ToggleDesc => "status_bar.toggle.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = StatusBarKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = StatusBarKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = StatusBarCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = StatusBarCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(StatusBarKey::BUNDLES, StatusBarCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_bar_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(StatusBarKey);
        pawsh_core::assert_catalog_valid!(StatusBarCmdKey);
    }
}
