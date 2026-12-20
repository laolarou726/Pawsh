//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

use crate::terminal_pane::font_plan::{build_effective_font_plan, font_from_plan};
use gpui::{
    AnyElement, App, Font, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_config::{LogConfig, TerminalSettings, UiSettings};
use pawsh_core::{CursorBlinkStyle, CursorShape, I18nSnapshot, Locale, LogLevel};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::widgets::{
    icon_action_button, quiet_chip, quiet_icon_button, section_divider, section_header, toggle_row,
};
use std::path::Path;
use std::rc::Rc;

/// Interactive actions emitted exclusively by Core's built-in `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub enum CoreTerminalAction {
    SetLocale(Option<Locale>),
    SetDefaultProfile(Option<String>),
    RefreshLocalProfiles,
    AddFontFallback(String),
    RemoveFontAt(usize),
    MoveFont { from: usize, to: usize },
    ResetFontChain,
    SetFontSize(f32),
    SetLineHeight(f32),
    SetCursorStyle(CursorShape),
    SetCursorBlink(bool),
    SetCursorBlinkStyle(CursorBlinkStyle),
    SetCursorBlinkRate(u32),
    SetBoldAsBright(bool),
    SetCopyOnSelect(bool),
    SetScrollbackLines(usize),
    SetLoggingEnabled(bool),
    SetLogLevel(LogLevel),
    OpenLogsDirectory,
    OpenSetupWizard,
    SetFontInputFocus(bool),
}

pub type CoreTerminalCallback = Rc<dyn Fn(CoreTerminalAction, &mut Window, &mut App)>;

/// Transient UI input state owned by Core's `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub struct CoreTerminalUiState {
    pub font_input: String,
    pub font_input_focused: bool,
    pub bold_as_bright: bool,
}

impl Default for CoreTerminalUiState {
    fn default() -> Self {
        Self {
            font_input: String::new(),
            font_input_focused: false,
            bold_as_bright: true,
        }
    }
}

/// Renders Core's built-in `Terminal` preferences tab (localized in `en` & `zh-CN`).
#[allow(clippy::too_many_arguments)]
pub fn render_terminal_tab(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let font_chain = terminal.font_chain();

    let cb_bright = on_action.clone();
    let next_bright = !ui.bold_as_bright;
    let cb_copy = on_action.clone();
    let next_copy = !terminal.copy_on_select;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_language_section(ui_settings, i18n, theme, on_action))
        .child(section_divider(theme))
        .child(render_default_profile_section(
            terminal,
            local_profiles,
            i18n,
            theme,
            on_action,
        ))
        .child(section_divider(theme))
        .child(render_font_fallback_section(
            ui,
            &font_chain,
            terminal.font_size,
            i18n,
            theme,
            on_action,
        ))
        .child(section_divider(theme))
        .child(render_font_size_section(terminal, i18n, theme, on_action))
        .child(render_line_height_section(terminal, i18n, theme, on_action))
        .child(section_divider(theme))
        .child(render_cursor_style_section(
            terminal, i18n, theme, on_action,
        ))
        .child(render_cursor_blink_section(
            terminal, i18n, theme, on_action,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(toggle_row(
                    "toggle-bold-as-bright",
                    i18n.t("core.toggle.bold_as_bright").into_owned(),
                    i18n.t("core.toggle.bold_as_bright_desc").into_owned(),
                    ui.bold_as_bright,
                    theme,
                    move |window, cx| {
                        cb_bright(CoreTerminalAction::SetBoldAsBright(next_bright), window, cx);
                    },
                ))
                .child(toggle_row(
                    "toggle-copy-on-select",
                    i18n.t("core.toggle.copy_on_select").into_owned(),
                    i18n.t("core.toggle.copy_on_select_desc").into_owned(),
                    terminal.copy_on_select,
                    theme,
                    move |window, cx| {
                        cb_copy(CoreTerminalAction::SetCopyOnSelect(next_copy), window, cx);
                    },
                )),
        )
        .child(section_divider(theme))
        .child(render_scrollback_section(terminal, i18n, theme, on_action))
        .child(section_divider(theme))
        .child(render_logging_section(
            log_config, log_dir, i18n, theme, on_action,
        ))
        .child(section_divider(theme))
        .child(render_setup_wizard_section(i18n, theme, on_action))
        .into_any_element()
}

