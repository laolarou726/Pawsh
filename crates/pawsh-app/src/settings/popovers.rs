//! Compact Z4 frosted-glass quick popovers anchored above the bottom status bar:
//! - [`render_theme_popover`]: One-click switcher for all built-in and custom themes.
//! - [`render_acrylic_popover`]: Quick backdrop mode & window opacity scrubber.

use super::acrylic_tab::render_opacity_control;
use super::state::{SettingsAction, SettingsCallback, SettingsTab};
use super::widgets::{
    accent_soft_bg, hairline_border, overlay_glass_bg, overlay_shadow, preset_chip, section_header,
};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use pawsh_config::{AcrylicSettings, BackdropMode, ThemeRegistry};

/// Renders a compact floating Quick Theme Switcher popover anchored above the status bar theme pill.
pub fn render_theme_popover(
    registry: &ThemeRegistry,
    active_theme_id: &str,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let themes = registry.list();
    let mut list = div()
        .id("theme-popover-list")
        .w_full()
        .max_h(px(260.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(3.0));

    for preset in themes {
        let is_active = preset.id == active_theme_id;
        let id = preset.id.clone();
        let cb = on_action.clone();
        let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.85);

        list = list.child(
            div()
                .id(format!("popover-theme-{}", preset.id))
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(if is_active {
                    accent_soft_bg(theme)
                } else {
                    rgb_to_hsla(theme.theme.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SelectTheme(id.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .min_w(px(0.0))
                        // 3-dot mini theme palette badge
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded(px(999.0))
                                        .bg(rgb_to_hsla(preset.colors.term_bg, 1.0))
                                        .border_1()
                                        .border_color(hairline_border(theme)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded(px(999.0))
                                        .bg(rgb_to_hsla(preset.colors.accent, 1.0)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded(px(999.0))
                                        .bg(rgb_to_hsla(preset.colors.success, 1.0)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_active {
                                    theme.accent
                                } else {
                                    theme.text
                                })
                                .truncate()
                                .child(preset.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(theme.text_muted)
                                .child(if preset.is_light { "Light" } else { "Dark" }),
                        )
                        .child(if is_active {
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.accent)
                                .child("✓")
                                .into_any_element()
                        } else {
                            div().w(px(10.0)).into_any_element()
                        }),
                ),
        );
    }

    let cb_open = on_action.clone();
    let cb_close = on_action.clone();
    let footer_hover = rgb_to_hsla(theme.theme.colors.elevated, 0.85);

    div()
        .id("quick-theme-popover")
        .w(px(244.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(overlay_glass_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("QUICK THEME SWITCHER"),
                )
                .child(
                    div()
                        .id("theme-popover-close")
                        .px(px(4.0))
                        .text_size(px(12.0))
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cb_close(SettingsAction::ClosePopover, window, cx);
                        })
                        .child("×"),
                ),
        )
        .child(list)
        .child(
            div()
                .id("theme-popover-open-settings")
                .w_full()
                .pt(px(6.0))
                .border_t_1()
                .border_color(hairline_border(theme))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(footer_hover))
                .on_click(move |_, window, cx| {
                    cb_open(SettingsAction::OpenPanelTab(SettingsTab::Colors), window, cx);
                })
                .child("Customize Colors & Themes…"),
        )
}

/// Renders a compact floating Quick Acrylic & Opacity popover anchored above the status bar blur pill.
pub fn render_acrylic_popover(
    acrylic: &AcrylicSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let is_opaque = acrylic.backdrop_mode == BackdropMode::Opaque;
    let mode_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(preset_chip(
            "popover-mode-acrylic",
            "Acrylic",
            acrylic.backdrop_mode == BackdropMode::Acrylic,
            false,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Acrylic),
            on_action,
        ))
        .child(preset_chip(
            "popover-mode-transparent",
            "Transparent",
            acrylic.backdrop_mode == BackdropMode::Transparent,
            false,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Transparent),
            on_action,
        ))
        .child(preset_chip(
            "popover-mode-opaque",
            "Opaque",
            acrylic.backdrop_mode == BackdropMode::Opaque,
            false,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Opaque),
            on_action,
        ));

    let opacity_bar = render_opacity_control(
        "popover-win-opacity",
        "WINDOW OPACITY",
        acrylic.window_opacity,
        AcrylicSettings::MIN_WINDOW_OPACITY,
        AcrylicSettings::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 1.00],
        None,
        is_opaque,
        theme,
        SettingsAction::SetWindowOpacity,
        on_action,
    );

    let cb_open = on_action.clone();
    let cb_close = on_action.clone();
    let footer_hover = rgb_to_hsla(theme.theme.colors.elevated, 0.85);

    div()
        .id("quick-acrylic-popover")
        .w(px(268.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(overlay_glass_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(section_header("ACRYLIC & BLUR", None, theme))
                .child(
                    div()
                        .id("acrylic-popover-close")
                        .px(px(4.0))
                        .text_size(px(12.0))
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cb_close(SettingsAction::ClosePopover, window, cx);
                        })
                        .child("×"),
                ),
        )
        .child(mode_row)
        .child(opacity_bar)
        .child(
            div()
                .id("acrylic-popover-open-settings")
                .w_full()
                .pt(px(6.0))
                .border_t_1()
                .border_color(hairline_border(theme))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(footer_hover))
                .on_click(move |_, window, cx| {
                    cb_open(SettingsAction::OpenPanelTab(SettingsTab::Acrylic), window, cx);
                })
                .child("All Appearance Settings…"),
        )
}
