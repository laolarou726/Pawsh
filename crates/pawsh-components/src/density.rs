//! Single source of truth for Pawsh UI density (`Comfortable` vs `Compact`) via precomputed
//! `const` token tables (`DensityMetrics::COMFORTABLE` / `DensityMetrics::COMPACT`).
//!
//! All values are authored in `100%`-scale logical design units intended for [`crate::ui_rem`]
//! so UI density and [`crate::UiScale`] compose orthogonally with zero per-widget `if compact`
//! branching. Zero coupling to `pawsh-core`, `pawsh-config`, or `pawsh-plugin-api`.

use crate::tokens::ControlSize;

/// Overall UI spacing density mode (`Comfortable` vs `Compact`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DensityMode {
    /// Standard spacious chrome, row, and control padding (default).
    #[default]
    Comfortable,
    /// Tighter high-density spacing for maximum terminal viewport area.
    Compact,
}

impl DensityMode {
    /// Returns `true` when compact high-density spacing is active.
    #[inline]
    #[must_use]
    pub const fn is_compact(self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Converts a boolean `compact` flag into a typed [`DensityMode`].
    #[inline]
    #[must_use]
    pub const fn from_compact(compact: bool) -> Self {
        if compact {
            Self::Compact
        } else {
            Self::Comfortable
        }
    }

    /// Returns the precomputed [`DensityMetrics`] preset table for this density mode.
    #[inline]
    #[must_use]
    pub const fn metrics(self) -> DensityMetrics {
        DensityMetrics::for_mode(self)
    }
}

/// Per-[`ControlSize`] geometry tokens for a single [`DensityMode`] tier (`100%`-scale design units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlMetrics {
    /// Outer control height (buttons, inputs, chips, segmented tracks, icon buttons).
    pub height: f32,
    /// Horizontal inner padding for [`crate::Button`] and [`crate::SplitButton`].
    pub padding_x: f32,
    /// Horizontal inner padding for [`crate::Chip`].
    pub chip_padding_x: f32,
    /// Horizontal per-segment padding for content-hugging [`crate::SegmentedControl`].
    pub segmented_padding_x: f32,
    /// Horizontal inner padding for [`crate::TextInput`] / [`crate::SearchInput`] / [`crate::SecretInput`].
    pub input_padding_x: f32,
    /// Corner radius aligned to both [`ControlSize`] and active [`DensityMode`].
    pub radius: f32,
    /// Inline clear icon-button box size inside [`crate::TextInput`].
    pub clear_box: f32,
}

/// Complete, precomputed UI density token sheet stored directly on [`crate::ComponentTheme::metrics`].
///
/// Every measurement is in `100%`-scale design units for [`crate::ui_rem`] so call sites read
/// semantic tokens (`theme.metrics.row_pad_y`, `theme.metrics.modal_body_px`, etc.) with zero
/// `if compact { ... } else { ... }` branching.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensityMetrics {
    pub mode: DensityMode,

    // Corner radii (single source of truth; synced to ComponentTheme::radius_* by with_density)
    pub radius_xs: f32,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,

    // Per-ControlSize table indexed by ControlSize (Xs=0, Sm=1, Md=2, Lg=3)
    pub controls: [ControlMetrics; 4],

    // Control spacing
    pub segmented_full_pad_x: f32,
    pub input_gap: f32,

    // Containers & Cards
    pub card_pad: f32,
    pub container_scale: f32,
    pub card_check_box: f32,
    pub card_check_icon: f32,

    // Settings / Toggle Rows & Groups (unified: divider inset == indent rail left == row_pad_x)
    pub row_pad_x: f32,
    pub row_pad_y: f32,
    pub row_indent_pl: f32,
    pub row_gap_h: f32,
    pub row_gap_stacked: f32,
    pub section_header_pt: f32,
    pub form_field_gap: f32,

    // Navigation Rail (NavGroupHeader, NavRailItem)
    pub nav_header_px: f32,
    pub nav_header_pt: f32,
    pub nav_header_pb: f32,
    pub nav_item_h: f32,
    pub nav_item_bar_h: f32,
    pub nav_item_pl: f32,
    pub nav_item_pr: f32,
    pub nav_item_gap: f32,

    // TabPill internals
    pub tab_pill_px: f32,
    pub tab_pill_gap: f32,

    // ListRow
    pub list_row_px: f32,
    pub list_row_py: f32,
    pub list_row_text_gap: f32,
    pub list_row_title_font: f32,
    pub list_row_icon: f32,
    pub list_row_icon_alpha: f32,
    pub list_row_sub_alpha: f32,

    // Overlays (Modal header + body + footer & Popover)
    pub modal_header_px: f32,
    pub modal_header_py: f32,
    pub modal_body_px: f32,
    pub modal_body_py: f32,
    pub modal_body_gap: f32,
    pub modal_footer_px: f32,
    pub modal_footer_py: f32,
    pub modal_close_box: f32,
    pub popover_pad: f32,
    pub popover_gap: f32,

    // Settings modal & page chrome (all for ui_rem)
    pub settings_header_px: f32,
    pub settings_header_py: f32,
    pub settings_footer_pad: f32,
    pub settings_page_hdr_pb: f32,
    pub settings_page_hdr_mb: f32,
    pub settings_content_py: f32,

    // Sidebars & accessory toolbars
    pub sidebar_default_w: f32,
    pub sidebar_header_h: f32,
    pub sidebar_row_py: f32,
    pub accessory_bar_h: f32,
    pub desktop_toolbar_h: f32,
    pub desktop_toolbar_btn: f32,
}

