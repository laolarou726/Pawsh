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
        ("pawsh.split_panes.focus_up.title", "Focus Pane Up"),
        (
            "pawsh.split_panes.focus_up.desc",
            "Move keyboard focus to the adjacent split pane above",
        ),
        ("pawsh.split_panes.focus_down.title", "Focus Pane Down"),
        (
            "pawsh.split_panes.focus_down.desc",
            "Move keyboard focus to the adjacent split pane below",
        ),
        ("pawsh.split_panes.focus_left.title", "Focus Pane Left"),
        (
            "pawsh.split_panes.focus_left.desc",
            "Move keyboard focus to the adjacent split pane to the left",
        ),
        ("pawsh.split_panes.focus_right.title", "Focus Pane Right"),
        (
            "pawsh.split_panes.focus_right.desc",
            "Move keyboard focus to the adjacent split pane to the right",
        ),
        ("pawsh.split_panes.resize_up.title", "Resize Pane Up"),
        (
            "pawsh.split_panes.resize_up.desc",
            "Shift the focused pane's horizontal divider upward",
        ),
        ("pawsh.split_panes.resize_down.title", "Resize Pane Down"),
        (
            "pawsh.split_panes.resize_down.desc",
            "Shift the focused pane's horizontal divider downward",
        ),
        ("pawsh.split_panes.resize_left.title", "Resize Pane Left"),
        (
            "pawsh.split_panes.resize_left.desc",
            "Shift the focused pane's vertical divider to the left",
        ),
        ("pawsh.split_panes.resize_right.title", "Resize Pane Right"),
        (
            "pawsh.split_panes.resize_right.desc",
            "Shift the focused pane's vertical divider to the right",
        ),
        ("pawsh.split_panes.equalize.title", "Equalize Panes"),
        (
            "pawsh.split_panes.equalize.desc",
            "Distribute space evenly across all split panes in the active tab",
        ),
        ("pawsh.split_panes.swap_next.title", "Swap with Next Pane"),
        (
            "pawsh.split_panes.swap_next.desc",
            "Swap the focused pane's position with the next pane in the active tab",
        ),
        ("pawsh.split_panes.swap_up.title", "Swap Pane Up"),
        (
            "pawsh.split_panes.swap_up.desc",
            "Swap the focused pane with the adjacent pane above",
        ),
        ("pawsh.split_panes.swap_down.title", "Swap Pane Down"),
        (
            "pawsh.split_panes.swap_down.desc",
            "Swap the focused pane with the adjacent pane below",
        ),
        ("pawsh.split_panes.swap_left.title", "Swap Pane Left"),
        (
            "pawsh.split_panes.swap_left.desc",
            "Swap the focused pane with the adjacent pane to the left",
        ),
        ("pawsh.split_panes.swap_right.title", "Swap Pane Right"),
        (
            "pawsh.split_panes.swap_right.desc",
            "Swap the focused pane with the adjacent pane to the right",
        ),
        ("pawsh.split_panes.break_to_tab.title", "Break Pane to Tab"),
        (
            "pawsh.split_panes.break_to_tab.desc",
            "Extract the focused split pane into its own top-level tab",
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
        ("pawsh.split_panes.focus_up.title", "向上聚焦窗格"),
        (
            "pawsh.split_panes.focus_up.desc",
            "将键盘焦点移至上方的相邻分屏窗格",
        ),
        ("pawsh.split_panes.focus_down.title", "向下聚焦窗格"),
        (
            "pawsh.split_panes.focus_down.desc",
            "将键盘焦点移至下方的相邻分屏窗格",
        ),
        ("pawsh.split_panes.focus_left.title", "向左聚焦窗格"),
        (
            "pawsh.split_panes.focus_left.desc",
            "将键盘焦点移至左侧的相邻分屏窗格",
        ),
        ("pawsh.split_panes.focus_right.title", "向右聚焦窗格"),
        (
            "pawsh.split_panes.focus_right.desc",
            "将键盘焦点移至右侧的相邻分屏窗格",
        ),
        ("pawsh.split_panes.resize_up.title", "向上调整窗格大小"),
        (
            "pawsh.split_panes.resize_up.desc",
            "向上移动当前聚焦窗格的水平分隔线",
        ),
        ("pawsh.split_panes.resize_down.title", "向下调整窗格大小"),
        (
            "pawsh.split_panes.resize_down.desc",
            "向下移动当前聚焦窗格的水平分隔线",
        ),
        ("pawsh.split_panes.resize_left.title", "向左调整窗格大小"),
        (
            "pawsh.split_panes.resize_left.desc",
            "向左移动当前聚焦窗格的垂直分隔线",
        ),
        ("pawsh.split_panes.resize_right.title", "向右调整窗格大小"),
        (
            "pawsh.split_panes.resize_right.desc",
            "向右移动当前聚焦窗格的垂直分隔线",
        ),
        ("pawsh.split_panes.equalize.title", "均分所有窗格"),
        (
            "pawsh.split_panes.equalize.desc",
            "平均分配当前标签页中所有分屏窗格的尺寸比例",
        ),
        ("pawsh.split_panes.swap_next.title", "与下一个窗格交换"),
        (
            "pawsh.split_panes.swap_next.desc",
            "将当前聚焦窗格与当前标签页的下一个窗格互换位置",
        ),
        ("pawsh.split_panes.swap_up.title", "向上交换窗格"),
        (
            "pawsh.split_panes.swap_up.desc",
            "将当前聚焦窗格与上方的相邻窗格互换位置",
        ),
        ("pawsh.split_panes.swap_down.title", "向下交换窗格"),
        (
            "pawsh.split_panes.swap_down.desc",
            "将当前聚焦窗格与下方的相邻窗格互换位置",
        ),
        ("pawsh.split_panes.swap_left.title", "向左交换窗格"),
        (
            "pawsh.split_panes.swap_left.desc",
            "将当前聚焦窗格与左侧的相邻窗格互换位置",
        ),
        ("pawsh.split_panes.swap_right.title", "向右交换窗格"),
        (
            "pawsh.split_panes.swap_right.desc",
            "将当前聚焦窗格与右侧的相邻窗格互换位置",
        ),
        ("pawsh.split_panes.break_to_tab.title", "拆分窗格到新标签页"),
        (
            "pawsh.split_panes.break_to_tab.desc",
            "将当前聚焦的分屏窗格独立拆分为顶层标签页",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
