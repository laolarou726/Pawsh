//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.split_panes`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.split_panes` (`split_panes.*`).
    pub catalog SplitPanesKey (namespace = "split_panes", catalog = "split_panes") {
        Zoomed => "zoomed",
        Terminal => "terminal",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.split_panes` (`cmd.*`).
    pub catalog SplitPanesCmdKey (namespace = "cmd", catalog = "cmd") {
        SplitRightTitle => "split.right.title",
        SplitRightDesc => "split.right.desc",
        SplitDownTitle => "split.down.title",
        SplitDownDesc => "split.down.desc",
        SplitToggleZoomTitle => "split.toggle_zoom.title",
        SplitToggleZoomDesc => "split.toggle_zoom.desc",
        SplitClosePaneTitle => "split.close_pane.title",
        SplitClosePaneDesc => "split.close_pane.desc",
        SplitFocusNextTitle => "split.focus_next.title",
        SplitFocusNextDesc => "split.focus_next.desc",
        SplitFocusPrevTitle => "split.focus_prev.title",
        SplitFocusPrevDesc => "split.focus_prev.desc",
        FocusUpTitle => "pawsh.split_panes.focus_up.title",
        FocusUpDesc => "pawsh.split_panes.focus_up.desc",
        FocusDownTitle => "pawsh.split_panes.focus_down.title",
        FocusDownDesc => "pawsh.split_panes.focus_down.desc",
        FocusLeftTitle => "pawsh.split_panes.focus_left.title",
        FocusLeftDesc => "pawsh.split_panes.focus_left.desc",
        FocusRightTitle => "pawsh.split_panes.focus_right.title",
        FocusRightDesc => "pawsh.split_panes.focus_right.desc",
        ResizeUpTitle => "pawsh.split_panes.resize_up.title",
        ResizeUpDesc => "pawsh.split_panes.resize_up.desc",
        ResizeDownTitle => "pawsh.split_panes.resize_down.title",
        ResizeDownDesc => "pawsh.split_panes.resize_down.desc",
        ResizeLeftTitle => "pawsh.split_panes.resize_left.title",
        ResizeLeftDesc => "pawsh.split_panes.resize_left.desc",
        ResizeRightTitle => "pawsh.split_panes.resize_right.title",
        ResizeRightDesc => "pawsh.split_panes.resize_right.desc",
        EqualizeTitle => "pawsh.split_panes.equalize.title",
        EqualizeDesc => "pawsh.split_panes.equalize.desc",
        SwapNextTitle => "pawsh.split_panes.swap_next.title",
        SwapNextDesc => "pawsh.split_panes.swap_next.desc",
        SwapUpTitle => "pawsh.split_panes.swap_up.title",
        SwapUpDesc => "pawsh.split_panes.swap_up.desc",
        SwapDownTitle => "pawsh.split_panes.swap_down.title",
        SwapDownDesc => "pawsh.split_panes.swap_down.desc",
        SwapLeftTitle => "pawsh.split_panes.swap_left.title",
        SwapLeftDesc => "pawsh.split_panes.swap_left.desc",
        SwapRightTitle => "pawsh.split_panes.swap_right.title",
        SwapRightDesc => "pawsh.split_panes.swap_right.desc",
        BreakToTabTitle => "pawsh.split_panes.break_to_tab.title",
        BreakToTabDesc => "pawsh.split_panes.break_to_tab.desc",
        RotateClockwiseTitle => "pawsh.split_panes.rotate_clockwise.title",
        RotateClockwiseDesc => "pawsh.split_panes.rotate_clockwise.desc",
        RotateCounterClockwiseTitle => "pawsh.split_panes.rotate_counter_clockwise.title",
        RotateCounterClockwiseDesc => "pawsh.split_panes.rotate_counter_clockwise.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = SplitPanesKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = SplitPanesKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = SplitPanesCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SplitPanesCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(SplitPanesKey::BUNDLES, SplitPanesCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_panes_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(SplitPanesKey);
        pawsh_core::assert_catalog_valid!(SplitPanesCmdKey);
    }
}