fn render_language_section(
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let active_locale = ui_settings.resolved_locale();
    let badge = if ui_settings.locale.is_none() {
        i18n.t_args(
            "core.language.auto_hint",
            &[("locale", active_locale.native_name())],
        )
    } else {
        active_locale.native_name().to_string()
    };

    let options: [(Option<Locale>, String, &str); 3] = [
        (
            None,
            i18n.t("core.language.follow_system").into_owned(),
            "auto",
        ),
        (Some(Locale::En), Locale::En.native_name().to_string(), "en"),
        (
            Some(Locale::ZhCn),
            Locale::ZhCn.native_name().to_string(),
            "zh",
        ),
    ];

    let mut track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (choice, label, slug) in options {
        let active = ui_settings.locale == choice;
        let cb = on_action.clone();
        track = track.child(
            div()
                .id(format!("lang-choice-{slug}"))
                .flex_1()
                .min_w(px(0.0))
                .h(px(26.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(if active {
                    theme.control_active_bg
                } else {
                    rgb_to_hsla(theme.palette.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(theme.control_hover_bg)
                    }
                })
                .on_click(move |_, window, cx| {
                    cb(CoreTerminalAction::SetLocale(choice), window, cx);
                })
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { theme.text } else { theme.text_muted })
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_header(
            i18n.t("core.language.section").into_owned(),
            Some(badge.into()),
            theme,
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.language.caption").into_owned()),
        )
        .child(track)
        .into_any_element()
}

fn render_default_profile_section(
    terminal: &TerminalSettings,
    catalog: &LocalProfileCatalog,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let count_str = catalog.profiles.len().to_string();
    let badge = if catalog.has_windows_terminal_profiles() {
        i18n.t_args("core.profiles.source.wt", &[("count", &count_str)])
    } else {
        i18n.t_args("core.profiles.source.system", &[("count", &count_str)])
    };

    let cb_refresh = on_action.clone();
    let refresh_hover_text = theme.text;
    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.profiles.section").into_owned()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme.pill_bg)
                        .text_size(px(9.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(badge),
                ),
        )
        .child(
            div()
                .id("profiles-settings-refresh")
                .group("profiles-settings-refresh-grp")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.control_hover_bg).text_color(refresh_hover_text))
                .on_click(move |_, window, cx| {
                    cb_refresh(CoreTerminalAction::RefreshLocalProfiles, window, cx);
                })
                .child(
                    render_icon(IconName::RefreshCw, 12.0, theme.text_muted)
                        .group_hover("profiles-settings-refresh-grp", move |s| {
                            s.text_color(refresh_hover_text)
                        }),
                )
                .child(i18n.t("core.profiles.refresh").into_owned()),
        );

    let mut list = div()
        .w_full()
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    let is_auto = terminal.default_profile.is_none();
    let cb_auto = on_action.clone();
    list = list.child(
        div()
            .id("profile-default-auto")
            .w_full()
            .px(px(9.0))
            .py(px(6.5))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .bg(if is_auto {
                theme.accent_subtle_bg
            } else {
                rgb_to_hsla(theme.palette.colors.surface, 0.0)
            })
            .cursor_pointer()
            .hover(move |s| {
                if is_auto {
                    s
                } else {
                    s.bg(theme.control_hover_bg)
                }
            })
            .on_click(move |_, window, cx| {
                cb_auto(CoreTerminalAction::SetDefaultProfile(None), window, cx);
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .min_w(px(0.0))
                    .child(render_icon(
                        IconName::Terminal,
                        13.0,
                        if is_auto {
                            theme.accent
                        } else {
                            theme.text_muted
                        },
                    ))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(11.5))
                            .font_weight(if is_auto {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_auto {
                                theme.text
                            } else {
                                theme.text_muted
                            })
                            .whitespace_nowrap()
                            .truncate()
                            .child(i18n.t("core.profiles.auto_default").into_owned()),
                    ),
            )
            .child(if is_auto {
                render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
            } else {
                div()
                    .w(px(ICON_SM))
                    .h(px(ICON_SM))
                    .flex_shrink_0()
                    .into_any_element()
            }),
    );

    if catalog.profiles.is_empty() {
        list = list.child(
            div()
                .w_full()
                .px(px(9.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(theme.divider_hairline)
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.profiles.empty").into_owned()),
        );
    } else {
        for (idx, profile) in catalog.profiles.iter().enumerate() {
            let selected = terminal
                .default_profile
                .as_deref()
                .is_some_and(|pref| pref.eq_ignore_ascii_case(&profile.id));
            let cb_sel = on_action.clone();
            let pid = profile.id.clone();
            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => rgb_to_hsla(theme.palette.ansi.yellow, 1.0),
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            list = list.child(
                div()
                    .id(("profile-default-row", idx))
                    .w_full()
                    .px(px(9.0))
                    .py(px(6.0))
                    .border_t_1()
                    .border_color(theme.divider_hairline)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .bg(if selected {
                        theme.accent_subtle_bg
                    } else {
                        rgb_to_hsla(theme.palette.colors.surface, 0.0)
                    })
                    .cursor_pointer()
                    .hover(move |s| {
                        if selected {
                            s
                        } else {
                            s.bg(theme.control_hover_bg)
                        }
                    })
                    .on_click(move |_, window, cx| {
                        cb_sel(
                            CoreTerminalAction::SetDefaultProfile(Some(pid.clone())),
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(render_icon(IconName::Terminal, 13.0, icon_color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(11.5))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if selected {
                                        theme.text
                                    } else {
                                        theme.text_muted
                                    })
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(profile.name.clone()),
                            )
                            .child(
                                div()
                                    .px(px(4.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .bg(theme.pill_bg)
                                    .text_size(px(9.0))
                                    .text_color(theme.text_muted)
                                    .child(profile.kind.label()),
                            ),
                    )
                    .child(if selected {
                        render_icon(IconName::Check, ICON_SM, theme.accent).into_any_element()
                    } else {
                        div()
                            .w(px(ICON_SM))
                            .h(px(ICON_SM))
                            .flex_shrink_0()
                            .into_any_element()
                    }),
            );
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(header)
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.profiles.caption").into_owned()),
        )
        .child(list)
        .into_any_element()
}

fn render_font_fallback_section(
    ui: &CoreTerminalUiState,
    chain: &[String],
    font_size: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let cb_reset = on_action.clone();
    let hover_text = theme.text;
    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(i18n.t("core.font.section").into_owned()),
        )
        .child(
            div()
                .id("font-chain-reset")
                .group("font-chain-reset-grp")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(theme.control_hover_bg).text_color(hover_text))
                .on_click(move |_, window, cx| {
                    cb_reset(CoreTerminalAction::ResetFontChain, window, cx);
                })
                .child(
                    render_icon(IconName::RotateCcw, 12.0, theme.text_muted)
                        .group_hover("font-chain-reset-grp", move |s| s.text_color(hover_text)),
                )
                .child(i18n.t("core.action.reset").into_owned()),
        );

    let caption = div()
        .w_full()
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .child(i18n.t("core.font.caption").into_owned());

    let chain_len = chain.len();
    let mut chain_list = div()
        .w_full()
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (idx, family) in chain.iter().enumerate() {
        let is_primary = idx == 0;
        let can_up = idx > 0;
        let can_down = idx + 1 < chain_len;
        let can_remove = chain_len > 1;
        let role_label = i18n
            .t(classify_font_role_key(family, is_primary))
            .into_owned();

        let cb_up = on_action.clone();
        let cb_down = on_action.clone();
        let cb_remove = on_action.clone();

        let mut row = div()
            .id(("font-chain-row", idx))
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .hover(|s| s.bg(theme.control_hover_bg))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .bg(if is_primary {
                                theme.accent_subtle_bg
                            } else {
                                theme.pill_bg
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_primary {
                                theme.accent
                            } else {
                                theme.text_muted
                            })
                            .child(format!("{}", idx + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(12.0))
                                    .font_weight(if is_primary {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(theme.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(family.clone()),
                            )
                            .child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .bg(theme.pill_bg)
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_primary {
                                        theme.accent
                                    } else {
                                        theme.text_muted
                                    })
                                    .child(role_label),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .flex_shrink_0()
                    .child(quiet_icon_button(
                        format!("font-move-up-{idx}"),
                        IconName::ArrowUp,
                        ICON_SM,
                        22.0,
                        !can_up,
                        theme,
                        move |window, cx| {
                            cb_up(
                                CoreTerminalAction::MoveFont {
                                    from: idx,
                                    to: idx.saturating_sub(1),
                                },
                                window,
                                cx,
                            );
                        },
                    ))
                    .child(quiet_icon_button(
                        format!("font-move-down-{idx}"),
                        IconName::ArrowDown,
                        ICON_SM,
                        22.0,
                        !can_down,
                        theme,
                        move |window, cx| {
                            cb_down(
                                CoreTerminalAction::MoveFont {
                                    from: idx,
                                    to: idx + 1,
                                },
                                window,
                                cx,
                            );
                        },
                    ))
                    .child(quiet_icon_button(
                        format!("font-remove-{idx}"),
                        IconName::Close,
                        ICON_SM,
                        22.0,
                        !can_remove,
                        theme,
                        move |window, cx| {
                            cb_remove(CoreTerminalAction::RemoveFontAt(idx), window, cx);
                        },
                    )),
            );

        if idx > 0 {
            row = row.border_t_1().border_color(theme.divider_hairline);
        }
        chain_list = chain_list.child(row);
    }

    let font_focused = ui.font_input_focused;
    let is_empty_input = ui.font_input.trim().is_empty();
    let display_text = if font_focused {
        format!("{}|", ui.font_input)
    } else if is_empty_input {
        i18n.t("core.font.input_placeholder").into_owned()
    } else {
        ui.font_input.clone()
    };

    let cb_focus = on_action.clone();
    let cb_add = on_action.clone();
    let pending_family = ui.font_input.trim().to_string();

    let add_btn: AnyElement = if is_empty_input {
        let disabled_fg = rgb_to_hsla(theme.palette.colors.text_muted, 0.45);
        div()
            .id("add-custom-font-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(9.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(theme.control_bg)
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(disabled_fg)
            .child(render_icon(IconName::Plus, ICON_SM, disabled_fg))
            .child(i18n.t("core.font.add").into_owned())
            .into_any_element()
    } else {
        icon_action_button(
            "add-custom-font-btn",
            IconName::Plus,
            i18n.t("core.font.add").into_owned(),
            true,
            theme,
            move |window, cx| {
                if !pending_family.is_empty() {
                    cb_add(
                        CoreTerminalAction::AddFontFallback(pending_family.clone()),
                        window,
                        cx,
                    );
                }
            },
        )
        .into_any_element()
    };

    let add_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id("custom-font-input")
                .flex_1()
                .min_w(px(0.0))
                .h(px(28.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(theme.control_bg)
                .border_1()
                .border_color(if font_focused {
                    theme.accent
                } else {
                    theme.subtle_border
                })
                .flex()
                .items_center()
                .justify_between()
                .cursor_text()
                .on_click(move |_, window, cx| {
                    cb_focus(CoreTerminalAction::SetFontInputFocus(true), window, cx);
                })
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .text_color(if !font_focused && is_empty_input {
                            theme.text_muted
                        } else {
                            theme.text
                        })
                        .whitespace_nowrap()
                        .truncate()
                        .child(display_text),
                ),
        )
        .child(add_btn);

    let preset_groups = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_preset_group(
            "icon",
            i18n.t("core.font.group.icon").into_owned(),
            TerminalSettings::ICON_FONT_PRESETS,
            chain,
            theme,
            on_action,
        ))
        .child(render_preset_group(
            "mono",
            i18n.t("core.font.group.mono").into_owned(),
            TerminalSettings::ENGLISH_MONO_PRESETS,
            chain,
            theme,
            on_action,
        ))
        .child(render_preset_group(
            "cjk",
            i18n.t("core.font.group.cjk").into_owned(),
            TerminalSettings::CJK_FONT_PRESETS,
            chain,
            theme,
            on_action,
        ));

    let specimen = render_multi_script_specimen(chain, font_size, i18n, theme);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(caption)
        .child(chain_list)
        .child(add_row)
        .child(preset_groups)
        .child(specimen)
        .into_any_element()
}

fn render_preset_group(
    slug: &'static str,
    title: String,
    presets: &[&'static str],
    active_chain: &[String],
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let mut chips = div().w_full().flex().flex_wrap().gap(px(5.0));
    for &preset in presets {
        let already_added = active_chain.iter().any(|f| f.eq_ignore_ascii_case(preset));
        let cb = on_action.clone();
        let family_owned = preset.to_string();
        let fg = if already_added {
            theme.accent
        } else {
            theme.text_muted
        };
        let bg = if already_added {
            theme.accent_subtle_bg
        } else {
            theme.control_bg
        };
        let hover_bg = theme.control_hover_bg;

        let group_name = gpui::SharedString::from(format!("font-preset-grp-{slug}-{preset}"));
        let hover_text = theme.text;
        let mut icon_el = render_icon(
            if already_added {
                IconName::Check
            } else {
                IconName::Plus
            },
            12.0,
            fg,
        );
        if !already_added {
            icon_el = icon_el.group_hover(group_name.clone(), move |s| s.text_color(hover_text));
        }

        let mut chip = div()
            .id(format!("font-preset-{slug}-{preset}"))
            .group(group_name)
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(7.0))
            .py(px(3.5))
            .rounded(px(6.0))
            .bg(bg)
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(icon_el)
            .child(preset);

        if !already_added {
            chip = chip
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(hover_text))
                .on_click(move |_, window, cx| {
                    cb(
                        CoreTerminalAction::AddFontFallback(family_owned.clone()),
                        window,
                        cx,
                    );
                });
        }
        chips = chips.child(chip);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(chips)
        .into_any_element()
}

fn render_multi_script_specimen(
    chain: &[String],
    font_size: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let preview_font = specimen_font_for_chain(chain);
    let preview_px = font_size.clamp(11.5, 15.5);
    let c = &theme.palette.colors;
    let ansi = &theme.palette.ansi;

    let cascade_summary = chain
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(" → ");
    let cascade_label = if chain.len() > 3 {
        format!("{cascade_summary} +{}", chain.len() - 3)
    } else {
        cascade_summary
    };

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(rgb_to_hsla(c.term_bg, 0.92))
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb_to_hsla(c.term_fg, 0.62))
                        .child(i18n.t("core.font.specimen.title").into_owned()),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(10.0))
                        .text_color(rgb_to_hsla(c.term_fg, 0.52))
                        .whitespace_nowrap()
                        .truncate()
                        .child(cascade_label),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font.clone())
                .text_size(px(preview_px))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.magenta, 1.0))
                        .child("fn"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(c.accent, 1.0))
                        .child("main()"),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(c.term_fg, 1.0))
                        .child("· 0O1lI -> Ok(())"),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font)
                .text_size(px(preview_px))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.green, 1.0))
                        .child("中文终端"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.cyan, 1.0))
                        .child("日本語"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(ansi.yellow, 1.0))
                        .child("⌘ ⌥ ⇧"),
                ),
        )
        .into_any_element()
}

