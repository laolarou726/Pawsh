//! Compact Z4 frosted-glass quick popovers anchored above the bottom status bar:
//! - [`render_theme_popover`]: One-click switcher for all built-in and custom themes.
//! - [`render_acrylic_popover`]: Quick backdrop mode & continuous window opacity scrubber.

use super::acrylic_tab::render_opacity_control;
use super::state::{SettingsAction, SettingsCallback, SettingsTab};
use super::widgets::{
    overlay_shadow, quiet_icon_button, section_divider, segmented_option,
};
use crate::icons::{ICON_INLINE, ICON_SM, IconName, render_icon};
use crate::motion::animate_popover_enter;
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use pawsh_config::{AcrylicSettings, BackdropMode, ThemeRegistry};

/// Renders a compact animated Quick Theme Switcher popover anchored above the status bar.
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
        .max_h(px(264.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0));

    for preset in themes {
        let is_active = preset.id == active_theme_id;
        let id = preset.id.clone();
        let cb = on_action.clone();
        let hover_bg = theme.control_hover_bg;

        list = list.child(
            div()
                .id(format!("popover-theme-{}", preset.id))
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(if is_active {
                    theme.accent_subtle_bg
                } else {
                    rgb_to_hsla(theme.theme.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .cursor_pointer()
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.bg(hover_bg)
                    }
                })
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SelectTheme(id.clone()), window, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(preset.colors.term_bg, 1.0))
                                        .border_1()
                                        .border_color(theme.subtle_border),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(preset.colors.accent, 1.0)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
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
                                    theme.text
                                } else {
                                    theme.text_muted
                                })
                                .truncate()
                                .child(preset.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(if preset.is_light { "Light" } else { "Dark" }),
                        )
                        .child(if is_active {
                            render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
                        } else {
                            div().w(px(ICON_SM)).h(px(ICON_SM)).into_any_element()
                        }),
                ),
        );
    }

    let cb_open = on_action.clone();
    let footer_hover = theme.control_hover_bg;

    let card = div()
        .id("quick-theme-popover")
        .w(px(248.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.subtle_border)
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
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_icon(IconName::Palette, ICON_SM, theme.text_muted))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("THEMES"),
                        ),
                )
                .child(quiet_icon_button(
                    "theme-popover-close",
                    IconName::Close,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    SettingsAction::ClosePopover,
                    on_action,
                )),
        )
        .child(list)
        .child(section_divider(theme))
        .child(
            div()
                .id("theme-popover-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(footer_hover))
                .on_click(move |_, window, cx| {
                    cb_open(SettingsAction::OpenPanelTab(SettingsTab::Colors), window, cx);
                })
                .child(render_icon(IconName::Sliders, ICON_INLINE, theme.accent))
                .child("Customize Colors…"),
        );

    animate_popover_enter("theme-popover-card-anim", card)
}

/// Renders a compact animated Quick Acrylic & Opacity popover anchored above the status bar.
pub fn render_acrylic_popover(
    acrylic: &AcrylicSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> impl IntoElement {
    let is_opaque = acrylic.backdrop_mode == BackdropMode::Opaque;
    let mode_row = div()
        .w_full()
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "popover-mode-acrylic",
            "Acrylic",
            None,
            acrylic.backdrop_mode == BackdropMode::Acrylic,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Acrylic),
            on_action,
        ))
        .child(segmented_option(
            "popover-mode-transparent",
            "Glass",
            None,
            acrylic.backdrop_mode == BackdropMode::Transparent,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Transparent),
            on_action,
        ))
        .child(segmented_option(
            "popover-mode-opaque",
            "Opaque",
            None,
            acrylic.backdrop_mode == BackdropMode::Opaque,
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
    let footer_hover = theme.control_hover_bg;

    let card = div()
        .id("quick-acrylic-popover")
        .w(px(272.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(theme.popover_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(render_icon(IconName::Layers, ICON_SM, theme.text_muted))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child("BACKDROP & OPACITY"),
                        ),
                )
                .child(quiet_icon_button(
                    "acrylic-popover-close",
                    IconName::Close,
                    ICON_SM,
                    22.0,
                    false,
                    theme,
                    SettingsAction::ClosePopover,
                    on_action,
                )),
        )
        .child(mode_row)
        .child(opacity_bar)
        .child(section_divider(theme))
        .child(
            div()
                .id("acrylic-popover-open-settings")
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(move |s| s.bg(footer_hover))
                .on_click(move |_, window, cx| {
                    cb_open(SettingsAction::OpenPanelTab(SettingsTab::Acrylic), window, cx);
                })
                .child(render_icon(IconName::Settings, ICON_INLINE, theme.accent))
                .child("Appearance Settings…"),
        );

    animate_popover_enter("acrylic-popover-card-anim", card)
}
