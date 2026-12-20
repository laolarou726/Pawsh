//! `Themes` settings tab: 2-column theme preset selector with 7-swatch color bars,
//! category filters (`All`, `Dark`, `Light`, `Custom`), and duplicate/reset/TOML/JSON
//! clipboard export & import actions.

use crate::PLUGIN_ID;
use crate::registry::ThemeRegistry;
use crate::state::{ThemeFilter, ThemesMessage, ThemesUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::ThemePalette;
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_INLINE, ICON_SM, IconName, ResolvedTheme, icon_action_button, quiet_chip,
    quiet_icon_button, render_icon, rgb_to_hsla, section_divider, section_header,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: ThemesMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders an inline status/error toast banner when `toast_message` is set.
pub fn render_toast_banner(
    toast: Option<&(String, bool)>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (message, is_error) = toast?;
    let (bg, fg) = if *is_error {
        (
            rgb_to_hsla(theme.palette.colors.danger, 0.14),
            theme.danger,
        )
    } else {
        (
            rgb_to_hsla(theme.palette.colors.accent, 0.14),
            theme.accent,
        )
    };
    Some(
        div()
            .w_full()
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .bg(bg)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(message.clone()),
            )
            .child(quiet_icon_button(
                "themes-toast-dismiss",
                IconName::Close,
                ICON_SM,
                20.0,
                false,
                theme,
                dispatch_msg(sink, ThemesMessage::ClearToast),
            ))
            .into_any_element(),
    )
}

/// Renders the `Themes` Preferences tab contributed by `pawsh.themes`.
pub fn render_themes_tab(
    ui: &ThemesUiState,
    registry: &ThemeRegistry,
    active_theme_id: &str,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let all_themes = registry.list();
    let filtered: Vec<&ThemePalette> = all_themes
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
            dispatch_msg(sink, ThemesMessage::SetThemeFilter(filter)),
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
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = div().w_full().flex().items_stretch().gap(px(8.0));
            for (col_idx, preset) in pair.iter().enumerate() {
                let card_idx = row_idx * 2 + col_idx;
                let is_active = preset.id == active_theme_id;
                row = row.child(render_theme_card(card_idx, preset, is_active, theme, sink));
            }
            if pair.len() == 1 {
                row = row.child(div().flex_1());
            }
            grid = grid.child(row);
        }
    }

    // Inline management actions: Duplicate, Reset, Copy TOML, Copy JSON, Paste (TOML/JSON)
    let active_id_dup = active_theme_id.to_string();
    let active_id_reset = active_theme_id.to_string();
    let is_custom_active = !ThemeRegistry::is_builtin_id(active_theme_id);
    let reset_label = if is_custom_active { "Delete" } else { "Reset" };
    let reset_icon = if is_custom_active {
        IconName::Trash
    } else {
        IconName::RotateCcw
    };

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
            dispatch_msg(sink, ThemesMessage::DuplicateTheme(active_id_dup)),
        ))
        .child(icon_action_button(
            "theme-btn-reset",
            reset_icon,
            reset_label,
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ResetTheme(active_id_reset)),
        ))
        .child(icon_action_button(
            "theme-btn-export-toml",
            IconName::Copy,
            "Copy TOML",
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ExportActiveThemeToml),
        ))
        .child(icon_action_button(
            "theme-btn-export-json",
            IconName::Copy,
            "Copy JSON",
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ExportActiveThemeJson),
        ))
        .child(icon_action_button(
            "theme-btn-import",
            IconName::Download,
            "Paste",
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard),
        ));

    let mut root = div().w_full().flex().flex_col().gap(px(12.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), theme, sink) {
        root = root.child(banner);
    }

    root.child(filter_row)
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

/// Renders a minimal theme card with 7-swatch strip and zero-alloc tuple `ElementId`.
fn render_theme_card(
    card_idx: usize,
    preset: &ThemePalette,
    is_active: bool,
    app_theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_click = Rc::clone(sink);
    let preset_id = preset.id.clone();
    let c = &preset.colors;

    let card_bg = if is_active {
        app_theme.control_active_bg
    } else {
        app_theme.control_bg
    };
    let hover_bg = app_theme.control_hover_bg;
    let card_border = if is_active {
        rgb_to_hsla(app_theme.palette.colors.accent, 0.72)
    } else {
        app_theme.subtle_border
    };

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
        format!("Custom · {:.0}%", preset.default_window_opacity * 100.0)
    } else if preset.is_light {
        format!("Light · {:.0}%", preset.default_window_opacity * 100.0)
    } else {
        format!("Dark · {:.0}%", preset.default_window_opacity * 100.0)
    };

    div()
        .id(("theme-card", card_idx))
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
        .hover(move |s| if is_active { s } else { s.bg(hover_bg) })
        .on_click(move |_, window, cx| {
            sink_click(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ThemesMessage::SelectTheme(preset_id.clone()),
                ),
                window,
                cx,
            );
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
                    div()
                        .w(px(ICON_INLINE))
                        .h(px(ICON_INLINE))
                        .into_any_element()
                }),
        )
        .child(swatch_bar)
        .into_any_element()
}