fn specimen_font_for_chain(chain: &[String]) -> Font {
    let plan = build_effective_font_plan(
        chain,
        &["Menlo", "Consolas", "PingFang SC", "Monospace"],
        |name| Some(name.to_string()),
        |name| !is_icon_only_font(name),
    );
    font_from_plan(&plan, false, false)
}

fn is_icon_only_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("symbols nerd font") || lower.contains("nerd font symbols")
}

fn classify_font_role_key(family: &str, is_primary: bool) -> &'static str {
    if is_primary {
        return "core.font.role.primary";
    }
    if TerminalSettings::ICON_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("nerd")
        || family.to_ascii_lowercase().contains("symbol")
    {
        return "core.font.role.icon";
    }
    if TerminalSettings::CJK_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("cjk")
        || family.to_ascii_lowercase().contains("pingfang")
        || family.to_ascii_lowercase().contains("yahei")
    {
        return "core.font.role.cjk";
    }
    if family.to_ascii_lowercase().contains("emoji") {
        return "core.font.role.emoji";
    }
    "core.font.role.fallback"
}

fn render_font_size_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for sz in presets {
        let active = (terminal.font_size - sz).abs() < 0.2;
        let cb = on_action.clone();
        chips = chips.child(quiet_chip(
            format!("font-size-{}", (sz * 10.0) as u32),
            format!("{sz:.1} px"),
            active,
            false,
            theme,
            move |window, cx| cb(CoreTerminalAction::SetFontSize(sz), window, cx),
        ));
    }

    let cb_dec = on_action.clone();
    let dec_val = (terminal.font_size - 0.5).max(10.0);
    let cb_inc = on_action.clone();
    let inc_val = (terminal.font_size + 0.5).min(24.0);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.font.size_section").into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .child(quiet_icon_button(
                            "font-size-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            terminal.font_size <= 10.0,
                            theme,
                            move |window, cx| {
                                cb_dec(CoreTerminalAction::SetFontSize(dec_val), window, cx);
                            },
                        ))
                        .child(
                            div()
                                .w(px(50.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.1} px", terminal.font_size)),
                        )
                        .child(quiet_icon_button(
                            "font-size-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            terminal.font_size >= 24.0,
                            theme,
                            move |window, cx| {
                                cb_inc(CoreTerminalAction::SetFontSize(inc_val), window, cx);
                            },
                        )),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_line_height_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for lh in presets {
        let active = (terminal.line_height - lh).abs() < 0.025;
        let cb = on_action.clone();
        chips = chips.child(quiet_chip(
            format!("lh-{}", (lh * 100.0) as u32),
            format!("{lh:.2}×"),
            active,
            false,
            theme,
            move |window, cx| cb(CoreTerminalAction::SetLineHeight(lh), window, cx),
        ));
    }

    let cb_dec = on_action.clone();
    let dec_val = (((terminal.line_height - 0.04).max(1.10)) * 100.0).round() / 100.0;
    let cb_inc = on_action.clone();
    let inc_val = (((terminal.line_height + 0.04).min(1.80)) * 100.0).round() / 100.0;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.font.line_height_section").into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .child(quiet_icon_button(
                            "lh-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            terminal.line_height <= 1.10,
                            theme,
                            move |window, cx| {
                                cb_dec(CoreTerminalAction::SetLineHeight(dec_val), window, cx);
                            },
                        ))
                        .child(
                            div()
                                .w(px(46.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_center()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.2}×", terminal.line_height)),
                        )
                        .child(quiet_icon_button(
                            "lh-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            terminal.line_height >= 1.80,
                            theme,
                            move |window, cx| {
                                cb_inc(CoreTerminalAction::SetLineHeight(inc_val), window, cx);
                            },
                        )),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_cursor_style_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let options = [
        (
            CursorShape::Block,
            "block",
            i18n.t("core.cursor.shape.block").into_owned(),
        ),
        (
            CursorShape::Beam,
            "beam",
            i18n.t("core.cursor.shape.beam").into_owned(),
        ),
        (
            CursorShape::Underline,
            "underline",
            i18n.t("core.cursor.shape.underline").into_owned(),
        ),
    ];

    let mut track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (shape, slug, label) in options {
        let active = terminal.cursor_style == shape;
        let cb = on_action.clone();
        let glyph_color = if active {
            theme.accent
        } else {
            theme.text_muted
        };

        let geometric_glyph = match shape {
            CursorShape::Block => div()
                .w(px(7.0))
                .h(px(12.0))
                .flex_shrink_0()
                .rounded(px(1.5))
                .bg(glyph_color)
                .into_any_element(),
            CursorShape::Beam => div()
                .w(px(2.0))
                .h(px(13.0))
                .flex_shrink_0()
                .rounded(px(1.0))
                .bg(glyph_color)
                .into_any_element(),
            _ => div()
                .w(px(9.0))
                .h(px(12.0))
                .flex_shrink_0()
                .flex()
                .items_end()
                .child(div().w_full().h(px(2.0)).rounded(px(1.0)).bg(glyph_color))
                .into_any_element(),
        };

        track = track.child(
            div()
                .id(format!("cursor-style-{slug}"))
                .flex_1()
                .min_w(px(0.0))
                .h(px(26.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(if active {
                    theme.control_active_bg
                } else {
                    rgb_to_hsla(theme.palette.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.0))
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(theme.control_hover_bg)
                    }
                })
                .on_click(move |_, window, cx| {
                    cb(CoreTerminalAction::SetCursorStyle(shape), window, cx);
                })
                .child(geometric_glyph)
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { theme.text } else { theme.text_muted })
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_header(
            i18n.t("core.cursor.style_section").into_owned(),
            None,
            theme,
        ))
        .child(track)
        .into_any_element()
}

