//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

use crate::terminal_pane::font_plan::{build_effective_font_plan, font_from_plan};
use gpui::{
    AnyElement, App, Font, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, IconButton, NumericStepper,
    SectionHeader, SegmentedControl, SegmentedItem, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_config::{
    LogConfig, RightClickAction, TerminalSettings, UiSettings, WindowCloseBehavior,
};
use pawsh_core::{CursorBlinkStyle, CursorShape, I18nSnapshot, Locale, LogLevel};
use pawsh_motion::{MotionPolicy, SmoothScrollExt, lerp_hsla, with_hover_motion};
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
    MoveFont {
        from: usize,
        to: usize,
    },
    ResetFontChain,
    SetFontSize(f32),
    SetLineHeight(f32),
    SetCursorStyle(CursorShape),
    SetCursorBlink(bool),
    SetCursorBlinkStyle(CursorBlinkStyle),
    SetCursorBlinkRate(u32),
    SetBoldAsBright(bool),
    SetCopyOnSelect(bool),
    SetSmartCtrlC(bool),
    SetCtrlVPaste(bool),
    SetRightClickAction(RightClickAction),
    SetMiddleClickPaste(bool),
    SetOsc52Clipboard(bool),
    SetWindowCloseBehavior(WindowCloseBehavior),
    SetShowRunningCommandInTitle(bool),
    SetScrollbackLines(usize),
    SetLoggingEnabled(bool),
    SetLogLevel(LogLevel),
    OpenLogsDirectory,
    OpenSetupWizard,
    SetFontInputFocus(bool),
    SetFontInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearFontInput,
}

pub type CoreTerminalCallback = Rc<dyn Fn(CoreTerminalAction, &mut Window, &mut App)>;

/// Transient UI input state owned by Core's `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub struct CoreTerminalUiState {
    pub font_input: TextEditState,
    pub font_input_focused: bool,
    pub bold_as_bright: bool,
}

impl Default for CoreTerminalUiState {
    fn default() -> Self {
        Self {
            font_input: TextEditState::default(),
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
        .child(Divider::horizontal(comp))
        .child(render_clipboard_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(Divider::horizontal(comp))
        .child(render_window_and_title_section(
            terminal,
            ui_settings,
            i18n,
            theme,
            motion,
            on_action,
        ))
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

fn render_clipboard_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let cb_copy = on_action.clone();
    let next_copy = !terminal.copy_on_select;
    let cb_smart_c = on_action.clone();
    let next_smart_c = !terminal.smart_ctrl_c;
    let cb_ctrl_v = on_action.clone();
    let next_ctrl_v = !terminal.ctrl_v_paste;
    let cb_middle = on_action.clone();
    let next_middle = !terminal.middle_click_paste;
    let cb_osc52 = on_action.clone();
    let next_osc52 = !terminal.osc52_clipboard;

    let rc_choices = [
        RightClickAction::ContextMenu,
        RightClickAction::QuickCopyPaste,
        RightClickAction::Paste,
    ];
    let rc_idx = rc_choices
        .iter()
        .position(|&a| a == terminal.right_click_action)
        .unwrap_or(0);
    let rc_items = vec![
        SegmentedItem::new(
            i18n.t("core.clipboard.right_click.context_menu")
                .into_owned(),
        ),
        SegmentedItem::new(
            i18n.t("core.clipboard.right_click.quick_copy_paste")
                .into_owned(),
        ),
        SegmentedItem::new(i18n.t("core.clipboard.right_click.paste").into_owned()),
    ];
    let cb_rc = on_action.clone();
    let right_click_segmented =
        SegmentedControl::new("term-right-click-segmented", rc_items, rc_idx, comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = rc_choices.get(idx) {
                    cb_rc(CoreTerminalAction::SetRightClickAction(choice), window, cx);
                }
            });

    let mut toggles = div().w_full().flex().flex_col().gap(px(2.0)).child(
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
    );

    #[cfg(not(target_os = "macos"))]
    {
        toggles = toggles
            .child(
                ToggleRow::new(
                    "toggle-smart-ctrl-c",
                    i18n.t("core.toggle.smart_ctrl_c").into_owned(),
                    terminal.smart_ctrl_c,
                    comp,
                )
                .subtitle(i18n.t("core.toggle.smart_ctrl_c_desc").into_owned())
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_smart_c(CoreTerminalAction::SetSmartCtrlC(next_smart_c), window, cx);
                }),
            )
            .child(
                ToggleRow::new(
                    "toggle-ctrl-v-paste",
                    i18n.t("core.toggle.ctrl_v_paste").into_owned(),
                    terminal.ctrl_v_paste,
                    comp,
                )
                .subtitle(i18n.t("core.toggle.ctrl_v_paste_desc").into_owned())
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_ctrl_v(CoreTerminalAction::SetCtrlVPaste(next_ctrl_v), window, cx);
                }),
            );
    }

    #[cfg(target_os = "macos")]
    let _ = (cb_smart_c, next_smart_c, cb_ctrl_v, next_ctrl_v);

    toggles = toggles
        .child(
            ToggleRow::new(
                "toggle-middle-click-paste",
                i18n.t("core.toggle.middle_click_paste").into_owned(),
                terminal.middle_click_paste,
                comp,
            )
            .subtitle(i18n.t("core.toggle.middle_click_paste_desc").into_owned())
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_middle(
                    CoreTerminalAction::SetMiddleClickPaste(next_middle),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "toggle-osc52-clipboard",
                i18n.t("core.toggle.osc52_clipboard").into_owned(),
                terminal.osc52_clipboard,
                comp,
            )
            .subtitle(i18n.t("core.toggle.osc52_clipboard_desc").into_owned())
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_osc52(
                    CoreTerminalAction::SetOsc52Clipboard(next_osc52),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            i18n.t("core.clipboard.section").into_owned(),
            comp,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.t("core.clipboard.right_click_label").into_owned()),
                )
                .child(right_click_segmented),
        )
        .child(toggles)
        .into_any_element()
}

