//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.status_bar`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.status_bar` (`status_bar.*`).
    pub catalog StatusBarKey (namespace = "status_bar") {
        NoSession => "no_session" {
            en: "No Session",
            zh_cn: "无会话",
        },
        SettingsTooltip => "settings_tooltip" {
            en: "Preferences",
            zh_cn: "偏好设置",
        },
        ResetZoomTooltip => "reset_zoom_tooltip" {
            en: "Reset font zoom",
            zh_cn: "重置字体缩放",
        },
        ProgressBusyLabel => "progress.busy_label" {
            en: "Busy",
            zh_cn: "运行中",
        },
        ProgressErrorLabel => "progress.error_label" {
            en: "Error",
            zh_cn: "出错",
        },
        ProgressPausedLabel => "progress.paused_label" {
            en: "Paused",
            zh_cn: "已暂停",
        },
        ProgressTooltipNormal => "progress.tooltip.normal" (fn progress_tooltip_normal(pct)) {
            en: "Task progress: {pct}%",
            zh_cn: "任务进度：{pct}%",
        },
        ProgressTooltipNormalUnknown => "progress.tooltip.normal_unknown" {
            en: "Task in progress",
            zh_cn: "任务进行中",
        },
        ProgressTooltipError => "progress.tooltip.error" (fn progress_tooltip_error(pct)) {
            en: "Task error ({pct}%)",
            zh_cn: "任务出错（{pct}%）",
        },
        ProgressTooltipErrorUnknown => "progress.tooltip.error_unknown" {
            en: "Task reported an error",
            zh_cn: "任务报告错误",
        },
        ProgressTooltipIndeterminate => "progress.tooltip.indeterminate" {
            en: "Task running…",
            zh_cn: "任务运行中…",
        },
        ProgressTooltipPaused => "progress.tooltip.paused" (fn progress_tooltip_paused(pct)) {
            en: "Task paused ({pct}%)",
            zh_cn: "任务已暂停（{pct}%）",
        },
        ProgressTooltipPausedUnknown => "progress.tooltip.paused_unknown" {
            en: "Task paused",
            zh_cn: "任务已暂停",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.status_bar` (`cmd.*`).
    pub catalog StatusBarCmdKey (namespace = "cmd") {
        ToggleTitle => "status_bar.toggle.title" {
            en: "Toggle Status Bar",
            zh_cn: "切换状态栏",
        },
        ToggleDesc => "status_bar.toggle.desc" {
            en: "Show or hide the bottom workspace status bar",
            zh_cn: "显示或隐藏底部工作区状态栏",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = StatusBarKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = StatusBarKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = StatusBarCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = StatusBarCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_bar_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(StatusBarKey);
        pawsh_core::assert_catalog_valid!(StatusBarCmdKey);
    }
}
