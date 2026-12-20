//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

use crate::terminal_pane::font_plan::{build_effective_font_plan, font_from_plan};
use gpui::{
    AnyElement, App, ElementId, Font, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, relative,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, IconButton, NumericStepper,
    SectionHeader, SegmentedControl, SegmentedItem, TextInput, ToggleRow, Tone,
};
use pawsh_config::{LogConfig, TerminalSettings, UiSettings};
use pawsh_core::{CursorBlinkStyle, CursorShape, I18nSnapshot, Locale, LogLevel};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_hsla, with_motion_value,
};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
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
    ClearFontInput,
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
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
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
        .child(render_language_section(
            ui_settings,
            i18n,
            theme,
            motion,
            on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_default_profile_section(
            terminal,
            local_profiles,
            i18n,
            theme,
            motion,
            on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_font_fallback_section(
            ui,
            &font_chain,
            terminal.font_size,
            i18n,
            theme,
            motion,
            on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_font_size_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_line_height_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_cursor_style_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_cursor_blink_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    ToggleRow::new(
                        "toggle-bold-as-bright",
                        i18n.t("core.toggle.bold_as_bright").into_owned(),
                        ui.bold_as_bright,
                        comp,
                    )
                    .subtitle(i18n.t("core.toggle.bold_as_bright_desc").into_owned())
                    .motion(*motion)
                    .on_toggle(move |window, cx| {
                        cb_bright(CoreTerminalAction::SetBoldAsBright(next_bright), window, cx);
                    }),
                )
                .child(
                    ToggleRow::new(
                        "toggle-copy-on-select",
                        i18n.t("core.toggle.copy_on_select").into_owned(),
                        terminal.copy_on_select,
                        comp,
                    )
                    .subtitle(i18n.t("core.toggle.copy_on_select_desc").into_owned())
                    .motion(*motion)
                    .on_toggle(move |window, cx| {
                        cb_copy(CoreTerminalAction::SetCopyOnSelect(next_copy), window, cx);
                    }),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(render_scrollback_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_logging_section(
            log_config, log_dir, i18n, theme, motion, on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_setup_wizard_section(i18n, theme, motion, on_action))
        .into_any_element()
}

fn render_language_section(
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_locale = ui_settings.resolved_locale();
    let badge = if ui_settings.locale.is_none() {
        i18n.t_args(
            "core.language.auto_hint",
            &[("locale", active_locale.native_name())],
        )
    } else {
        active_locale.native_name().to_string()
    };

    let choices: [Option<Locale>; 3] = [None, Some(Locale::En), Some(Locale::ZhCn)];
    let active_idx = choices
        .iter()
        .position(|&c| c == ui_settings.locale)
        .unwrap_or(0);
    let items = vec![
        SegmentedItem::new(i18n.t("core.language.follow_system").into_owned()),
        SegmentedItem::new(Locale::En.native_name()),
        SegmentedItem::new(Locale::ZhCn.native_name()),
    ];
    let cb = on_action.clone();
    let segmented = SegmentedControl::new("term-language-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                cb(CoreTerminalAction::SetLocale(choice), window, cx);
            }
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(i18n.t("core.language.section").into_owned(), comp).trailing(badge),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.language.caption").into_owned()),
        )
        .child(segmented)
        .into_any_element()
}

fn render_default_profile_section(
    terminal: &TerminalSettings,
    catalog: &LocalProfileCatalog,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let count_str = catalog.profiles.len().to_string();
    let badge = if catalog.has_windows_terminal_profiles() {
        i18n.t_args("core.profiles.source.wt", &[("count", &count_str)])
    } else {
        i18n.t_args("core.profiles.source.system", &[("count", &count_str)])
    };

    let cb_refresh = on_action.clone();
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
                .child(Badge::new(badge, comp)),
        )
        .child(
            Button::new(
                "profiles-settings-refresh",
                i18n.t("core.profiles.refresh").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_refresh(CoreTerminalAction::RefreshLocalProfiles, window, cx);
            }),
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
                            .child(Badge::new(profile.kind.label(), comp)),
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
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_reset = on_action.clone();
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
            Button::new(
                "font-chain-reset",
                i18n.t("core.action.reset").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreTerminalAction::ResetFontChain, window, cx);
            }),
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
                            .child(Badge::new(role_label, comp).tone(if is_primary {
                                Tone::Accent
                            } else {
                                Tone::Neutral
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .flex_shrink_0()
                    .child(
                        IconButton::new(("font-move-up", idx), IconName::ArrowUp, comp)
                            .variant(ButtonVariant::Ghost)
                            .box_size(22.0)
                            .icon_size(ICON_SM)
                            .disabled(!can_up)
                            .tooltip(i18n.t("core.tooltip.font_move_up").into_owned())
                            .motion(*motion)
                            .on_click(move |window, cx| {
                                cb_up(
                                    CoreTerminalAction::MoveFont {
                                        from: idx,
                                        to: idx.saturating_sub(1),
                                    },
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        IconButton::new(("font-move-down", idx), IconName::ArrowDown, comp)
                            .variant(ButtonVariant::Ghost)
                            .box_size(22.0)
                            .icon_size(ICON_SM)
                            .disabled(!can_down)
                            .tooltip(i18n.t("core.tooltip.font_move_down").into_owned())
                            .motion(*motion)
                            .on_click(move |window, cx| {
                                cb_down(
                                    CoreTerminalAction::MoveFont {
                                        from: idx,
                                        to: idx + 1,
                                    },
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .child(
                        IconButton::new(("font-remove", idx), IconName::Close, comp)
                            .variant(ButtonVariant::Ghost)
                            .box_size(22.0)
                            .icon_size(ICON_SM)
                            .disabled(!can_remove)
                            .tooltip(i18n.t("core.tooltip.font_remove").into_owned())
                            .motion(*motion)
                            .on_click(move |window, cx| {
                                cb_remove(CoreTerminalAction::RemoveFontAt(idx), window, cx);
                            }),
                    ),
            );

        if idx > 0 {
            row = row.border_t_1().border_color(theme.divider_hairline);
        }
        chain_list = chain_list.child(row);
    }

    let font_focused = ui.font_input_focused;
    let is_empty_input = ui.font_input.trim().is_empty();
    let cb_focus = on_action.clone();
    let cb_clear = on_action.clone();
    let cb_add = on_action.clone();
    let pending_family = ui.font_input.trim().to_string();

    let add_btn = Button::new(
        "add-custom-font-btn",
        i18n.t("core.font.add").into_owned(),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .icon(IconName::Plus)
    .disabled(is_empty_input)
    .motion(*motion)
    .on_click(move |window, cx| {
        if !pending_family.is_empty() {
            cb_add(
                CoreTerminalAction::AddFontFallback(pending_family.clone()),
                window,
                cx,
            );
        }
    });

    let font_input_field = TextInput::new("custom-font-input", ui.font_input.clone(), comp)
        .placeholder(i18n.t("core.font.input_placeholder").into_owned())
        .focused(font_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.t("core.tooltip.clear").into_owned())
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearFontInput, window, cx);
        });

    let add_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().flex_1().min_w(px(0.0)).child(font_input_field))
        .child(add_btn);

    let preset_groups = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_preset_group(
            0,
            i18n.t("core.font.group.icon").into_owned(),
            TerminalSettings::ICON_FONT_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            1,
            i18n.t("core.font.group.mono").into_owned(),
            TerminalSettings::ENGLISH_MONO_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            2,
            i18n.t("core.font.group.cjk").into_owned(),
            TerminalSettings::CJK_FONT_PRESETS,
            chain,
            theme,
            motion,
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
    group_idx: usize,
    title: String,
    presets: &[&'static str],
    active_chain: &[String],
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mut chips = div().w_full().flex().flex_wrap().gap(px(5.0));
    for (idx, &preset) in presets.iter().enumerate() {
        let already_added = active_chain.iter().any(|f| f.eq_ignore_ascii_case(preset));
        let cb = on_action.clone();
        let family_owned = preset.to_string();
        let chip_key = (group_idx << 8) | idx;

        let mut chip = Chip::new(("font-preset", chip_key), preset, comp)
            .size(ControlSize::Sm)
            .icon(if already_added {
                IconName::Check
            } else {
                IconName::Plus
            })
            .active(already_added)
            .motion(*motion);

        if !already_added {
            chip = chip.on_click(move |window, cx| {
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
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, sz) in presets.into_iter().enumerate() {
        let active = (terminal.font_size - sz).abs() < 0.2;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("font-size-preset", idx), format!("{sz:.1} px"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetFontSize(sz), window, cx)),
        );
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
                    NumericStepper::new(
                        "font-size-stepper",
                        format!("{:.1} px", terminal.font_size),
                        IconName::Minimize,
                        IconName::Plus,
                        comp,
                    )
                    .tooltips(
                        i18n.t("core.tooltip.decrease").into_owned(),
                        i18n.t("core.tooltip.increase").into_owned(),
                    )
                    .size(ControlSize::Sm)
                    .min_value_width(50.0)
                    .can_decrement(terminal.font_size > 10.0)
                    .can_increment(terminal.font_size < 24.0)
                    .motion(*motion)
                    .on_decrement(move |window, cx| {
                        cb_dec(CoreTerminalAction::SetFontSize(dec_val), window, cx);
                    })
                    .on_increment(move |window, cx| {
                        cb_inc(CoreTerminalAction::SetFontSize(inc_val), window, cx);
                    }),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_line_height_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, lh) in presets.into_iter().enumerate() {
        let active = (terminal.line_height - lh).abs() < 0.025;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("lh-preset", idx), format!("{lh:.2}×"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLineHeight(lh), window, cx)),
        );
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
                    NumericStepper::new(
                        "line-height-stepper",
                        format!("{:.2}×", terminal.line_height),
                        IconName::Minimize,
                        IconName::Plus,
                        comp,
                    )
                    .tooltips(
                        i18n.t("core.tooltip.decrease").into_owned(),
                        i18n.t("core.tooltip.increase").into_owned(),
                    )
                    .size(ControlSize::Sm)
                    .min_value_width(46.0)
                    .can_decrement(terminal.line_height > 1.10)
                    .can_increment(terminal.line_height < 1.80)
                    .motion(*motion)
                    .on_decrement(move |window, cx| {
                        cb_dec(CoreTerminalAction::SetLineHeight(dec_val), window, cx);
                    })
                    .on_increment(move |window, cx| {
                        cb_inc(CoreTerminalAction::SetLineHeight(inc_val), window, cx);
                    }),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_cursor_style_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = theme.components;
    let options = [
        (
            CursorShape::Block,
            i18n.t("core.cursor.shape.block").into_owned(),
        ),
        (
            CursorShape::Beam,
            i18n.t("core.cursor.shape.beam").into_owned(),
        ),
        (
            CursorShape::Underline,
            i18n.t("core.cursor.shape.underline").into_owned(),
        ),
    ];

    let active_idx = options
        .iter()
        .position(|(shape, _)| *shape == terminal.cursor_style)
        .unwrap_or(0);
    let cb = on_action.clone();
    let count = options.len();
    let pill_shadow = comp.control_shadow();
    let hover_bg = comp.control_hover.alpha(0.65);

    let track = with_motion_value(
        "cursor-style-segmented",
        div(),
        active_idx as f32,
        motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.fast,
        move |track_root, animated_idx| {
            let n = count as f32;
            let pos = animated_idx.clamp(0.0, (count - 1) as f32);
            let sliding_pill = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(pos / n))
                .w(relative(1.0 / n))
                .rounded(px(comp.radius_sm))
                .bg(comp.elevated)
                .border_1()
                .border_color(comp.specular_rim)
                .shadow(pill_shadow);

            let mut inner = div()
                .relative()
                .w_full()
                .flex()
                .items_center()
                .child(sliding_pill);

            for (idx, (shape, label)) in options.into_iter().enumerate() {
                let is_active = idx == active_idx;
                let focus = (1.0 - (pos - idx as f32).abs()).clamp(0.0, 1.0);
                let glyph_color = lerp_hsla(comp.text_muted, comp.accent, focus);
                let fg = lerp_hsla(comp.text_muted, comp.text, focus);
                let item_cb = cb.clone();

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

                let mut seg = div()
                    .id(ElementId::from(("cursor-style-opt", idx)))
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(ControlSize::Sm.height_px()))
                    .px(px(6.0))
                    .rounded(px(comp.radius_sm))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(7.0))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        item_cb(CoreTerminalAction::SetCursorStyle(shape), window, cx);
                    })
                    .child(geometric_glyph)
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(ControlSize::Sm.font_size_px()))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    );
                if !is_active {
                    seg = seg.hover(move |s| s.bg(hover_bg));
                }
                inner = inner.child(seg);
            }

            track_root
                .w_full()
                .p(px(2.0))
                .rounded(px(comp.radius_sm + 2.0))
                .bg(comp.control_bg)
                .border_1()
                .border_color(comp.border_subtle)
                .child(inner)
        },
    )
    .channel(MotionChannel::Control);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.t("core.cursor.style_section").into_owned(),
            &comp,
        ))
        .child(track)
        .into_any_element()
}

