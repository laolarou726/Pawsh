//! `Themes` tab: understated 2-column preset selector with crisp color swatch bars,
//! `15px` SVG active checkmarks, category filters, and inline SVG theme actions.

use super::state::{SettingsAction, SettingsCallback, SettingsUiState, ThemeFilter};
use super::widgets::{
    icon_action_button, quiet_chip, section_divider, section_header,
};
use crate::icons::{ICON_INLINE, IconName, render_icon};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::{Theme, ThemeRegistry};

/// Renders the flagship `Themes` tab inside the Settings slide-over panel.
pub fn render_themes_tab(
    ui: &SettingsUiState,
    registry: &ThemeRegistry,
    active_theme_id: &str,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let all_themes = registry.list();
    let filtered: Vec<&Theme> = all_themes
        .iter()
        .copied()
        .filter(|t| ui.theme_filter.matches(t))
        .collect();

    // Quiet category filter pills
    let mut filter_row = div().w_full().flex().items_center().gap(px(5.0));
    for filter in ThemeFilter::ALL {
        let count = all_themes.iter().filter(|t| filter.matches(t)).count();
        let label = if filter == ThemeFilter::All {
            format!("All ({count})")
        } else {
            filter.label().to_string()
        };
        filter_row = filter_row.child(quiet_chip(
            format!("theme-filter-{}", filter.label()),
            label,
            ui.theme_filter == filter,
            false,
            theme,
            SettingsAction::SetThemeFilter(filter),
            on_action,
        ));
    }

    // 2-column quiet theme selector grid
    let mut grid = div().w_full().flex().flex_col().gap(px(8.0));
    if filtered.is_empty() {
        grid = grid.child(
            div()
                .w_full()
                .py(px(28.0))
                .px(px(12.0))
                .rounded(px(8.0))
                .bg(theme.control_bg)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child("No custom themes yet"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child("Duplicate any preset below to customize."),
                ),
        );
    } else {
        for pair in filtered.chunks(2) {
            let mut row = div().w_full().flex().items_stretch().gap(px(8.0));
            for preset in pair {
                let is_active = preset.id == active_theme_id;
                row = row.child(render_theme_card(preset, is_active, theme, on_action));
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1());
            }
            grid = grid.child(row);
        }
    }

    // Inline management actions with crisp 14px SVG icons
    let active_id_dup = active_theme_id.to_string();
    let active_id_reset = active_theme_id.to_string();
    let actions_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(icon_action_button(
            "theme-btn-duplicate",
            IconName::Copy,
            "Duplicate",
            true,
            theme,
            SettingsAction::DuplicateTheme(active_id_dup),
            on_action,
        ))
        .child(icon_action_button(
            "theme-btn-reset",
            IconName::RotateCcw,
            "Reset",
            false,
            theme,
            SettingsAction::ResetTheme(active_id_reset),
            on_action,
        ))
        .child(icon_action_button(
            "theme-btn-export",
            IconName::Copy,
            "Copy TOML",
            false,
            theme,
            SettingsAction::ExportActiveTheme,
            on_action,
        ))
        .child(icon_action_button(
            "theme-btn-import",
            IconName::Download,
            "Paste",
            false,
            theme,
            SettingsAction::ImportThemeFromClipboard,
            on_action,
        ));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(filter_row)
        .child(grid)
        .child(section_divider(theme))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(section_header("ACTIVE THEME", None, theme))
                .child(actions_row),
        )
        .into_any_element()
}

/// Renders a refined, minimal theme card: quiet frosted tile, theme name, crisp `15px`
/// `IconName::Check` indicator when selected, and an understated rounded color swatch bar.
fn render_theme_card(
    preset: &Theme,
    is_active: bool,
    app_theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let cb = on_action.clone();
    let preset_id = preset.id.clone();
    let c = &preset.colors;

    let card_bg = if is_active {
        app_theme.control_active_bg
    } else {
        app_theme.control_bg
    };
    let hover_bg = app_theme.control_hover_bg;
    let card_border = if is_active {
        rgb_to_hsla(app_theme.theme.colors.accent, 0.72)
    } else {
        app_theme.subtle_border
    };

    // Understated rounded 7-swatch palette strip representing the theme's visual signature
    let swatches = [
        c.term_bg,
        c.surface,
        c.accent,
        preset.ansi.red,
        preset.ansi.green,
        preset.ansi.yellow,
        preset.ansi.magenta,
    ];
    let mut swatch_bar = div()
        .w_full()
        .h(px(14.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .border_1()
        .border_color(app_theme.subtle_border)
        .flex();
    for sw in swatches {
        swatch_bar = swatch_bar.child(div().flex_1().h_full().bg(rgb_to_hsla(sw, 1.0)));
    }

    let meta_caption = if !preset.builtin {
        format!(
            "Custom · {:.0}%",
            preset.default_window_opacity * 100.0
        )
    } else if preset.is_light {
        format!("Light · {:.0}%", preset.default_window_opacity * 100.0)
    } else {
        format!("Dark · {:.0}%", preset.default_window_opacity * 100.0)
    };

    div()
        .id(format!("theme-card-{}", preset.id))
        .flex_1()
        .min_w(px(0.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .flex()
        .flex_col()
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
            cb(SettingsAction::SelectTheme(preset_id.clone()), window, cx);
        })
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(app_theme.text)
                                .truncate()
                                .child(preset.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(app_theme.text_muted)
                                .child(meta_caption),
                        ),
                )
                .child(if is_active {
                    render_icon(IconName::Check, ICON_INLINE, app_theme.accent).into_any_element()
                } else {
                    div().w(px(ICON_INLINE)).h(px(ICON_INLINE)).into_any_element()
                }),
        )
        .child(swatch_bar)
        .into_any_element()
}