fn render_window_and_title_section(
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let close_choices = [
        WindowCloseBehavior::ConfirmWhenActive,
        WindowCloseBehavior::ExitImmediately,
    ];
    let close_idx = close_choices
        .iter()
        .position(|&b| b == ui_settings.window_close_behavior)
        .unwrap_or(0);
    let close_items = vec![
        SegmentedItem::new(i18n.t("core.window.close_behavior.confirm").into_owned()),
        SegmentedItem::new(i18n.t("core.window.close_behavior.exit_now").into_owned()),
    ];
    let cb_close = on_action.clone();
    let close_segmented =
        SegmentedControl::new("term-window-close-segmented", close_items, close_idx, comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = close_choices.get(idx) {
                    cb_close(
                        CoreTerminalAction::SetWindowCloseBehavior(choice),
                        window,
                        cx,
                    );
                }
            });

    let cb_show_cmd = on_action.clone();
    let next_show_cmd = !terminal.show_running_command_in_title;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            i18n.t("core.window.section").into_owned(),
            comp,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.t("core.window.close_behavior_label").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(i18n.t("core.window.close_behavior_desc").into_owned()),
                )
                .child(close_segmented),
        )
        .child(
            ToggleRow::new(
                "toggle-show-running-command-in-title",
                i18n.t("core.toggle.show_running_command_in_title")
                    .into_owned(),
                terminal.show_running_command_in_title,
                comp,
            )
            .subtitle(
                i18n.t("core.toggle.show_running_command_in_title_desc")
                    .into_owned(),
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_show_cmd(
                    CoreTerminalAction::SetShowRunningCommandInTitle(next_show_cmd),
                    window,
                    cx,
                );
            }),
        )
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
    let header = SectionHeader::new(i18n.t("core.profiles.section").into_owned(), comp)
        .badge(Badge::new(badge, comp))
        .trailing_element(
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
        .id("default-profile-list")
        .w_full()
        .max_h(px(220.0))
        .overflow_y_scroll()
        .rounded(px(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col();

    let is_auto = terminal.default_profile.is_none();
    let cb_auto = on_action.clone();
    let accent_hover_bg = comp.accent_subtle_hover();
    let auto_base_bg = if is_auto {
        theme.accent_subtle_bg
    } else {
        rgb_to_hsla(theme.palette.colors.surface, 0.0)
    };
    let auto_hover_bg = if is_auto {
        accent_hover_bg
    } else {
        theme.control_hover_bg
    };
    let auto_label = i18n.t("core.profiles.auto_default").into_owned();
    let auto_accent = theme.accent;
    let auto_text = theme.text;
    let auto_muted = theme.text_muted;
    list = list.child(with_hover_motion(
        "profile-default-auto-hover",
        true,
        motion,
        move |hover_t| {
            div()
                .id("profile-default-auto")
                .w_full()
                .min_h(px(34.0))
                .px(px(9.0))
                .py(px(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .bg(lerp_hsla(auto_base_bg, auto_hover_bg, hover_t))
                .cursor_pointer()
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
                            if is_auto { auto_accent } else { auto_muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .font_weight(if is_auto {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_auto { auto_text } else { auto_muted })
                                .whitespace_nowrap()
                                .truncate()
                                .child(auto_label),
                        ),
                )
                .child(if is_auto {
                    render_icon(IconName::Check, ICON_SM, auto_accent).into_any_element()
                } else {
                    div()
                        .w(px(ICON_SM))
                        .h(px(ICON_SM))
                        .flex_shrink_0()
                        .into_any_element()
                })
        },
    ));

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
                LocalProfileKind::Wsl => comp.warning,
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            let row_base_bg = if selected {
                theme.accent_subtle_bg
            } else {
                rgb_to_hsla(theme.palette.colors.surface, 0.0)
            };
            let row_hover_bg = if selected {
                accent_hover_bg
            } else {
                theme.control_hover_bg
            };
            let divider_hairline = theme.divider_hairline;
            let row_text = theme.text;
            let row_muted = theme.text_muted;
            let row_accent = theme.accent;
            let profile_name = profile.name.clone();
            let kind_label = profile.kind.label();
            let comp_copy = *comp;

            list = list.child(with_hover_motion(
                ("profile-default-row-hover", idx),
                true,
                motion,
                move |hover_t| {
                    div()
                        .id(("profile-default-row", idx))
                        .w_full()
                        .min_h(px(34.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .border_t_1()
                        .border_color(divider_hairline)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .bg(lerp_hsla(row_base_bg, row_hover_bg, hover_t))
                        .cursor_pointer()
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
                                        .text_color(if selected { row_text } else { row_muted })
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(profile_name),
                                )
                                .child(Badge::new(kind_label, &comp_copy)),
                        )
                        .child(if selected {
                            render_icon(IconName::Check, ICON_SM, row_accent).into_any_element()
                        } else {
                            div()
                                .w(px(ICON_SM))
                                .h(px(ICON_SM))
                                .flex_shrink_0()
                                .into_any_element()
                        })
                },
            ));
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
        .child(list.smooth_scroll())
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
    let is_default_chain = chain == TerminalSettings::default().font_chain().as_slice();
    let header = SectionHeader::new(i18n.t("core.font.section").into_owned(), comp)
        .trailing_element(
            Button::new(
                "font-chain-reset",
                i18n.t("core.action.reset").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .disabled(is_default_chain)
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

        let font_row_hover_bg = theme.control_hover_bg;
        let divider_hairline = theme.divider_hairline;
        let row_bg_primary = theme.accent_subtle_bg;
        let row_bg_pill = theme.pill_bg;
        let row_accent = theme.accent;
        let row_text = theme.text;
        let row_muted = theme.text_muted;
        let family_label = family.clone();
        let comp_copy = *comp;
        let motion_copy = *motion;
        let move_up_tip = i18n.t("core.tooltip.font_move_up").into_owned();
        let move_down_tip = i18n.t("core.tooltip.font_move_down").into_owned();
        let remove_tip = i18n.t("core.tooltip.font_remove").into_owned();

        let row = with_hover_motion(
            ("font-chain-row-hover", idx),
            true,
            motion,
            move |hover_t| {
                let mut row = div()
                    .id(("font-chain-row", idx))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .bg(lerp_hsla(
                        gpui::transparent_black(),
                        font_row_hover_bg,
                        hover_t,
                    ))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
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
                                        row_bg_primary
                                    } else {
                                        row_bg_pill
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_primary { row_accent } else { row_muted })
                                    .child(format!("{}", idx + 1)),
                            )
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
                                            .min_w(px(0.0))
                                            .text_size(px(12.0))
                                            .font_weight(if is_primary {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(row_text)
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(family_label),
                                    )
                                    .child(Badge::new(role_label, &comp_copy).tone(
                                        if is_primary {
                                            Tone::Accent
                                        } else {
                                            Tone::Neutral
                                        },
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .flex_shrink_0()
                            .child(
                                IconButton::new(
                                    ("font-move-up", idx),
                                    IconName::ArrowUp,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_up)
                                .tooltip(move_up_tip)
                                .motion(motion_copy)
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
                                IconButton::new(
                                    ("font-move-down", idx),
                                    IconName::ArrowDown,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_down)
                                .tooltip(move_down_tip)
                                .motion(motion_copy)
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
                                IconButton::new(("font-remove", idx), IconName::Close, &comp_copy)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(ICON_SM)
                                    .disabled(!can_remove)
                                    .tooltip(remove_tip)
                                    .motion(motion_copy)
                                    .on_click(move |window, cx| {
                                        cb_remove(
                                            CoreTerminalAction::RemoveFontAt(idx),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                    );

                if idx > 0 {
                    row = row.border_t_1().border_color(divider_hairline);
                }
                row
            },
        );
        chain_list = chain_list.child(row);
    }

    let font_focused = ui.font_input_focused;
    let pending_family = ui.font_input.text().trim().to_string();
    let is_empty_input = pending_family.is_empty();
    let cb_focus = on_action.clone();
    let cb_select = on_action.clone();
    let cb_clear = on_action.clone();
    let cb_add = on_action.clone();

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

    let font_input_field = TextInput::from_state("custom-font-input", &ui.font_input, comp)
        .placeholder(i18n.t("core.font.input_placeholder").into_owned())
        .focused(font_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.t("core.tooltip.clear").into_owned())
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            cb_select(
                CoreTerminalAction::SetFontInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearFontInput, window, cx);
        });

    let add_row = div()
        .w_full()
        .flex()
        .items_stretch()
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
            SectionHeader::new(i18n.t("core.font.size_section").into_owned(), comp)
                .trailing_element(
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
                    .min_value_width(52.0)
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
            SectionHeader::new(i18n.t("core.font.line_height_section").into_owned(), comp)
                .trailing_element(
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
                    .min_value_width(52.0)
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
    let comp = &theme.components;
    let shapes = [
        CursorShape::Block,
        CursorShape::Beam,
        CursorShape::Underline,
    ];
    let labels = [
        i18n.t("core.cursor.shape.block").into_owned(),
        i18n.t("core.cursor.shape.beam").into_owned(),
        i18n.t("core.cursor.shape.underline").into_owned(),
    ];
    let active_idx = shapes
        .iter()
        .position(|&shape| shape == terminal.cursor_style)
        .unwrap_or(0);

    let items: Vec<SegmentedItem> = shapes
        .into_iter()
        .zip(labels)
        .enumerate()
        .map(|(idx, (shape, label))| {
            let glyph_color = if idx == active_idx {
                comp.accent
            } else {
                comp.text_muted
            };
            let geometric_glyph: AnyElement = match shape {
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
            SegmentedItem::new(label).leading(geometric_glyph)
        })
        .collect();

    let cb = on_action.clone();
    let track = SegmentedControl::new("cursor-style-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&shape) = shapes.get(idx) {
                cb(CoreTerminalAction::SetCursorStyle(shape), window, cx);
            }
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(SectionHeader::new(
            i18n.t("core.cursor.style_section").into_owned(),
            comp,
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
                        .trailing(if rate_disabled {
                            "—".to_string()
                        } else {
                            format!("{} ms", terminal.cursor_blink_rate_ms)
                        }),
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
                .active(log_config.level == lvl && log_config.enabled)
                .disabled(!log_config.enabled)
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
            Card::new(comp).padding(10.0).motion(*motion).child(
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
                        .icon(IconName::Folder)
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