fn render_cursor_blink_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_style = if terminal.cursor_blink {
        terminal.cursor_blink_style
    } else {
        CursorBlinkStyle::Solid
    };

    let styles = [
        CursorBlinkStyle::Solid,
        CursorBlinkStyle::StepBlink,
        CursorBlinkStyle::SmoothFade,
        CursorBlinkStyle::Pulse,
    ];
    let active_idx = styles.iter().position(|&s| s == active_style).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(i18n.t("core.cursor.blink.solid").into_owned()),
        SegmentedItem::new(i18n.t("core.cursor.blink.step_blink").into_owned()),
        SegmentedItem::new(i18n.t("core.cursor.blink.smooth_fade").into_owned()),
        SegmentedItem::new(i18n.t("core.cursor.blink.pulse").into_owned()),
    ];
    let cb_style = on_action.clone();
    let track = SegmentedControl::new("cursor-blink-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&style) = styles.get(idx) {
                cb_style(CoreTerminalAction::SetCursorBlinkStyle(style), window, cx);
            }
        });

    let rate_presets: [u32; 4] = [300, 530, 800, 1000];
    let rate_disabled = !active_style.is_blinking();
    let mut rate_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (idx, ms) in rate_presets.into_iter().enumerate() {
        let cb = on_action.clone();
        rate_chips = rate_chips.child(
            Chip::new(("blink-rate-preset", idx), format!("{ms} ms"), comp)
                .size(ControlSize::Sm)
                .active(terminal.cursor_blink_rate_ms == ms && !rate_disabled)
                .disabled(rate_disabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetCursorBlinkRate(ms), window, cx);
                }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.t("core.cursor.blink_section").into_owned(),
            comp,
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
                .child(
                    SectionHeader::new(i18n.t("core.cursor.blink_rate_section").into_owned(), comp)
                        .trailing(format!("{} ms", terminal.cursor_blink_rate_ms)),
                )
                .child(rate_chips),
        )
        .into_any_element()
}