fn render_cursor_blink_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let active_style = if terminal.cursor_blink {
        terminal.cursor_blink_style
    } else {
        CursorBlinkStyle::Solid
    };

    let options = [
        (
            CursorBlinkStyle::Solid,
            "solid",
            i18n.t("core.cursor.blink.solid").into_owned(),
        ),
        (
            CursorBlinkStyle::StepBlink,
            "step",
            i18n.t("core.cursor.blink.step_blink").into_owned(),
        ),
        (
            CursorBlinkStyle::SmoothFade,
            "fade",
            i18n.t("core.cursor.blink.smooth_fade").into_owned(),
        ),
        (
            CursorBlinkStyle::Pulse,
            "pulse",
            i18n.t("core.cursor.blink.pulse").into_owned(),
        ),
    ];

    let mut track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (style, slug, label) in options {
        let active = active_style == style;
        let cb = on_action.clone();
        track = track.child(
            div()
                .id(format!("cursor-blink-{slug}"))
                .flex_1()
                .min_w(px(0.0))
                .h(px(26.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(if active {
                    theme.control_active_bg
                } else {
                    rgb_to_hsla(theme.palette.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(theme.control_hover_bg)
                    }
                })
                .on_click(move |_, window, cx| {
                    cb(CoreTerminalAction::SetCursorBlinkStyle(style), window, cx);
                })
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { theme.text } else { theme.text_muted })
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                ),
        );
    }

    let rate_presets: [u32; 4] = [300, 530, 800, 1000];
    let rate_disabled = !active_style.is_blinking();
    let mut rate_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for ms in rate_presets {
        let cb = on_action.clone();
        rate_chips = rate_chips.child(quiet_chip(
            format!("blink-rate-{ms}"),
            format!("{ms} ms"),
            terminal.cursor_blink_rate_ms == ms && !rate_disabled,
            rate_disabled,
            theme,
            move |window, cx| cb(CoreTerminalAction::SetCursorBlinkRate(ms), window, cx),
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_header(
            i18n.t("core.cursor.blink_section").into_owned(),
            None,
            theme,
        ))
        .child(track)
        .child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(i18n.t("core.cursor.blink_caption").into_owned()),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(section_header(
                    i18n.t("core.cursor.blink_rate_section").into_owned(),
                    Some(format!("{} ms", terminal.cursor_blink_rate_ms).into()),
                    theme,
                ))
                .child(rate_chips),
        )
        .into_any_element()
}

