//! Live Theme & Color Settings slide-over panel (`420px` frosted glass drawer)
//! and compact status-bar quick popovers.
//!
//! Covers four live-updating tabs:
//! - **Themes**: 2-column preset cards with mini terminal previews, filter pills, duplicate/reset/export/import.
//! - **Colors**: All 10 UI chrome tokens, terminal core tokens, and 16 ANSI colors with inline Hex + RGB/HSL sliders + quick swatches.
//! - **Acrylic**: Backdrop mode selector (`Acrylic` / `Transparent` / `Opaque`), window & chrome opacity sliders, inner padding, focus glow.
//! - **Terminal**: Font family picker, font size & line height steppers, cursor style (`Block`/`Beam`/`Underline`), blink, bold-as-bright, scrollback.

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

use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use pawsh_config::{AppConfig, ThemeRegistry};
use widgets::{action_button, hairline_border, overlay_glass_bg, overlay_shadow};

/// Width of the right-docked frosted glass Settings slide-over panel (`docs/design-spec.md` §3.1).
pub const SETTINGS_PANEL_WIDTH: f32 = 420.0;

/// Renders the right-docked `420px` frosted glass Live Theme & Color Settings slide-over panel.
///
/// Positioned between the custom titlebar (`38px`) and bottom status bar (`26px`) so live
/// edits to theme tokens, ANSI colors, acrylic opacity, and typography preview immediately
/// on the visible terminal canvas to the left.
pub fn render_settings_panel(
    ui: &SettingsUiState,
    config: &AppConfig,
    registry: &ThemeRegistry,
    theme: &ResolvedTheme,
    on_action: SettingsCallback,
) -> impl IntoElement {
    let cb_close = on_action.clone();
    let close_hover = rgb_to_hsla(theme.theme.colors.elevated, 0.9);

    // Header (46px): Title + green "Live" badge + close button
    let header = div()
        .w_full()
        .h(px(46.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child("Appearance & Settings"),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(999.0))
                        .bg(rgb_to_hsla(theme.theme.colors.success, 0.16))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded(px(999.0))
                                .bg(theme.success),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.success)
                                .child("Live"),
                        ),
                ),
        )
        .child(
            div()
                .id("settings-panel-close")
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.0))
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(close_hover))
                .on_click(move |_, window, cx| {
                    cb_close(SettingsAction::Close, window, cx);
                })
                .child("×"),
        );

    // 4-tab segmented navigation bar
    let mut tab_track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(rgb_to_hsla(theme.theme.colors.elevated, 0.55))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .items_center()
        .gap(px(3.0));

    for tab in SettingsTab::ALL {
        let active = ui.active_tab == tab;
        let cb = on_action.clone();
        let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.78);

        tab_track = tab_track.child(
            div()
                .id(format!("settings-tab-{}", tab.label()))
                .flex_1()
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(if active {
                    rgb_to_hsla(theme.theme.colors.elevated, 0.98)
                } else {
                    rgb_to_hsla(theme.theme.colors.surface, 0.0)
                })
                .border_1()
                .border_color(if active {
                    hairline_border(theme)
                } else {
                    rgb_to_hsla(theme.theme.colors.border, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SwitchTab(tab), window, cx);
                })
                .child(tab.label()),
        );
    }

    let tab_bar = div()
        .w_full()
        .px(px(14.0))
        .pb(px(10.0))
        .border_b_1()
        .border_color(hairline_border(theme))
        .child(tab_track);

    // Active tab content
    let tab_content = match ui.active_tab {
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

    // Optional feedback toast (export/import confirmations or errors)
    let toast_el = ui.toast_message.as_ref().map(|(msg, is_error)| {
        let (bg, border, fg) = if *is_error {
            (
                rgb_to_hsla(theme.theme.colors.danger, 0.16),
                rgb_to_hsla(theme.theme.colors.danger, 0.55),
                theme.danger,
            )
        } else {
            (
                rgb_to_hsla(theme.theme.colors.success, 0.14),
                rgb_to_hsla(theme.theme.colors.success, 0.45),
                theme.success,
            )
        };
        div()
            .w_full()
            .px(px(14.0))
            .pt(px(8.0))
            .child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_size(px(11.0))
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
        .px(px(14.0))
        .py(px(12.0))
        .child(tab_content);

    // Footer (44px)
    let origin_tag = if theme.theme.builtin {
        "Built-in"
    } else {
        "Custom"
    };
    let footer = div()
        .w_full()
        .h(px(44.0))
        .px(px(14.0))
        .border_t_1()
        .border_color(hairline_border(theme))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(format!("{} · {origin_tag}", theme.theme.name)),
        )
        .child(action_button(
            "settings-footer-done",
            "Done",
            false,
            theme,
            SettingsAction::Close,
            &on_action,
        ));

    let mut panel = div()
        .id("pawsh-settings-panel")
        .w(px(SETTINGS_PANEL_WIDTH))
        .h_full()
        .bg(overlay_glass_bg(theme))
        .border_l_1()
        .border_color(hairline_border(theme))
        .rounded_tl(px(12.0))
        .rounded_bl(px(12.0))
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .text_color(theme.text)
        .child(header)
        .child(tab_bar);

    if let Some(toast) = toast_el {
        panel = panel.child(toast);
    }

    panel.child(scroll_body).child(footer)
}

/// Backward-compatible stub settings overlay banner retained during Phase 2 parallel builds.
pub fn render_settings_stub(theme: &ResolvedTheme) -> impl IntoElement {
    div()
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(theme.elevated)
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.text)
        .child("Theme & Color Settings (Phase 2 module)")
}
