//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.split_panes`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.split_panes` (`split_panes.*`).
    pub catalog SplitPanesKey (namespace = "split_panes") {
        Zoomed => "zoomed" {
            en: "Zoomed",
            zh_cn: "已放大",
        },
        Terminal => "terminal" {
            en: "Terminal",
            zh_cn: "终端",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.split_panes` (`cmd.*`).
    pub catalog SplitPanesCmdKey (namespace = "cmd") {
        SplitRightTitle => "split.right.title" {
            en: "Split Right",
            zh_cn: "向右分屏",
        },
        SplitRightDesc => "split.right.desc" {
            en: "Split the focused pane side-by-side",
            zh_cn: "将当前聚焦窗格左右切分",
        },
        SplitDownTitle => "split.down.title" {
            en: "Split Down",
            zh_cn: "向下分屏",
        },
        SplitDownDesc => "split.down.desc" {
            en: "Split the focused pane top-to-bottom",
            zh_cn: "将当前聚焦窗格上下切分",
        },
        SplitToggleZoomTitle => "split.toggle_zoom.title" {
            en: "Toggle Pane Zoom",
            zh_cn: "切换窗格缩放",
        },
        SplitToggleZoomDesc => "split.toggle_zoom.desc" {
            en: "Temporarily maximize or restore the focused pane",
            zh_cn: "临时最大化或还原当前聚焦窗格",
        },
        SplitClosePaneTitle => "split.close_pane.title" {
            en: "Close Pane",
            zh_cn: "关闭窗格",
        },
        SplitClosePaneDesc => "split.close_pane.desc" {
            en: "Close the focused pane",
            zh_cn: "关闭当前窗格",
        },
        SplitFocusNextTitle => "split.focus_next.title" {
            en: "Focus Next Pane",
            zh_cn: "聚焦下一个窗格",
        },
        SplitFocusNextDesc => "split.focus_next.desc" {
            en: "Focus the next pane",
            zh_cn: "聚焦下一个窗格",
        },
        SplitFocusPrevTitle => "split.focus_prev.title" {
            en: "Focus Previous Pane",
            zh_cn: "聚焦上一个窗格",
        },
        SplitFocusPrevDesc => "split.focus_prev.desc" {
            en: "Focus the previous pane",
            zh_cn: "聚焦上一个窗格",
        },
        FocusUpTitle => "pawsh.split_panes.focus_up.title" {
            en: "Focus Pane Up",
            zh_cn: "向上聚焦窗格",
        },
        FocusUpDesc => "pawsh.split_panes.focus_up.desc" {
            en: "Focus the pane above",
            zh_cn: "聚焦上方的窗格",
        },
        FocusDownTitle => "pawsh.split_panes.focus_down.title" {
            en: "Focus Pane Down",
            zh_cn: "向下聚焦窗格",
        },
        FocusDownDesc => "pawsh.split_panes.focus_down.desc" {
            en: "Focus the pane below",
            zh_cn: "聚焦下方的窗格",
        },
        FocusLeftTitle => "pawsh.split_panes.focus_left.title" {
            en: "Focus Pane Left",
            zh_cn: "向左聚焦窗格",
        },
        FocusLeftDesc => "pawsh.split_panes.focus_left.desc" {
            en: "Focus the pane to the left",
            zh_cn: "聚焦左侧的窗格",
        },
        FocusRightTitle => "pawsh.split_panes.focus_right.title" {
            en: "Focus Pane Right",
            zh_cn: "向右聚焦窗格",
        },
        FocusRightDesc => "pawsh.split_panes.focus_right.desc" {
            en: "Focus the pane to the right",
            zh_cn: "聚焦右侧的窗格",
        },
        ResizeUpTitle => "pawsh.split_panes.resize_up.title" {
            en: "Resize Pane Up",
            zh_cn: "向上调整窗格大小",
        },
        ResizeUpDesc => "pawsh.split_panes.resize_up.desc" {
            en: "Move divider up",
            zh_cn: "向上移动分隔线",
        },
        ResizeDownTitle => "pawsh.split_panes.resize_down.title" {
            en: "Resize Pane Down",
            zh_cn: "向下调整窗格大小",
        },
        ResizeDownDesc => "pawsh.split_panes.resize_down.desc" {
            en: "Move divider down",
            zh_cn: "向下移动分隔线",
        },
        ResizeLeftTitle => "pawsh.split_panes.resize_left.title" {
            en: "Resize Pane Left",
            zh_cn: "向左调整窗格大小",
        },
        ResizeLeftDesc => "pawsh.split_panes.resize_left.desc" {
            en: "Move divider left",
            zh_cn: "向左移动分隔线",
        },
        ResizeRightTitle => "pawsh.split_panes.resize_right.title" {
            en: "Resize Pane Right",
            zh_cn: "向右调整窗格大小",
        },
        ResizeRightDesc => "pawsh.split_panes.resize_right.desc" {
            en: "Move divider right",
            zh_cn: "向右移动分隔线",
        },
        EqualizeTitle => "pawsh.split_panes.equalize.title" {
            en: "Equalize Panes",
            zh_cn: "均分所有窗格",
        },
        EqualizeDesc => "pawsh.split_panes.equalize.desc" {
            en: "Size all panes evenly",
            zh_cn: "均分所有窗格尺寸",
        },
        SwapNextTitle => "pawsh.split_panes.swap_next.title" {
            en: "Swap with Next Pane",
            zh_cn: "与下一个窗格交换",
        },
        SwapNextDesc => "pawsh.split_panes.swap_next.desc" {
            en: "Swap with the next pane",
            zh_cn: "与下一个窗格交换",
        },
        SwapUpTitle => "pawsh.split_panes.swap_up.title" {
            en: "Swap Pane Up",
            zh_cn: "向上交换窗格",
        },
        SwapUpDesc => "pawsh.split_panes.swap_up.desc" {
            en: "Swap the focused pane with the adjacent pane above",
            zh_cn: "将当前聚焦窗格与上方的相邻窗格互换位置",
        },
        SwapDownTitle => "pawsh.split_panes.swap_down.title" {
            en: "Swap Pane Down",
            zh_cn: "向下交换窗格",
        },
        SwapDownDesc => "pawsh.split_panes.swap_down.desc" {
            en: "Swap the focused pane with the adjacent pane below",
            zh_cn: "将当前聚焦窗格与下方的相邻窗格互换位置",
        },
        SwapLeftTitle => "pawsh.split_panes.swap_left.title" {
            en: "Swap Pane Left",
            zh_cn: "向左交换窗格",
        },
        SwapLeftDesc => "pawsh.split_panes.swap_left.desc" {
            en: "Swap the focused pane with the adjacent pane to the left",
            zh_cn: "将当前聚焦窗格与左侧的相邻窗格互换位置",
        },
        SwapRightTitle => "pawsh.split_panes.swap_right.title" {
            en: "Swap Pane Right",
            zh_cn: "向右交换窗格",
        },
        SwapRightDesc => "pawsh.split_panes.swap_right.desc" {
            en: "Swap the focused pane with the adjacent pane to the right",
            zh_cn: "将当前聚焦窗格与右侧的相邻窗格互换位置",
        },
        BreakToTabTitle => "pawsh.split_panes.break_to_tab.title" {
            en: "Break Pane to Tab",
            zh_cn: "拆分窗格到新标签页",
        },
        BreakToTabDesc => "pawsh.split_panes.break_to_tab.desc" {
            en: "Move the focused pane to a new tab",
            zh_cn: "将当前窗格移至新标签页",
        },
        RotateClockwiseTitle => "pawsh.split_panes.rotate_clockwise.title" {
            en: "Rotate Panes Clockwise",
            zh_cn: "顺时针旋转窗格",
        },
        RotateClockwiseDesc => "pawsh.split_panes.rotate_clockwise.desc" {
            en: "Rotate all split panes in the active tab clockwise",
            zh_cn: "将当前标签页的所有分屏窗格顺时针旋转",
        },
        RotateCounterClockwiseTitle => "pawsh.split_panes.rotate_counter_clockwise.title" {
            en: "Rotate Panes Counter-Clockwise",
            zh_cn: "逆时针旋转窗格",
        },
        RotateCounterClockwiseDesc => "pawsh.split_panes.rotate_counter_clockwise.desc" {
            en: "Rotate all split panes in the active tab counter-clockwise",
            zh_cn: "将当前标签页的所有分屏窗格逆时针旋转",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = SplitPanesKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = SplitPanesKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = SplitPanesCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SplitPanesCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_panes_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(SplitPanesKey);
        pawsh_core::assert_catalog_valid!(SplitPanesCmdKey);
    }
}
