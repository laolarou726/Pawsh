//! `Themes` tab: category filters, 2-column mini-terminal preset cards, and
//! Duplicate / Reset / Copy TOML / Paste Theme management actions.

use super::state::{SettingsAction, SettingsCallback, SettingsUiState, ThemeFilter};
use super::widgets::{action_button, control_bg, hairline_border, preset_chip, section_header};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::{Theme, ThemeRegistry};

/// Renders the `Themes` tab content inside the Settings slide-over panel.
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

    let total_count = all_themes.len();

    // Category filter bar
    let mut filter_row = div().w_full().flex().items_center().gap(px(6.0)).mb(px(12.0));
    for filter in ThemeFilter::ALL {
        let count = all_themes.iter().filter(|t| filter.matches(t)).count();
        let label = format!("{} ({})", filter.label(), count);
        filter_row = filter_row.child(preset_chip(
            format!("theme-filter-{}", filter.label()),
            label,
            ui.theme_filter == filter,
            false,
            theme,
            SettingsAction::SetThemeFilter(filter),
            on_action,
        ));
    }

    // 2-column preset card grid built as explicit paired rows for predictable sizing
    let mut grid = div().w_full().flex().flex_col().gap(px(10.0));
    if filtered.is_empty() {
        grid = grid.child(
            div()
                .w_full()
                .py(px(24.0))
                .px(px(12.0))
                .rounded(px(8.0))
                .bg(control_bg(theme))
                .border_1()
                .border_color(hairline_border(theme))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child("No themes in this category"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child("Click Duplicate below to create a custom theme."),
                ),
        );
    } else {
        for pair in filtered.chunks(2) {
            let mut row = div().w_full().flex().items_stretch().gap(px(10.0));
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

    // Theme management action strip
    let active_id_dup = active_theme_id.to_string();
    let active_id_reset = active_theme_id.to_string();
    let actions_section = div()
        .w_full()
        .mt(px(14.0))
        .pt(px(12.0))
        .border_t_1()
        .border_color(hairline_border(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header("MANAGE ACTIVE THEME", None, theme))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(action_button(
                    "theme-btn-duplicate",
                    "Duplicate & Customize",
                    true,
                    theme,
                    SettingsAction::DuplicateTheme(active_id_dup),
                    on_action,
                ))
                .child(action_button(
                    "theme-btn-reset",
                    "Reset",
                    false,
                    theme,
                    SettingsAction::ResetTheme(active_id_reset),
                    on_action,
                ))
                .child(action_button(
                    "theme-btn-export",
                    "Copy Theme TOML",
                    false,
                    theme,
                    SettingsAction::ExportActiveTheme,
                    on_action,
                ))
                .child(action_button(
                    "theme-btn-import",
                    "Paste Theme",
                    false,
                    theme,
                    SettingsAction::ImportThemeFromClipboard,
                    on_action,
                )),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(section_header(
            "CURATED & CUSTOM THEMES",
            Some(format!("{total_count} available").into()),
            theme,
        ))
        .child(filter_row)
        .child(grid)
        .child(actions_section)
        .into_any_element()
}

/// Renders a single visual theme preset card with mini titlebar, mini terminal preview,
/// 8-swatch ANSI bar, dark/light badge, and active accent ring.
fn render_theme_card(
    preset: &Theme,
    is_active: bool,
    app_theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let cb = on_action.clone();
    let preset_id = preset.id.clone();

    let c = &preset.colors;
    let mini_chrome = rgb_to_hsla(c.surface, 1.0);
    let mini_bg = rgb_to_hsla(c.term_bg, 1.0);
    let mini_fg = rgb_to_hsla(c.term_fg, 1.0);
    let mini_accent = rgb_to_hsla(c.accent, 1.0);
    let mini_green = rgb_to_hsla(preset.ansi.green, 1.0);
    let mini_sel = rgb_to_hsla(c.selection_bg, 0.9);
    let mini_border = rgb_to_hsla(c.border, 0.85);

    let card_border = if is_active {
        app_theme.accent
    } else {
        hairline_border(app_theme)
    };
    let hover_border = rgb_to_hsla(app_theme.theme.colors.accent, 0.72);

    // 8-swatch horizontal ANSI & accent strip
    let swatch_colors = [
        c.accent,
        preset.ansi.red,
        preset.ansi.green,
        preset.ansi.yellow,
        preset.ansi.blue,
        preset.ansi.magenta,
        preset.ansi.cyan,
        c.term_fg,
    ];
    let mut swatch_bar = div().w_full().h(px(6.0)).flex();
    for sw in swatch_colors {
        swatch_bar = swatch_bar.child(div().flex_1().h_full().bg(rgb_to_hsla(sw, 1.0)));
    }

    let mode_tag = if preset.is_light { "Light" } else { "Dark" };

    div()
        .id(format!("theme-card-{}", preset.id))
        .flex_1()
        .min_w(px(0.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(control_bg(app_theme))
        .border_1()
        .border_color(card_border)
        .cursor_pointer()
        .hover(move |s| s.border_color(hover_border))
        .on_click(move |_, window, cx| {
            cb(SettingsAction::SelectTheme(preset_id.clone()), window, cx);
        })
        // Mini titlebar strip
        .child(
            div()
                .w_full()
                .h(px(16.0))
                .px(px(6.0))
                .bg(mini_chrome)
                .border_b_1()
                .border_color(mini_border)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded(px(999.0))
                                .bg(rgb_to_hsla(c.danger, 0.95)),
                        )
                        .child(
                            div()
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded(px(999.0))
                                .bg(rgb_to_hsla(c.warning, 0.95)),
                        )
                        .child(
                            div()
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded(px(999.0))
                                .bg(rgb_to_hsla(c.success, 0.95)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb_to_hsla(c.text_muted, 0.95))
                        .child(mode_tag),
                ),
        )
        // Mini terminal preview body
        .child(
            div()
                .w_full()
                .h(px(40.0))
                .px(px(8.0))
                .py(px(5.0))
                .bg(mini_bg)
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(10.0))
                        .child(div().text_color(mini_accent).child("~"))
                        .child(div().text_color(mini_green).child("$"))
                        .child(div().text_color(mini_fg).child("ssh prod")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .bg(mini_sel)
                                .text_size(px(9.0))
                                .text_color(mini_fg)
                                .child("connected"),
                        )
                        .child(
                            div()
                                .w(px(5.0))
                                .h(px(10.0))
                                .rounded(px(1.0))
                                .bg(rgb_to_hsla(c.cursor, 1.0)),
                        ),
                ),
        )
        // 8-swatch color bar
        .child(swatch_bar)
        // Card footer with theme name & active badge
        .child(
            div()
                .w_full()
                .h(px(28.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_active {
                            app_theme.accent
                        } else {
                            app_theme.text
                        })
                        .truncate()
                        .child(preset.name.clone()),
                )
                .child(if is_active {
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(rgb_to_hsla(app_theme.theme.colors.accent, 0.2))
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(app_theme.accent)
                        .child("Active")
                        .into_any_element()
                } else if !preset.builtin {
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(rgb_to_hsla(app_theme.theme.colors.border, 0.4))
                        .text_size(px(9.0))
                        .text_color(app_theme.text_muted)
                        .child("Custom")
                        .into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .into_any_element()
}
