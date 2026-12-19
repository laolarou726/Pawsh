//! Flagship native frosted-glass Preferences & Live Theme Studio (`420px` slide-over panel)
//! and animated status-bar quick popovers.
//!
//! Covers four live-updating tabs:
//! - **Themes**: Clean 2-column preset cards with color swatch strips, SVG checkmarks, and inline actions.
//! - **Colors**: Inline Hex / RGB / HSL editor with sleek continuous sliders + borderless token lists & 16-color ANSI palette.
//! - **Acrylic**: Segmented backdrop selector, continuous opacity sliders, terminal padding, and appearance switches.
//! - **Terminal**: Ordered Multi-Font Fallback Chain editor (Icon → English → CJK) + typography, cursor & scrollback controls.

pub mod acrylic_tab;
pub mod color_math;
pub mod colors_tab;
pub mod popovers;
pub mod state;
pub mod terminal_tab;
pub mod themes_tab;
mod widgets;

pub use color_math::{
    HslColor, contrast_ratio, curated_swatches, hsl_to_rgb, parse_hex_lenient, rgb_to_hsl,
    wcag_grade,
};
pub use popovers::{render_acrylic_popover, render_theme_popover};
pub use state::{
    ColorSliderMode, ColorSlotId, SettingsAction, SettingsCallback, SettingsInputFocus,
    SettingsTab, SettingsUiState, StatusPopover, ThemeFilter,
};

use crate::icons::{ICON_TOOLBAR, IconName};
use crate::motion::{DURATION_FAST, animate_fade_in};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use pawsh_config::{AppConfig, ThemeRegistry};
use widgets::{overlay_shadow, quiet_icon_button, segmented_option};

/// Width of the right-docked frosted glass Settings slide-over panel (`docs/design-spec.md` §3.1).
pub const SETTINGS_PANEL_WIDTH: f32 = 420.0;

/// Renders the right-docked `420px` frosted glass Preferences slide-over panel.
///
/// Positioned between the custom titlebar (`38px`) and bottom status bar (`26px`) so live
/// edits to theme tokens, ANSI colors, acrylic opacity, and multi-font fallback chains
/// preview immediately on the visible terminal canvas to the left.
pub fn render_settings_panel(
    ui: &SettingsUiState,
    config: &AppConfig,
    registry: &ThemeRegistry,
    theme: &ResolvedTheme,
    on_action: SettingsCallback,
) -> impl IntoElement {
    // Clean, quiet header: Title + active theme subtitle + single crisp 16px SVG Close button
    let origin = if theme.theme.builtin {
        "Built-in"
    } else {
        "Custom"
    };
    let header = div()
        .w_full()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(10.0))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child("Preferences"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(format!("{} · {origin}", theme.theme.name)),
                ),
        )
        .child(quiet_icon_button(
            "settings-panel-close",
            IconName::Close,
            ICON_TOOLBAR,
            28.0,
            false,
            theme,
            SettingsAction::Close,
            &on_action,
        ));

    // Quiet 4-tab segmented navigation strip with crisp 14px SVG icons
    let tab_items = [
        (SettingsTab::Themes, IconName::Palette),
        (SettingsTab::Colors, IconName::Sliders),
        (SettingsTab::Acrylic, IconName::Layers),
        (SettingsTab::Terminal, IconName::Type),
    ];

    let mut tab_track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (tab, icon) in tab_items {
        tab_track = tab_track.child(segmented_option(
            format!("settings-tab-{}", tab.label()),
            tab.label(),
            Some(icon),
            ui.active_tab == tab,
            theme,
            SettingsAction::SwitchTab(tab),
            &on_action,
        ));
    }

    let tab_bar = div()
        .w_full()
        .px(px(16.0))
        .pb(px(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(tab_track);

    // Active tab content wrapped in smooth fade transition on tab switches
    let tab_body = match ui.active_tab {
        SettingsTab::Themes => themes_tab::render_themes_tab(
            ui,
            registry,
            &config.active_theme,
            theme,
            &on_action,
        ),
        SettingsTab::Colors => colors_tab::render_colors_tab(ui, theme, &on_action),
        SettingsTab::Acrylic => {
            acrylic_tab::render_acrylic_tab(&config.acrylic, theme, &on_action)
        }
        SettingsTab::Terminal => {
            terminal_tab::render_terminal_tab(ui, &config.terminal, theme, &on_action)
        }
    };

    let animated_body = animate_fade_in(
        format!("settings-body-{}", ui.active_tab.label()),
        DURATION_FAST,
        div().w_full().child(tab_body),
    );

    // Optional feedback toast (export/import confirmations or errors)
    let toast_el = ui.toast_message.as_ref().map(|(msg, is_error)| {
        let (bg, fg) = if *is_error {
            (rgb_to_hsla(theme.theme.colors.danger, 0.14), theme.danger)
        } else {
            (rgb_to_hsla(theme.theme.colors.success, 0.13), theme.success)
        };
        div().w_full().px(px(16.0)).pt(px(10.0)).child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(bg)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .child(msg.clone()),
        )
    });

    let scroll_body = div()
        .id("settings-panel-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(px(16.0))
        .py(px(14.0))
        .child(animated_body);

    let mut panel = div()
        .id("pawsh-settings-panel")
        .w(px(SETTINGS_PANEL_WIDTH))
        .h_full()
        .bg(theme.popover_bg)
        .border_l_1()
        .border_color(theme.divider_hairline)
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .text_color(theme.text)
        .child(header)
        .child(tab_bar);

    if let Some(toast) = toast_el {
        panel = panel.child(toast);
    }

    panel.child(scroll_body)
}

/// Backward-compatible stub settings overlay banner retained for API stability.
#[allow(dead_code)]
pub fn render_settings_stub(theme: &ResolvedTheme) -> impl IntoElement {
    div()
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.subtle_border)
        .text_sm()
        .text_color(theme.text)
        .child("Preferences")
}