fn render_scrollback_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let presets: [(usize, &str); 4] = [
        (2_000, "2,000"),
        (10_000, "10,000"),
        (50_000, "50,000"),
        (100_000, "100,000"),
    ];
    let mut chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (lines, label) in presets {
        let cb = on_action.clone();
        chips = chips.child(quiet_chip(
            format!("scrollback-{lines}"),
            label,
            terminal.scrollback_lines == lines,
            false,
            theme,
            move |window, cx| cb(CoreTerminalAction::SetScrollbackLines(lines), window, cx),
        ));
    }

    let count_str = terminal.scrollback_lines.to_string();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_header(
            i18n.t("core.scrollback.section").into_owned(),
            Some(
                i18n.t_args("core.scrollback.lines", &[("count", &count_str)])
                    .into(),
            ),
            theme,
        ))
        .child(chips)
        .into_any_element()
}

fn render_logging_section(
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let cb_toggle = on_action.clone();
    let next_enabled = !log_config.enabled;

    let levels = [
        (LogLevel::Error, "error", "core.logging.level.error"),
        (LogLevel::Warn, "warn", "core.logging.level.warn"),
        (LogLevel::Info, "info", "core.logging.level.info"),
        (LogLevel::Debug, "debug", "core.logging.level.debug"),
        (LogLevel::Trace, "trace", "core.logging.level.trace"),
    ];

    let mut level_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (lvl, slug, key) in levels {
        let cb = on_action.clone();
        level_chips = level_chips.child(quiet_chip(
            format!("log-level-{slug}"),
            i18n.t(key).into_owned(),
            log_config.level == lvl,
            false,
            theme,
            move |window, cx| cb(CoreTerminalAction::SetLogLevel(lvl), window, cx),
        ));
    }

    let cb_open = on_action.clone();
    let dir_display = log_dir.display().to_string();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            i18n.t("core.logging.section").into_owned(),
            Some(log_config.level.as_filter_str().to_uppercase().into()),
            theme,
        ))
        .child(toggle_row(
            "toggle-file-logging",
            i18n.t("core.logging.enabled").into_owned(),
            i18n.t("core.logging.enabled_desc").into_owned(),
            log_config.enabled,
            theme,
            move |window, cx| {
                cb_toggle(
                    CoreTerminalAction::SetLoggingEnabled(next_enabled),
                    window,
                    cx,
                );
            },
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(i18n.t("core.logging.level").into_owned()),
                )
                .child(level_chips),
        )
        .child(
            div()
                .w_full()
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(i18n.t("core.logging.dir_label").into_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .text_size(px(10.5))
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(dir_display),
                        ),
                )
                .child(icon_action_button(
                    "open-logs-dir-btn",
                    IconName::Terminal,
                    i18n.t("core.logging.open_dir").into_owned(),
                    false,
                    theme,
                    move |window, cx| {
                        cb_open(CoreTerminalAction::OpenLogsDirectory, window, cx);
                    },
                )),
        )
        .into_any_element()
}

fn render_setup_wizard_section(
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let cb_open = on_action.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            i18n.t("core.oobe.section").into_owned(),
            None,
            theme,
        ))
        .child(
            div()
                .w_full()
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(i18n.t("core.oobe.desc").into_owned()),
                )
                .child(icon_action_button(
                    "open-setup-wizard-btn",
                    IconName::Sparkles,
                    i18n.t("core.oobe.run_btn").into_owned(),
                    true,
                    theme,
                    move |window, cx| {
                        cb_open(CoreTerminalAction::OpenSetupWizard, window, cx);
                    },
                )),
        )
        .into_any_element()
}
