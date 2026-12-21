//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.status_bar`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "status_bar",
    Locale::En,
    &[
        ("no_session", "No Session"),
        ("settings_tooltip", "Preferences"),
        ("reset_zoom_tooltip", "Reset font zoom"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "status_bar",
    Locale::ZhCn,
    &[
        ("no_session", "无会话"),
        ("settings_tooltip", "偏好设置"),
        ("reset_zoom_tooltip", "重置字体缩放"),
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
