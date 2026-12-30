//! Standalone, reusable GPUI 0.3 UI component library (`pawsh-components`) built on `gpui-kit`
//! and `gpui-component`.
//!
//! Zero application or domain coupling — depends strictly on `gpui-kit` and `pawsh-motion`.
//! Every component consumes explicit [`ComponentTheme`] design tokens and automatically adapts
//! to the active [`pawsh_motion::MotionPolicy`] (via [`pawsh_motion::MotionPolicy::from_cx`] or
//! per-component `.motion(policy)` overrides), degrading cleanly across `Ultra`, `Balanced`,
//! `LowEnd`, `Minimal`, and `Off` / OS reduced-motion profiles.

pub mod a11y;
pub mod acrylic;
pub mod button;
pub mod density;
pub mod form;
pub mod icon;
pub mod input;
pub mod kit_theme;
pub mod navigation;
pub mod overlay;
pub mod path_input;
pub mod scale;
pub mod segmented;
pub mod slider;
pub mod surface;
pub mod toggle;
pub mod tokens;
pub mod virtual_list;

pub use a11y::{
    A11yProps, ComponentA11yRole, FocusRingStyle, FocusableControl, MIN_FOCUS_RING_CONTRAST,
    MIN_HC_FOCUS_RING_CONTRAST, RovingDirection, RovingKeyHandler, RovingOrientation,
    apply_focus_ring, apply_focus_ring_on_surface, apply_group_row_inset_focus_ring,
    apply_inset_focus_ring, apply_outline_focus_ring, apply_outline_focus_ring_with_gap,
    default_clear_label, default_close_label, focus_ring_inset_overlay,
    focus_ring_inset_overlay_for_group_row, focus_ring_overlay, focus_ring_overlay_with_gap,
    focus_ring_style, hsla_contrast_ratio, is_activation_key, is_escape_key,
    resolve_focus_ring_color, resolve_outline_focus_ring_color, roving_direction_for_key,
    step_roving_index,
};
pub use acrylic::{
    AcrylicBackdrop, AcrylicPaintPlan, AcrylicSurfaceKind, BackdropBlurLayer, BackdropQualityTier,
    WindowBackdropBlurMap, acrylic_noise_image, build_blurred_backdrop_image,
    build_blurred_backdrop_image_padded, build_vibrant_backdrop_image_padded,
};
pub use button::{Button, ButtonVariant, Chip, IconButton, SplitButton};
pub use density::{ControlMetrics, DensityMetrics, DensityMode};
pub use form::{FormField, FormKeyAction, FormKeyDispatch, labeled_field, labeled_input};
pub use gpui_kit::component::input::{
    Input as KitInput, InputEvent as KitInputEvent, InputState as KitInputState,
};
pub use gpui_kit::component::slider::{
    Slider as KitSlider, SliderEvent as KitSliderEvent, SliderState as KitSliderState,
};
pub use gpui_kit::component::tab::{Tab as KitTab, TabBar as KitTabBar};
pub use icon::{Icon, IconSource, render_svg_icon, render_svg_icon_hoverable};
pub use input::{
    SearchInput, SecretInput, TextEditOutcome, TextEditState, TextInput, TextSelectionHandler,
    begin_window_ime_caret_frame, clamp_ime_rect_to_clip, clear_window_ime_caret_in_frame,
    clear_window_ime_caret_state, compute_multiline_ime_caret_bounds,
    compute_text_input_ime_caret_bounds, finish_window_ime_caret_frame,
    focused_text_input_ime_rect, next_text_input_focus_seq, report_focused_text_input_ime_rect,
    set_window_ime_caret_capture_enabled, word_range_at,
};
pub use kit_theme::{
    apply_component_theme_to_kit, ensure_kit_theme_initialized, sync_kit_motion,
    sync_kit_theme_from_component_theme,
};
pub use navigation::{
    BreadcrumbBar, IndexClickHandler, NavGroupHeader, NavRailColors, NavRailItem, StepDots,
    StepItem, Stepper, TabPill, TabPillColors, resolve_nav_rail_colors, resolve_tab_pill_colors,
};
pub use overlay::{
    CollapsibleSection, DrawerContainer, DrawerDock, ListRow, Modal, Popover, Toast, Tooltip,
    TooltipView,
};
pub use path_input::{PathInputRow, PathPickerMode};
pub use scale::{AnchoredOverlayRect, BASE_UI_REM_PX, UiScale, ViewportScaleMetrics, ui_rem};
pub use segmented::{
    SegmentChangeHandler, SegmentedColors, SegmentedControl, SegmentedItem, SegmentedOption,
    SegmentedOptionColors, SegmentedPillStyle, resolve_segmented_colors,
    resolve_segmented_option_colors,
};
pub use slider::{
    GradientSlider, NumericStepper, SLIDER_THUMB_HIT_SLOP_PX, Slider, SliderPickHandler,
    normalized_slider_position, slider_hit_bounds,
};
pub use surface::{
    Badge, Banner, Callout, Card, CardRow, Divider, EmptyState, GroupRowPosition, ProgressBar,
    SectionHeader, SelectableCard, SettingRow, SettingsGroup, SettingsNavRow, StatusDot,
    SwatchPill,
};
pub use toggle::{Checkbox, Switch, ToggleRow};
pub use tokens::{
    ClickHandler, ComponentTheme, ControlSize, Elevation, Tone, WhenExt, composite_hsla_over,
    contrast_fg_for, hsla_relative_luminance, overlay_shadow, scale_hsla_alpha,
};
pub use virtual_list::{
    DEFAULT_DYNAMIC_LIST_OVERDRAW_PX, DEFAULT_VIRTUAL_OVERSCAN, DynamicList, PrefixHeights,
    VirtualList, VirtualScrollHandle, compute_dynamic_list_scroll_bounds,
    compute_scroll_target_top, compute_uniform_ranges, compute_uniform_total_height,
    virtual_row_id,
};

#[cfg(test)]
mod tests;
