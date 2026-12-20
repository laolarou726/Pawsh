//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.motion`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "motion",
    Locale::En,
    &[
        ("plugin.name", "Smooth Motion"),
        (
            "plugin.desc",
            "GPU-frame-paced drawer/modal easing curves and sine-breathing cursor animations.",
        ),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "motion",
    Locale::ZhCn,
    &[
        ("plugin.name", "平滑动效"),
        (
            "plugin.desc",
            "GPU 帧率同步的面板/弹窗缓动曲线与正弦呼吸光标动画。",
        ),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "pawsh.motion.toggle_reduce_motion.title",
            "Toggle Reduce Motion",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.desc",
            "Switch between smooth animations and instant 0ms transitions",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.title",
            "Toggle Breathing Cursor",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.desc",
            "Switch between smooth sine-breathing cursor and binary blink",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        (
            "pawsh.motion.toggle_reduce_motion.title",
            "切换减弱动态效果",
        ),
        (
            "pawsh.motion.toggle_reduce_motion.desc",
            "在平滑动画与零延迟即时切换之间切换",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.title",
            "切换光标呼吸动效",
        ),
        (
            "pawsh.motion.toggle_cursor_breathing.desc",
            "在平滑呼吸渐变光标与普通闪烁光标之间切换",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