impl Default for DensityMetrics {
    #[inline]
    fn default() -> Self {
        Self::COMFORTABLE
    }
}

impl DensityMetrics {
    /// Precomputed token table for [`DensityMode::Comfortable`] (default).
    pub const COMFORTABLE: Self = Self {
        mode: DensityMode::Comfortable,

        radius_xs: 4.0,
        radius_sm: 6.0,
        radius_md: 8.0,
        radius_lg: 12.0,

        controls: [
            // ControlSize::Xs
            ControlMetrics {
                height: 22.0,
                padding_x: 6.0,
                chip_padding_x: 6.5,
                segmented_padding_x: 8.0,
                input_padding_x: 7.0,
                radius: 5.0,
                clear_box: 16.0,
            },
            // ControlSize::Sm
            ControlMetrics {
                height: 26.0,
                padding_x: 9.0,
                chip_padding_x: 8.0,
                segmented_padding_x: 10.0,
                input_padding_x: 8.0,
                radius: 6.0,
                clear_box: 18.0,
            },
            // ControlSize::Md
            ControlMetrics {
                height: 30.0,
                padding_x: 12.0,
                chip_padding_x: 10.0,
                segmented_padding_x: 12.0,
                input_padding_x: 9.0,
                radius: 7.0,
                clear_box: 18.0,
            },
            // ControlSize::Lg
            ControlMetrics {
                height: 34.0,
                padding_x: 16.0,
                chip_padding_x: 12.0,
                segmented_padding_x: 14.0,
                input_padding_x: 11.0,
                radius: 8.0,
                clear_box: 20.0,
            },
        ],

        segmented_full_pad_x: 8.0,
        input_gap: 7.0,

        card_pad: 12.0,
        container_scale: 1.0,
        card_check_box: 18.0,
        card_check_icon: 11.0,

        row_pad_x: 12.0,
        row_pad_y: 9.0,
        row_indent_pl: 26.0,
        row_gap_h: 14.0,
        row_gap_stacked: 8.0,
        section_header_pt: 4.0,
        form_field_gap: 4.0,

        nav_header_px: 10.0,
        nav_header_pt: 8.0,
        nav_header_pb: 3.0,
        nav_item_h: 30.0,
        nav_item_bar_h: 16.0,
        nav_item_pl: 11.0,
        nav_item_pr: 8.0,
        nav_item_gap: 8.0,

        tab_pill_px: 9.0,
        tab_pill_gap: 6.0,

        list_row_px: 9.0,
        list_row_py: 7.0,
        list_row_text_gap: 1.5,
        list_row_title_font: 12.5,
        list_row_icon: 14.0,
        list_row_icon_alpha: 1.0,
        list_row_sub_alpha: 1.0,

        modal_header_px: 16.0,
        modal_header_py: 12.0,
        modal_body_px: 16.0,
        modal_body_py: 14.0,
        modal_body_gap: 10.0,
        modal_footer_px: 16.0,
        modal_footer_py: 12.0,
        modal_close_box: 24.0,
        popover_pad: 10.0,
        popover_gap: 6.0,

        settings_header_px: 18.0,
        settings_header_py: 10.0,
        settings_footer_pad: 8.0,
        settings_page_hdr_pb: 10.0,
        settings_page_hdr_mb: 14.0,
        settings_content_py: 18.0,

        sidebar_default_w: 264.0,
        sidebar_header_h: 40.0,
        sidebar_row_py: 5.0,
        accessory_bar_h: 28.0,
        desktop_toolbar_h: 32.0,
        desktop_toolbar_btn: 24.0,
    };