fn render_scrollback_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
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
    for (idx, (lines, label)) in presets.into_iter().enumerate() {
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("scrollback-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(terminal.scrollback_lines == lines)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetScrollbackLines(lines), window, cx);
                }),
        );
    }

    let count_str = terminal.scrollback_lines.to_string();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(
            SectionHeader::new(i18n.t("core.scrollback.section").into_owned(), comp)
                .trailing(i18n.t_args("core.scrollback.lines", &[("count", &count_str)])),
        )
        .child(chips)
        .into_any_element()
}

fn render_logging_section(
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_toggle = on_action.clone();
    let next_enabled = !log_config.enabled;

    let levels = [
        (LogLevel::Error, "core.logging.level.error"),
        (LogLevel::Warn, "core.logging.level.warn"),
        (LogLevel::Info, "core.logging.level.info"),
        (LogLevel::Debug, "core.logging.level.debug"),
        (LogLevel::Trace, "core.logging.level.trace"),
    ];

    let mut level_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (idx, (lvl, key)) in levels.into_iter().enumerate() {
        let cb = on_action.clone();
        level_chips = level_chips.child(
            Chip::new(("log-level-preset", idx), i18n.t(key).into_owned(), comp)
                .size(ControlSize::Sm)
                .active(log_config.level == lvl)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLogLevel(lvl), window, cx)),
        );
    }

    let cb_open = on_action.clone();
    let dir_display = log_dir.display().to_string();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SectionHeader::new(i18n.t("core.logging.section").into_owned(), comp)
                .trailing(log_config.level.as_filter_str().to_uppercase()),
        )
        .child(
            ToggleRow::new(
                "toggle-file-logging",
                i18n.t("core.logging.enabled").into_owned(),
                log_config.enabled,
                comp,
            )
            .subtitle(i18n.t("core.logging.enabled_desc").into_owned())
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_toggle(
                    CoreTerminalAction::SetLoggingEnabled(next_enabled),
                    window,
                    cx,
                );
            }),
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(i18n.t("core.logging.level").into_owned()),
                )
                .child(level_chips),
        )
        .child(
            Card::new(comp)
                .padding(8.0)
                .radius(6.0)
                .motion(*motion)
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
                        .child(
                            Button::new(
                                "open-logs-dir-btn",
                                i18n.t("core.logging.open_dir").into_owned(),
                                comp,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Terminal)
                            .motion(*motion)
                            .on_click(move |window, cx| {
                                cb_open(CoreTerminalAction::OpenLogsDirectory, window, cx);
                            }),
                        ),
                ),
        )
        .into_any_element()
}

fn render_setup_wizard_section(
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_open = on_action.clone();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            i18n.t("core.oobe.section").into_owned(),
            comp,
        ))
        .child(
            Card::new(comp).padding(10.0).motion(*motion).child(
                div()
                    .w_full()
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
                    .child(
                        Button::new(
                            "open-setup-wizard-btn",
                            i18n.t("core.oobe.run_btn").into_owned(),
                            comp,
                        )
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .icon(IconName::Sparkles)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            cb_open(CoreTerminalAction::OpenSetupWizard, window, cx);
                        }),
                    ),
            ),
        )
        .into_any_element()
}
