//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.split_panes`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "split_panes",
    Locale::En,
    &[("zoomed", "Zoomed"), ("terminal", "Terminal")],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "split_panes",
    Locale::ZhCn,
    &[("zoomed", "已放大"), ("terminal", "终端")],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("split.right.title", "Split Right"),
        ("split.right.desc", "Split the focused pane side-by-side"),
        ("split.down.title", "Split Down"),
        ("split.down.desc", "Split the focused pane top-to-bottom"),
        ("split.toggle_zoom.title", "Toggle Pane Zoom"),
        (
            "split.toggle_zoom.desc",
            "Temporarily maximize or restore the focused pane",
        ),
        ("split.close_pane.title", "Close Pane"),
        (
            "split.close_pane.desc",
            "Close the focused split pane (or tab if single pane)",
        ),
        ("split.focus_next.title", "Focus Next Pane"),
        (
            "split.focus_next.desc",
            "Move keyboard focus to the next split pane in the active tab",
        ),
        ("split.focus_prev.title", "Focus Previous Pane"),
        (
            "split.focus_prev.desc",
            "Move keyboard focus to the previous split pane in the active tab",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("split.right.title", "向右分屏"),
        ("split.right.desc", "将当前聚焦窗格左右切分"),
        ("split.down.title", "向下分屏"),
        ("split.down.desc", "将当前聚焦窗格上下切分"),
        ("split.toggle_zoom.title", "切换窗格缩放"),
        ("split.toggle_zoom.desc", "临时最大化或还原当前聚焦窗格"),
        ("split.close_pane.title", "关闭窗格"),
        (
            "split.close_pane.desc",
            "关闭当前聚焦窗格（若为单窗格则关闭标签页）",
        ),
        ("split.focus_next.title", "聚焦下一个窗格"),
        (
            "split.focus_next.desc",
            "将键盘焦点移至当前标签页的下一个分屏窗格",
        ),
        ("split.focus_prev.title", "聚焦上一个窗格"),
        (
            "split.focus_prev.desc",
            "将键盘焦点移至当前标签页的上一个分屏窗格",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
