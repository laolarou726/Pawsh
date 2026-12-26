//! Synchronization bridge between Pawsh's decoupled [`ComponentTheme`] +
//! [`pawsh_motion::MotionPolicy`] and `gpui-kit`'s global [`gpui_kit::component::Theme`].

use crate::tokens::{ComponentTheme, Tone};
use gpui_kit::base::Spring;
use gpui_kit::component::{Theme as KitTheme, ThemeMode};
use gpui_kit::{App, px, transparent_black};
use pawsh_motion::MotionPolicy;
use std::time::Duration;

/// Ensures `gpui-kit` global state (including [`KitTheme`]) is initialized.
///
/// Production apps call `gpui_kit::init(cx)` once during startup; this guard allows
/// standalone component unit tests that open headless windows directly to render
/// `gpui-component` widgets without panicking on a missing theme global.
#[inline]
pub fn ensure_kit_theme_initialized(cx: &mut App) {
    if !cx.has_global::<KitTheme>() {
        gpui_kit::init(cx);
    }
}

/// Computes `(duration_fast, duration_normal, duration_slow)` for `gpui-kit`'s `MotionTokens`
/// from a Pawsh [`MotionPolicy`]. Returns all-zero durations when springs/control transitions
/// are disabled (`LowEnd`, `Minimal`, `Off`, or OS reduced motion).
#[inline]
fn kit_motion_durations(policy: MotionPolicy) -> (Duration, Duration, Duration) {
    if policy.enabled && policy.control_transitions && policy.allows_springs() {
        (
            policy.fast_duration,
            policy.normal_duration,
            policy.panel_duration,
        )
    } else {
        (Duration::ZERO, Duration::ZERO, Duration::ZERO)
    }
}

/// Applies the active [`MotionPolicy`] to `gpui-kit`'s global [`KitTheme::motion`] tokens.
///
/// Ensures `LowEnd`, `Minimal`, and `Off` presets disable component spring/control
/// animations cleanly so they schedule zero animation frames.
pub fn sync_kit_motion(policy: MotionPolicy, cx: &mut App) {
    ensure_kit_theme_initialized(cx);
    let (desired_fast, desired_normal, desired_slow) = kit_motion_durations(policy);
    let current = &KitTheme::global(cx).motion;
    if current.duration_fast == desired_fast && current.duration_normal == desired_normal {
        return;
    }

    let theme = KitTheme::global_mut(cx);
    theme.motion.duration_fast = desired_fast;
    theme.motion.duration_normal = desired_normal;
    theme.motion.duration_slow = desired_slow;
    theme.motion.spring_control = Spring::new(desired_normal);
    theme.motion.spring_move = Spring::new(desired_slow)
        .with_damping(0.85)
        .with_epsilon(0.1);
}

