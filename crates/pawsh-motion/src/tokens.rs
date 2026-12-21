//! Semantic motion duration and travel-distance tokens.

use std::time::Duration;

/// Canonical baseline motion timing and spatial travel tokens (before preset/scale multipliers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionTokens {
    /// Tactile micro-interactions (hover tints, active press detents, focus rings).
    pub micro: Duration,
    /// Hover color fade-in duration (snappy pointer acknowledgment).
    pub hover_enter: Duration,
    /// Hover color fade-out duration (smooth trailing release).
    pub hover_exit: Duration,
    /// Snappy control state changes (switches, checkboxes, tabs, segmented pills).
    pub fast: Duration,
    /// Standard component reveals and cards.
    pub normal: Duration,
    /// Directional page/step switches (OOBE steps, Settings categories).
    pub page: Duration,
    /// Modal dialog entrance duration.
    pub modal: Duration,
    /// Modal dialog exit duration (snappier than enter).
    pub modal_exit: Duration,
    /// Floating popover entrance duration.
    pub popover: Duration,
    /// Floating popover exit duration.
    pub popover_exit: Duration,
    /// Docked sidebar / right-drawer glide duration.
    pub panel: Duration,
    /// Toast / notification entrance duration.
    pub toast: Duration,
    /// Toast / notification exit duration.
    pub toast_exit: Duration,
    /// Per-item stagger increment for cascading child entrances.
    pub stagger_step: Duration,
    /// Hard cap on total stagger delay so long lists never feel sluggish.
    pub stagger_max: Duration,
    /// Subtle micro-offset (px) for tooltips and small badges.
    pub slide_xs: f32,
    /// Small offset (px) for popovers and tab pills.
    pub slide_sm: f32,
    /// Medium offset (px) for modals, toasts, and Settings category switches.
    pub slide_md: f32,
    /// Directional travel distance (px) for OOBE and full-page transitions.
    pub slide_page: f32,
}

impl MotionTokens {
    /// Default desktop motion token ramp tuned for crisp, low-latency responsiveness.
    pub const DEFAULT: Self = Self {
        micro: Duration::from_millis(90),
        hover_enter: Duration::from_millis(120),
        hover_exit: Duration::from_millis(165),
        fast: Duration::from_millis(140),
        normal: Duration::from_millis(200),
        page: Duration::from_millis(260),
        modal: Duration::from_millis(210),
        modal_exit: Duration::from_millis(145),
        popover: Duration::from_millis(140),
        popover_exit: Duration::from_millis(100),
        panel: Duration::from_millis(210),
        toast: Duration::from_millis(180),
        toast_exit: Duration::from_millis(130),
        stagger_step: Duration::from_millis(28),
        stagger_max: Duration::from_millis(150),
        slide_xs: 4.0,
        slide_sm: 8.0,
        slide_md: 14.0,
        slide_page: 28.0,
    };
}

impl Default for MotionTokens {
    #[inline]
    fn default() -> Self {
        Self::DEFAULT
    }
}