    /// Precomputed token table for [`DensityMode::Compact`].
    pub const COMPACT: Self = Self {
        mode: DensityMode::Compact,

        radius_xs: 3.0,
        radius_sm: 5.0,
        radius_md: 6.0,
        radius_lg: 10.0,

        controls: [
            // ControlSize::Xs
            ControlMetrics {
                height: 19.0,
                padding_x: 5.0,
                chip_padding_x: 5.0,
                segmented_padding_x: 6.0,
                input_padding_x: 6.0,
                radius: 4.0,
                clear_box: 14.0,
            },
            // ControlSize::Sm
            ControlMetrics {
                height: 22.0,
                padding_x: 7.0,
                chip_padding_x: 6.5,
                segmented_padding_x: 8.0,
                input_padding_x: 7.0,
                radius: 5.0,
                clear_box: 16.0,
            },
            // ControlSize::Md
            ControlMetrics {
                height: 26.0,
                padding_x: 10.0,
                chip_padding_x: 8.5,
                segmented_padding_x: 10.0,
                input_padding_x: 8.0,
                radius: 6.0,
                clear_box: 16.0,
            },
            // ControlSize::Lg
            ControlMetrics {
                height: 30.0,
                padding_x: 13.0,
                chip_padding_x: 10.5,
                segmented_padding_x: 12.0,
                input_padding_x: 9.0,
                radius: 7.0,
                clear_box: 18.0,
            },
        ],

        segmented_full_pad_x: 6.0,
        input_gap: 6.0,

        card_pad: 9.0,
        container_scale: 0.75,
        card_check_box: 16.0,
        card_check_icon: 10.0,

        row_pad_x: 10.0,
        row_pad_y: 6.0,
        row_indent_pl: 22.0,
        row_gap_h: 10.0,
        row_gap_stacked: 5.0,
        section_header_pt: 2.0,
        form_field_gap: 3.0,

        nav_header_px: 8.0,
        nav_header_pt: 5.0,
        nav_header_pb: 2.0,
        nav_item_h: 26.0,
        nav_item_bar_h: 14.0,
        nav_item_pl: 9.0,
        nav_item_pr: 6.0,
        nav_item_gap: 6.0,

        tab_pill_px: 7.0,
        tab_pill_gap: 4.5,

        list_row_px: 8.0,
        list_row_py: 4.5,
        list_row_text_gap: 1.0,
        list_row_title_font: 12.0,
        list_row_icon: 13.5,
        list_row_icon_alpha: 0.82,
        list_row_sub_alpha: 0.76,

        modal_header_px: 12.0,
        modal_header_py: 8.0,
        modal_body_px: 12.0,
        modal_body_py: 10.0,
        modal_body_gap: 7.0,
        modal_footer_px: 12.0,
        modal_footer_py: 8.0,
        modal_close_box: 22.0,
        popover_pad: 7.5,
        popover_gap: 4.0,

        settings_header_px: 14.0,
        settings_header_py: 7.0,
        settings_footer_pad: 6.0,
        settings_page_hdr_pb: 7.0,
        settings_page_hdr_mb: 10.0,
        settings_content_py: 12.0,

        sidebar_default_w: 224.0,
        sidebar_header_h: 34.0,
        sidebar_row_py: 3.5,
        accessory_bar_h: 24.0,
        desktop_toolbar_h: 28.0,
        desktop_toolbar_btn: 20.0,
    };

    /// Resolves the precomputed token table for `mode`.
    #[inline]
    #[must_use]
    pub const fn for_mode(mode: DensityMode) -> Self {
        match mode {
            DensityMode::Comfortable => Self::COMFORTABLE,
            DensityMode::Compact => Self::COMPACT,
        }
    }

    /// Resolves the precomputed token table from a boolean `compact` flag.
    #[inline]
    #[must_use]
    pub const fn for_compact(compact: bool) -> &'static Self {
        if compact {
            &Self::COMPACT
        } else {
            &Self::COMFORTABLE
        }
    }

    /// Returns the O(1) precomputed [`ControlMetrics`] for `size`.
    #[inline]
    #[must_use]
    pub const fn control(&self, size: ControlSize) -> ControlMetrics {
        let idx = match size {
            ControlSize::Xs => 0,
            ControlSize::Sm => 1,
            ControlSize::Md => 2,
            ControlSize::Lg => 3,
        };
        self.controls[idx]
    }

    /// Scales a caller-supplied custom container padding value using [`Self::container_scale`],
    /// preserving `custom_px` unchanged in Comfortable mode and clamping at `floor_px.min(custom_px)`
    /// in Compact mode (so explicit `0.0` padding stays `0.0`).
    #[inline]
    #[must_use]
    pub fn scale_custom_pad(&self, custom_px: f32, floor_px: f32) -> f32 {
        let base = if custom_px.is_finite() {
            custom_px.max(0.0)
        } else {
            0.0
        };
        if self.mode.is_compact() {
            (base * self.container_scale).max(floor_px.max(0.0).min(base))
        } else {
            base
        }
    }

    /// Scales a caller-supplied custom container gap using [`Self::container_scale`], preserving
    /// `custom_px` unchanged in Comfortable mode and clamping at `floor_px.min(custom_px)` in
    /// Compact mode.
    #[inline]
    #[must_use]
    pub fn scale_custom_gap(&self, custom_px: f32, floor_px: f32) -> f32 {
        let base = if custom_px.is_finite() {
            custom_px.max(0.0)
        } else {
            0.0
        };
        if self.mode.is_compact() {
            (base * self.container_scale).max(floor_px.max(0.0).min(base))
        } else {
            base
        }
    }
}