/// Writes [`ComponentTheme`] tokens and optional [`MotionPolicy`] into an already-borrowed
/// [`KitTheme`]. Caller must ensure `theme.mode` already matches `ct.is_light` so
/// `KitTheme::edit` does not overwrite these colors with a default theme reload.
pub fn apply_component_theme_to_kit(
    theme: &mut KitTheme,
    ct: &ComponentTheme,
    policy: Option<MotionPolicy>,
) {
    let scale = ct.scale();
    theme.font_size = scale.rem_size();
    theme.mono_font_size = scale.to_px(13.0);
    theme.radius = scale.to_px(ct.radius_sm);
    theme.radius_lg = scale.to_px(ct.radius_md);
    theme.window_radius = px(0.0);
    theme.shadow = !ct.high_contrast && ct.shadow_alpha > 0.0;
    theme.focus_ring = true;

    let c = &mut theme.colors;
    c.background = ct.bg;
    c.foreground = ct.text;
    c.muted = ct.pill_bg;
    c.muted_foreground = ct.text_muted;
    c.border = ct.border_subtle;
    c.ring = ct.focus_ring;
    c.input = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    c.caret = ct.accent;
    c.selection = ct.accent_subtle;

    c.accent = ct.control_hover;
    c.accent_foreground = ct.text;

    c.primary = ct.accent;
    c.primary_hover = ct.accent_hover();
    c.primary_active = ct.accent_pressed();
    c.primary_foreground = ct.accent_fg;

    c.secondary = ct.control_bg;
    c.secondary_hover = ct.control_hover;
    c.secondary_active = ct.control_active;
    c.secondary_foreground = ct.text;

    c.button = ct.control_bg;
    c.button_hover = ct.control_hover;
    c.button_active = ct.control_active;
    c.button_foreground = ct.text;

    c.button_primary = ct.accent;
    c.button_primary_hover = ct.accent_hover();
    c.button_primary_active = ct.accent_pressed();
    c.button_primary_foreground = ct.accent_fg;

    c.button_secondary = ct.control_bg;
    c.button_secondary_hover = ct.control_hover;
    c.button_secondary_active = ct.control_active;
    c.button_secondary_foreground = ct.text;

    c.danger = ct.danger;
    c.danger_foreground = ct.solid_tone_fg(Tone::Danger);
    c.danger_hover = ct.danger;
    c.danger_active = ct.danger;
    c.button_danger = ct.danger;
    c.button_danger_foreground = ct.solid_tone_fg(Tone::Danger);
    c.button_danger_hover = ct.danger;
    c.button_danger_active = ct.danger;

    c.success = ct.success;
    c.success_foreground = ct.solid_tone_fg(Tone::Success);
    c.success_hover = ct.success;
    c.success_active = ct.success;
    c.button_success = ct.success;
    c.button_success_foreground = ct.solid_tone_fg(Tone::Success);

    c.warning = ct.warning;
    c.warning_foreground = ct.solid_tone_fg(Tone::Warning);
    c.warning_hover = ct.warning;
    c.warning_active = ct.warning;
    c.button_warning = ct.warning;
    c.button_warning_foreground = ct.solid_tone_fg(Tone::Warning);

    c.info = ct.accent;
    c.info_foreground = ct.accent_fg;
    c.info_hover = ct.accent_hover();
    c.info_active = ct.accent_pressed();
    c.button_info = ct.accent;
    c.button_info_foreground = ct.accent_fg;

    c.popover = ct.popover_bg;
    c.popover_foreground = ct.text;
    c.overlay = ct.scrim;

    c.group_box = ct.surface;
    c.group_box_foreground = ct.text;
    c.accordion = transparent_black();

    c.sidebar = ct.surface;
    c.sidebar_foreground = ct.text;
    c.sidebar_border = ct.border_divider;
    c.sidebar_accent = ct.control_hover;
    c.sidebar_accent_foreground = ct.text;
    c.sidebar_primary = ct.accent;
    c.sidebar_primary_foreground = ct.accent_fg;

    c.switch = ct.track_off_bg();
    c.switch_thumb = if ct.high_contrast {
        ct.accent_fg
    } else {
        gpui_kit::rgba(0xFFFFFFFF).into()
    };

    c.slider_bar = ct.accent;
    c.slider_thumb = gpui_kit::rgba(0xFFFFFFFF).into();

    c.progress_bar = ct.accent;

    c.tab = transparent_black();
    c.tab_active = ct.elevated;
    c.tab_active_foreground = ct.text;
    c.tab_foreground = ct.text_muted;
    c.tab_bar = ct.surface;
    c.tab_bar_segmented = ct.pill_bg;

    c.list = ct.surface;
    c.list_active = ct.accent_subtle;
    c.list_active_border = ct.accent;
    c.list_hover = ct.control_hover;
    c.list_highlight_foreground = ct.text;

    if let Some(p) = policy {
        let (fast, normal, slow) = kit_motion_durations(p);
        theme.motion.duration_fast = fast;
        theme.motion.duration_normal = normal;
        theme.motion.duration_slow = slow;
        theme.motion.spring_control = Spring::new(normal);
        theme.motion.spring_move = Spring::new(slow).with_damping(0.85).with_epsilon(0.1);
    }
}

/// Synchronizes `gpui-kit`'s global [`KitTheme`] colors, radii, shadow, and motion tokens
/// from a Pawsh [`ComponentTheme`] and optional [`MotionPolicy`].
///
/// Switches [`ThemeMode`] first via [`KitTheme::change`] so `KitTheme::update` does not
/// reload the default theme over Pawsh's colors.
pub fn sync_kit_theme_from_component_theme(
    ct: &ComponentTheme,
    policy: Option<MotionPolicy>,
    cx: &mut App,
) {
    ensure_kit_theme_initialized(cx);
    let target_mode = if ct.is_light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if KitTheme::global(cx).mode != target_mode {
        KitTheme::change(target_mode, None, cx);
    }
    KitTheme::update(cx, |theme| {
        apply_component_theme_to_kit(theme, ct, policy);
    });
}
