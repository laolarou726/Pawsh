//! `Themes` settings tab: 2-column theme preset selector with 7-swatch color bars,
//! category filters (`All`, `Dark`, `Light`, `Custom`), and duplicate/reset/TOML/JSON
//! clipboard export & import actions.

use crate::PLUGIN_ID;
use crate::registry::ThemeRegistry;
use crate::state::{ThemeFilter, ThemesMessage, ThemesSharedState, ThemesUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{I18nSnapshot, RgbColor, ThemePalette, ThemeTone, relative_luminance};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_INLINE, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView,
    icon_action_button, quiet_chip, quiet_icon_button, render_icon, rgb_to_hsla, section_divider,
    section_header, toggle_row,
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

/// Computes a contrast-aware hairline border for circular color swatches so bright white/yellow
/// accents stay visible on Light surfaces and deep dark accents stay visible on Dark surfaces.
pub(crate) fn swatch_dot_border(swatch_rgb: RgbColor, theme: &ResolvedTheme) -> gpui::Hsla {
    let lum = relative_luminance(swatch_rgb);
    if theme.palette.is_light {
        let alpha = if lum > 0.65 { 0.34 } else { 0.16 };
        rgb_to_hsla(RgbColor::new(15, 23, 42), alpha)
    } else {
        let alpha = if lum < 0.08 { 0.34 } else { 0.16 };
        rgb_to_hsla(RgbColor::WHITE, alpha)
    }
}

/// Renders the quiet "Use System Accent Color" toggle card with live OS accent swatch + hex readout
/// (or a subtle platform-unavailable caption when no OS accent was detected).
pub(crate) fn render_system_accent_card(
    id_prefix: &'static str,
    enabled: bool,
    detected_accent: Option<RgbColor>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let status_row = if let Some(rgb) = detected_accent {
        div()
            .w_full()
            .px(px(6.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(12.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb_to_hsla(rgb, 1.0))
                            .border_1()
                            .border_color(swatch_dot_border(rgb, theme)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(i18n.t("themes.system_accent.detected").into_owned()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .bg(theme.pill_bg)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(rgb.to_hex()),
            )
    } else {
        div()
            .w_full()
            .px(px(6.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb_to_hsla(theme.palette.colors.text_muted, 0.45)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(i18n.t("themes.system_accent.unavailable").into_owned()),
            )
    };

    div()
        .w_full()
        .overflow_hidden()
        .p(px(6.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(if enabled {
            rgb_to_hsla(theme.palette.colors.accent, 0.45)
        } else {
            theme.subtle_border
        })
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(toggle_row(
            format!("{id_prefix}-toggle"),
            i18n.t("themes.system_accent.title").into_owned(),
            i18n.t("themes.system_accent.desc").into_owned(),
            enabled,
            theme,
            dispatch_msg(sink, ThemesMessage::SetUseSystemAccent(!enabled)),
        ))
        .child(status_row)
        .into_any_element()
}

/// Renders an inline status/error toast banner when `toast_message` is set.
pub fn render_toast_banner(
    toast: Option<&(String, bool)>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (message, is_error) = toast?;
    let (bg, fg) = if *is_error {
        (rgb_to_hsla(theme.palette.colors.danger, 0.14), theme.danger)
    } else {
        (rgb_to_hsla(theme.palette.colors.accent, 0.14), theme.accent)
    };
    Some(
        div()
            .w_full()
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .overflow_hidden()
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
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let registry = &shared.registry;
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let all_themes = registry.list();
    let filtered: Vec<&ThemePalette> = all_themes
        .iter()
        .copied()
        .filter(|t| ui.theme_filter.matches(t))
        .collect();

    // Follow System Appearance section (Feature 2)
    let follow_system_section = render_follow_system_section(shared, &all_themes, view, sink);

    // Quiet category filter pills
    let mut filter_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for filter in ThemeFilter::ALL {
        let count = all_themes.iter().filter(|t| filter.matches(t)).count();
        let label = if filter == ThemeFilter::All {
            let count_s = count.to_string();
            i18n.t_args("themes.filter.all", &[("count", &count_s)])
        } else {
            i18n.t(filter.i18n_key()).into_owned()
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
                        .child(i18n.t("themes.empty.custom.title").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(i18n.t("themes.empty.custom.desc").into_owned()),
                ),
        );
    } else {
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = div().w_full().flex().items_stretch().gap(px(8.0));
            for (col_idx, preset) in pair.iter().enumerate() {
                let card_idx = row_idx * 2 + col_idx;
                let is_active = preset.id == active_theme_id;
                row = row.child(render_theme_card(
                    card_idx, preset, is_active, i18n, theme, sink,
                ));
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
    let reset_label = if is_custom_active {
        i18n.t("themes.btn.delete").into_owned()
    } else {
        i18n.t("themes.btn.reset").into_owned()
    };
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
            i18n.t("themes.btn.duplicate").into_owned(),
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
            i18n.t("themes.btn.copy_toml").into_owned(),
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ExportActiveThemeToml),
        ))
        .child(icon_action_button(
            "theme-btn-export-json",
            IconName::Copy,
            i18n.t("themes.btn.copy_json").into_owned(),
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ExportActiveThemeJson),
        ))
        .child(icon_action_button(
            "theme-btn-import",
            IconName::Download,
            i18n.t("themes.btn.paste").into_owned(),
            false,
            theme,
            dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard),
        ));

    let mut root = div().w_full().flex().flex_col().gap(px(12.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), theme, sink) {
        root = root.child(banner);
    }

    root.child(follow_system_section)
        .child(section_divider(theme))
        .child(filter_row)
        .child(grid)
        .child(section_divider(theme))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(section_header(
                    i18n.t("themes.section.active_theme").into_owned(),
                    None,
                    theme,
                ))
                .child(actions_row),
        )
        .into_any_element()
}

fn render_follow_system_section(
    shared: &ThemesSharedState,
    all_themes: &[&ThemePalette],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let tone_label = match view.system_tone {
        ThemeTone::Light => i18n.t("themes.tone.light"),
        ThemeTone::Dark => i18n.t("themes.tone.dark"),
    };
    let status_hint = if shared.follow_system {
        Some(
            i18n.t_args(
                "themes.follow_system.active_hint",
                &[("tone", tone_label.as_ref())],
            )
            .into(),
        )
    } else {
        None
    };

    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            i18n.t("themes.follow_system.section").into_owned(),
            status_hint,
            theme,
        ))
        .child(toggle_row(
            "theme-toggle-follow-system",
            i18n.t("themes.follow_system.title").into_owned(),
            i18n.t("themes.follow_system.desc").into_owned(),
            shared.follow_system,
            theme,
            dispatch_msg(sink, ThemesMessage::SetFollowSystem(!shared.follow_system)),
        ));

    if shared.follow_system {
        let light_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| t.is_light).collect();
        let dark_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| !t.is_light).collect();

        let mut light_chips = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (idx, preset) in light_themes.iter().enumerate() {
            let is_selected = preset.id == shared.light_theme_id;
            light_chips = light_chips.child(quiet_chip(
                format!("follow-light-{idx}"),
                preset.name.clone(),
                is_selected,
                false,
                theme,
                dispatch_msg(sink, ThemesMessage::SetLightTheme(preset.id.clone())),
            ));
        }

        let mut dark_chips = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (idx, preset) in dark_themes.iter().enumerate() {
            let is_selected = preset.id == shared.dark_theme_id;
            dark_chips = dark_chips.child(quiet_chip(
                format!("follow-dark-{idx}"),
                preset.name.clone(),
                is_selected,
                false,
                theme,
                dispatch_msg(sink, ThemesMessage::SetDarkTheme(preset.id.clone())),
            ));
        }

        section = section.child(
            div()
                .w_full()
                .p(px(10.0))
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child(i18n.t("themes.follow_system.light_theme").into_owned()),
                        )
                        .child(light_chips),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .child(i18n.t("themes.follow_system.dark_theme").into_owned()),
                        )
                        .child(dark_chips),
                ),
        );
    }

    let detected_accent = view.system_accent.or(shared.system_accent);
    section = section.child(render_system_accent_card(
        "themes-system-accent",
        shared.use_system_accent,
        detected_accent,
        i18n,
        theme,
        sink,
    ));

    section.into_any_element()
}

/// Renders a minimal theme card with 7-swatch strip and zero-alloc tuple `ElementId`.
fn render_theme_card(
    card_idx: usize,
    preset: &ThemePalette,
    is_active: bool,
    i18n: &I18nSnapshot,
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

    let pct = format!("{:.0}", preset.default_window_opacity * 100.0);
    let meta_caption = if !preset.builtin {
        i18n.t_args("themes.meta.custom", &[("pct", &pct)])
    } else if preset.is_light {
        i18n.t_args("themes.meta.light", &[("pct", &pct)])
    } else {
        i18n.t_args("themes.meta.dark", &[("pct", &pct)])
    };

    div()
        .id(("theme-card", card_idx))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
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
                                .whitespace_nowrap()
                                .truncate()
                                .child(preset.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(app_theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(meta_caption),
                        ),
                )
                .child(if is_active {
                    render_icon(IconName::Check, ICON_INLINE, app_theme.accent).into_any_element()
                } else {
                    div()
                        .w(px(ICON_INLINE))
                        .h(px(ICON_INLINE))
                        .flex_shrink_0()
                        .into_any_element()
                }),
        )
        .child(swatch_bar)
        .into_any_element()
}
