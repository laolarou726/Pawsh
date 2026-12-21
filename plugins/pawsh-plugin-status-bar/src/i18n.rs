//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.status_bar`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "status_bar",
    Locale::En,
    &[
        ("no_session", "No Session"),
        ("settings_tooltip", "Preferences"),
        ("reset_zoom_tooltip", "Reset font zoom"),
        ("progress.busy_label", "Busy"),
        ("progress.error_label", "Error"),
        ("progress.paused_label", "Paused"),
        ("progress.tooltip.normal", "Task progress: {pct}%"),
        ("progress.tooltip.normal_unknown", "Task in progress"),
        ("progress.tooltip.error", "Task error ({pct}%)"),
        ("progress.tooltip.error_unknown", "Task reported an error"),
        ("progress.tooltip.indeterminate", "Task running…"),
        ("progress.tooltip.paused", "Task paused ({pct}%)"),
        ("progress.tooltip.paused_unknown", "Task paused"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "status_bar",
    Locale::ZhCn,
    &[
        ("no_session", "无会话"),
        ("settings_tooltip", "偏好设置"),
        ("reset_zoom_tooltip", "重置字体缩放"),
        ("progress.busy_label", "运行中"),
        ("progress.error_label", "出错"),
        ("progress.paused_label", "已暂停"),
        ("progress.tooltip.normal", "任务进度：{pct}%"),
        ("progress.tooltip.normal_unknown", "任务进行中"),
        ("progress.tooltip.error", "任务出错（{pct}%）"),
        ("progress.tooltip.error_unknown", "任务报告错误"),
        ("progress.tooltip.indeterminate", "任务运行中…"),
        ("progress.tooltip.paused", "任务已暂停（{pct}%）"),
        ("progress.tooltip.paused_unknown", "任务已暂停"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("status_bar.toggle.title", "Toggle Status Bar"),
        (
            "status_bar.toggle.desc",
            "Show or hide the bottom workspace status bar",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("status_bar.toggle.title", "切换状态栏"),
        ("status_bar.toggle.desc", "显示或隐藏底部工作区状态栏"),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
