//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

use crate::terminal_pane::font_plan::{
    build_effective_font_plan, build_font_features, font_from_plan_with_features,
    parse_font_features_list,
};
use gpui::{
    AnyElement, App, BorrowAppContext, Font, FontWeight, Global, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, IconButton, NumericStepper,
    SectionHeader, SegmentedControl, SegmentedItem, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_config::{
    AudioBellMode, ClipboardReadPolicy, LogConfig, PasteSafetySettings, RightClickAction,
    TerminalSettings, UiSettings, WindowCloseBehavior,
};
use pawsh_core::{CursorBlinkStyle, CursorShape, I18nSnapshot, Locale, LogLevel};
use pawsh_motion::{MotionPolicy, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use std::path::{Path, PathBuf};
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

/// Extended Wave 2 terminal settings actions (font ligatures/OpenType features, OSC 52
/// clipboard read policy, multi-line paste safety, and audio bell mode).
///
/// Kept as a dedicated enum so existing exhaustive matches on [`CoreTerminalAction`] remain
/// 100% backward-compatible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalAdvancedAction {
    SetFontLigatures(bool),
    SetFontFeatures(Vec<String>),
    SetFontFeaturesInputFocus(bool),
    SetFontFeaturesInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearFontFeaturesInput,
    SetClipboardReadPolicy(ClipboardReadPolicy),
    SetPasteConfirmMultiline(bool),
    SetPasteMultilineThreshold(usize),
    SetPasteSkipWhenBracketedPaste(bool),
    SetPasteAlwaysConfirmInProtectedEnv(bool),
    SetAudioBellMode(AudioBellMode),
    SetAudioBellPathInputFocus(bool),
    SetAudioBellPathInputSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearAudioBellPathInput,
}

/// Optional GPUI [`Global`] handler registered by the workbench to handle
/// [`TerminalAdvancedAction`] updates synchronously in-memory and push appearance to all panes.
#[derive(Clone)]
pub struct TerminalAdvancedActionHandler(
    pub Rc<dyn Fn(TerminalAdvancedAction, &mut Window, &mut App)>,
);

impl Global for TerminalAdvancedActionHandler {}

/// Applies a [`TerminalAdvancedAction`] directly to a [`TerminalSettings`] instance.
///
/// Returns `true` when any persisted setting value changed.
pub fn apply_terminal_advanced_action(
    settings: &mut TerminalSettings,
    action: &TerminalAdvancedAction,
) -> bool {
    match action {
        TerminalAdvancedAction::SetFontLigatures(enabled) => {
            if settings.font_ligatures == *enabled {
                return false;
            }
            settings.font_ligatures = *enabled;
            true
        }
        TerminalAdvancedAction::SetFontFeatures(features) => {
            let normalized: Vec<String> = parse_font_features_list(&features.join(", "));
            if settings.font_features == normalized {
                return false;
            }
            settings.font_features = normalized;
            true
        }
        TerminalAdvancedAction::SetClipboardReadPolicy(policy) => {
            if settings.clipboard_read_policy == *policy {
                return false;
            }
            settings.clipboard_read_policy = *policy;
            true
        }
        TerminalAdvancedAction::SetPasteConfirmMultiline(enabled) => {
            if settings.paste_safety.confirm_multiline == *enabled {
                return false;
            }
            settings.paste_safety.confirm_multiline = *enabled;
            true
        }
        TerminalAdvancedAction::SetPasteMultilineThreshold(threshold) => {
            let clamped = (*threshold).clamp(
                PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
                PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
            );
            if settings.paste_safety.multiline_threshold == clamped {
                return false;
            }
            settings.paste_safety.multiline_threshold = clamped;
            true
        }
        TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(enabled) => {
            if settings.paste_safety.skip_when_bracketed_paste == *enabled {
                return false;
            }
            settings.paste_safety.skip_when_bracketed_paste = *enabled;
            true
        }
        TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(enabled) => {
            if settings.paste_safety.always_confirm_in_protected_env == *enabled {
                return false;
            }
            settings.paste_safety.always_confirm_in_protected_env = *enabled;
            true
        }
        TerminalAdvancedAction::SetAudioBellMode(mode) => {
            let sanitized = mode.sanitized();
            if settings.audio_bell == sanitized {
                return false;
            }
            settings.audio_bell = sanitized;
            true
        }
        TerminalAdvancedAction::SetFontFeaturesInputFocus(_)
        | TerminalAdvancedAction::SetFontFeaturesInputSelection { .. }
        | TerminalAdvancedAction::ClearFontFeaturesInput
        | TerminalAdvancedAction::SetAudioBellPathInputFocus(_)
        | TerminalAdvancedAction::SetAudioBellPathInputSelection { .. }
        | TerminalAdvancedAction::ClearAudioBellPathInput => false,
    }
}

fn dispatch_advanced_action(action: TerminalAdvancedAction, window: &mut Window, cx: &mut App) {
    if let Some(handler) = cx.try_global::<TerminalAdvancedActionHandler>().cloned() {
        (handler.0)(action, window, cx);
        return;
    }

    // Fallback when no explicit workbench handler is installed: persist cleanly via
    // `AppSharedContext::config_store` so external hot-reload / next load picks it up.
    if let Some(store) = cx
        .try_global::<crate::workspace_hub::AppSharedContext>()
        .map(|s| s.config_store.clone())
        && let Ok(mut cfg) = store.load_config()
        && apply_terminal_advanced_action(&mut cfg.terminal, &action)
    {
        if let Err(err) = store.save_config(&cfg) {
            tracing::warn!(error = %err, "failed to persist advanced terminal setting");
        } else if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
            cx.update_global::<crate::workspace_hub::AppSharedContext, _>(|shared, _| {
                shared.bump_ui_revision();
            });
        }
    }
}

/// Curated OpenType programming-font feature tags displayed as quick-toggle chips.
const OPENTYPE_FEATURE_CHIPS: &[(&str, &str, &str)] = &[
    ("calt", "Contextual Alternates", "上下文替代"),
    ("liga", "Standard Ligatures", "标准连字"),
    ("ss01", "Stylistic Set 01", "样式集 01"),
    ("ss02", "Stylistic Set 02", "样式集 02"),
    ("zero", "Slashed Zero", "斜杠零 0"),
    ("cv01", "Character Variant 01", "字形变体 01"),
    ("dlig", "Discretionary Ligatures", "可选连字"),
];

#[inline]
const fn bilingual(locale: Locale, en: &'static str, zh: &'static str) -> &'static str {
    match locale {
        Locale::ZhCn => zh,
        Locale::En => en,
    }
}

/// Transient UI input state owned by Core's `Terminal` preferences tab.
#[derive(Clone, Debug)]
pub struct CoreTerminalUiState {
    pub font_input: TextEditState,
    pub font_input_focused: bool,
    pub bold_as_bright: bool,
    pub font_features_input: TextEditState,
    pub font_features_focused: bool,
    pub audio_bell_path_input: TextEditState,
    pub audio_bell_path_focused: bool,
}

impl Default for CoreTerminalUiState {
    fn default() -> Self {
        Self {
            font_input: TextEditState::default(),
            font_input_focused: false,
            bold_as_bright: true,
            font_features_input: TextEditState::default(),
            font_features_focused: false,
            audio_bell_path_input: TextEditState::default(),
            audio_bell_path_focused: false,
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
            terminal,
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
        .child(render_font_ligatures_section(
            ui, terminal, i18n, theme, motion,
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
        .child(render_paste_safety_section(terminal, i18n, theme, motion))
        .child(Divider::horizontal(comp))
        .child(render_audio_bell_section(ui, terminal, i18n, theme, motion))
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

    let locale = i18n.locale();
    let policy_choices = [
        ClipboardReadPolicy::Disabled,
        ClipboardReadPolicy::Prompt,
        ClipboardReadPolicy::Allow,
    ];
    let policy_idx = policy_choices
        .iter()
        .position(|&p| p == terminal.clipboard_read_policy)
        .unwrap_or(0);
    let policy_items = vec![
        SegmentedItem::new(bilingual(locale, "Disabled", "禁用")),
        SegmentedItem::new(bilingual(locale, "Prompt", "每次询问")),
        SegmentedItem::new(bilingual(locale, "Allow", "允许")),
    ];
    let osc52_read_segmented = SegmentedControl::new(
        "term-osc52-read-policy-segmented",
        policy_items,
        policy_idx,
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&choice) = policy_choices.get(idx) {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetClipboardReadPolicy(choice),
                window,
                cx,
            );
        }
    });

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
        .child(
            div()
                .w_full()
                .pt(px(4.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(bilingual(
                            locale,
                            "OSC 52 Clipboard Read Policy",
                            "OSC 52 剪贴板读取策略",
                        )),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child(bilingual(
                            locale,
                            "Controls whether terminal programs may read your system clipboard via OSC 52 queries (Disabled by default for security).",
                            "控制终端应用是否允许通过 OSC 52 读取系统剪贴板（出于安全考虑默认禁用）。",
                        )),
                )
                .child(osc52_read_segmented),
        )
        .into_any_element()
}

fn render_font_ligatures_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let locale = i18n.locale();
    let next_ligatures = !terminal.font_ligatures;

    let mut feature_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));
    for (idx, &(tag, _en, _zh)) in OPENTYPE_FEATURE_CHIPS.iter().enumerate() {
        let active = terminal.font_features.iter().any(|f| f == tag);
        let current_features = terminal.font_features.clone();
        feature_chips = feature_chips.child(
            Chip::new(("ot-feature-chip", idx), tag, comp)
                .size(ControlSize::Sm)
                .active(active)
                .disabled(!terminal.font_ligatures)
                .motion(*motion)
                .on_click(move |window, cx| {
                    let mut next = current_features.clone();
                    if let Some(pos) = next.iter().position(|f| f == tag) {
                        next.remove(pos);
                    } else {
                        next.push(tag.to_string());
                    }
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetFontFeatures(next),
                        window,
                        cx,
                    );
                }),
        );
    }

    let display_features = if ui.font_features_focused || !ui.font_features_input.is_empty() {
        ui.font_features_input.clone()
    } else {
        let mut seeded = TextEditState::default();
        seeded.set_text(terminal.font_features.join(", "));
        seeded
    };
    let pending_csv = display_features.text().to_string();

    let features_input = TextInput::from_state("font-features-input", &display_features, comp)
        .placeholder("calt, liga, ss01")
        .focused(ui.font_features_focused)
        .disabled(!terminal.font_ligatures)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.t("core.tooltip.clear").into_owned())
        .motion(*motion)
        .on_focus(move |window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputFocus(true),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            dispatch_advanced_action(TerminalAdvancedAction::ClearFontFeaturesInput, window, cx);
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeatures(Vec::new()),
                window,
                cx,
            );
        });

    let apply_features_btn = Button::new(
        "apply-font-features-btn",
        bilingual(locale, "Apply", "应用"),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .disabled(!terminal.font_ligatures)
    .motion(*motion)
    .on_click(move |window, cx| {
        let parsed = parse_font_features_list(&pending_csv);
        dispatch_advanced_action(TerminalAdvancedAction::SetFontFeatures(parsed), window, cx);
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            ToggleRow::new(
                "toggle-font-ligatures",
                bilingual(locale, "Programming Font Ligatures", "编程字体连字"),
                terminal.font_ligatures,
                comp,
            )
            .subtitle(bilingual(
                locale,
                "Render OpenType ligatures (e.g. ->, !==, >=) via shaped rendering; keeps zero-shaping fast path when disabled.",
                "启用 OpenType 连字渲染（如 ->、!==、>=）；关闭时保持零塑形高速渲染通道。",
            ))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetFontLigatures(next_ligatures),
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
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(bilingual(
                            locale,
                            "OpenType Font Features (calt, liga, ss01)",
                            "OpenType 字体特性（calt, liga, ss01）",
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_stretch()
                        .gap(px(6.0))
                        .child(div().flex_1().min_w(px(0.0)).child(features_input))
                        .child(apply_features_btn),
                )
                .child(feature_chips),
        )
        .into_any_element()
}

fn render_paste_safety_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let locale = i18n.locale();
    let safety = &terminal.paste_safety;

    let next_confirm = !safety.confirm_multiline;
    let next_skip_bracketed = !safety.skip_when_bracketed_paste;
    let next_always_protected = !safety.always_confirm_in_protected_env;

    let threshold = safety.multiline_threshold.clamp(
        PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
        PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
    );
    let dec_val = threshold
        .saturating_sub(1)
        .max(PasteSafetySettings::MIN_MULTILINE_THRESHOLD);
    let inc_val = threshold
        .saturating_add(1)
        .min(PasteSafetySettings::MAX_MULTILINE_THRESHOLD);

    let threshold_presets: [usize; 4] = [2, 3, 5, 10];
    let mut preset_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, lines) in threshold_presets.into_iter().enumerate() {
        let label = match locale {
            Locale::ZhCn => format!("{lines} 行"),
            Locale::En => format!("{lines} lines"),
        };
        preset_chips = preset_chips.child(
            Chip::new(("paste-threshold-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(threshold == lines)
                .motion(*motion)
                .on_click(move |window, cx| {
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetPasteMultilineThreshold(lines),
                        window,
                        cx,
                    );
                }),
        );
    }

    let threshold_display = match locale {
        Locale::ZhCn => format!("{threshold} 行"),
        Locale::En => format!("{threshold} lines"),
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            bilingual(locale, "Multi-Line Paste Safety", "多行粘贴安全防护"),
            comp,
        ))
        .child(
            ToggleRow::new(
                "toggle-paste-confirm-multiline",
                bilingual(locale, "Confirm Multi-Line Paste", "多行粘贴前弹窗确认"),
                safety.confirm_multiline,
                comp,
            )
            .subtitle(bilingual(
                locale,
                "Show a preview dialog with Paste / Paste Single Line / Cancel before sending multi-line clipboard content.",
                "粘贴多行文本前显示预览弹窗，支持直接粘贴、合并单行粘贴或取消。",
            ))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteConfirmMultiline(next_confirm),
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
                .gap(px(6.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(bilingual(
                                    locale,
                                    "Minimum Line Count Threshold",
                                    "触发确认的最小行数",
                                )),
                        )
                        .child(
                            NumericStepper::new(
                                "paste-threshold-stepper",
                                threshold_display,
                                IconName::Minimize,
                                IconName::Plus,
                                comp,
                            )
                            .tooltips(
                                i18n.t("core.tooltip.decrease").into_owned(),
                                i18n.t("core.tooltip.increase").into_owned(),
                            )
                            .size(ControlSize::Sm)
                            .min_value_width(58.0)
                            .can_decrement(threshold > PasteSafetySettings::MIN_MULTILINE_THRESHOLD)
                            .can_increment(threshold < PasteSafetySettings::MAX_MULTILINE_THRESHOLD)
                            .motion(*motion)
                            .on_decrement(move |window, cx| {
                                dispatch_advanced_action(
                                    TerminalAdvancedAction::SetPasteMultilineThreshold(dec_val),
                                    window,
                                    cx,
                                );
                            })
                            .on_increment(move |window, cx| {
                                dispatch_advanced_action(
                                    TerminalAdvancedAction::SetPasteMultilineThreshold(inc_val),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(preset_chips),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-skip-bracketed",
                bilingual(
                    locale,
                    "Skip When Bracketed Paste Is Active",
                    "启用括号粘贴模式时跳过确认",
                ),
                safety.skip_when_bracketed_paste,
                comp,
            )
            .subtitle(bilingual(
                locale,
                "Bypass confirmation when the active shell or editor enables DECSET 2004 bracketed paste.",
                "当当前 Shell 或编辑器启用 DECSET 2004 括号粘贴保护时自动跳过弹窗。",
            ))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(next_skip_bracketed),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-always-protected",
                bilingual(
                    locale,
                    "Always Confirm in Protected Environments",
                    "受保护环境 (PROD/STAGING) 中始终确认",
                ),
                safety.always_confirm_in_protected_env,
                comp,
            )
            .subtitle(bilingual(
                locale,
                "Require confirmation for multi-line pastes in PROD/STAGING sessions even when bracketed paste is active.",
                "在 PROD/STAGING 生产或预发会话中，即使启用了括号粘贴仍强制确认。",
            ))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(
                        next_always_protected,
                    ),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

fn render_audio_bell_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let locale = i18n.locale();

    let (active_idx, current_custom_path) = match &terminal.audio_bell {
        AudioBellMode::Off => (0usize, String::new()),
        AudioBellMode::System => (1usize, String::new()),
        AudioBellMode::Custom(path) => (2usize, path.to_string_lossy().into_owned()),
    };

    let bell_items = vec![
        SegmentedItem::new(bilingual(locale, "Off", "关闭")),
        SegmentedItem::new(bilingual(locale, "System", "系统提示音")),
        SegmentedItem::new(bilingual(locale, "Custom", "自定义音频")),
    ];

    let saved_path_for_switch = if !ui.audio_bell_path_input.text().trim().is_empty() {
        ui.audio_bell_path_input.text().trim().to_string()
    } else if !current_custom_path.is_empty() {
        current_custom_path.clone()
    } else {
        "bell.wav".to_string()
    };

    let bell_segmented =
        SegmentedControl::new("term-audio-bell-segmented", bell_items, active_idx, comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                let next_mode = match idx {
                    0 => AudioBellMode::Off,
                    1 => AudioBellMode::System,
                    _ => AudioBellMode::Custom(PathBuf::from(saved_path_for_switch.clone())),
                };
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(next_mode),
                    window,
                    cx,
                );
            });

    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(
            bilingual(locale, "Audio Bell", "声音响铃 (BEL)"),
            comp,
        ))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(bilingual(
                    locale,
                    "Choose audible feedback played when a terminal emits BEL (0x07).",
                    "选择终端触发 BEL (0x07) 响铃信号时的声音提示方式。",
                )),
        )
        .child(bell_segmented);

    if matches!(terminal.audio_bell, AudioBellMode::Custom(_)) {
        let display_path = if ui.audio_bell_path_focused || !ui.audio_bell_path_input.is_empty() {
            ui.audio_bell_path_input.clone()
        } else {
            let mut seeded = TextEditState::default();
            seeded.set_text(current_custom_path);
            seeded
        };
        let pending_path = display_path.text().trim().to_string();

        let path_input = TextInput::from_state("audio-bell-path-input", &display_path, comp)
            .placeholder(bilingual(
                locale,
                "/path/to/bell.wav",
                "输入自定义 WAV / 音频文件路径",
            ))
            .focused(ui.audio_bell_path_focused)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.t("core.tooltip.clear").into_owned())
            .motion(*motion)
            .on_focus(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputFocus(true),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::ClearAudioBellPathInput,
                    window,
                    cx,
                );
            });

        let apply_path_btn = Button::new(
            "apply-audio-bell-path-btn",
            bilingual(locale, "Apply", "应用"),
            comp,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .disabled(pending_path.is_empty())
        .motion(*motion)
        .on_click(move |window, cx| {
            if !pending_path.is_empty() {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
                        pending_path.clone(),
                    ))),
                    window,
                    cx,
                );
            }
        });

        section = section.child(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(px(6.0))
                .child(div().flex_1().min_w(px(0.0)).child(path_input))
                .child(apply_path_btn),
        );
    }

    section.into_any_element()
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
    terminal: &TerminalSettings,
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

    let specimen = render_multi_script_specimen(chain, terminal, i18n, theme);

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
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let preview_font =
        specimen_font_for_chain(chain, terminal.font_ligatures, &terminal.font_features);
    let preview_px = terminal.font_size.clamp(11.5, 15.5);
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
                        .child("· 0O1lI -> !== >= :: Ok(())"),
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

fn specimen_font_for_chain(
    chain: &[String],
    ligatures_enabled: bool,
    font_features: &[String],
) -> Font {
    let plan = build_effective_font_plan(
        chain,
        &["Menlo", "Consolas", "PingFang SC", "Monospace"],
        |name| Some(name.to_string()),
        |name| !is_icon_only_font(name),
    );
    let features = build_font_features(ligatures_enabled, font_features);
    font_from_plan_with_features(&plan, false, false, features)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_terminal_advanced_action_updates_ligatures_policy_paste_safety_and_audio_bell() {
        let mut settings = TerminalSettings::default();
        assert!(!settings.font_ligatures);
        assert_eq!(
            settings.clipboard_read_policy,
            ClipboardReadPolicy::Disabled
        );
        assert_eq!(settings.audio_bell, AudioBellMode::Off);

        // Ligatures + OpenType features
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontLigatures(true),
        ));
        assert!(settings.font_ligatures);
        assert!(!apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontLigatures(true),
        ));
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetFontFeatures(vec![
                "calt, liga".to_string(),
                "ss01".to_string(),
                "bad".to_string(),
            ]),
        ));
        assert_eq!(settings.font_features, vec!["calt", "liga", "ss01"]);

        // OSC 52 clipboard read policy
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetClipboardReadPolicy(ClipboardReadPolicy::Prompt),
        ));
        assert_eq!(settings.clipboard_read_policy, ClipboardReadPolicy::Prompt);

        // Multi-line paste safety settings + clamping
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(5000),
        ));
        assert_eq!(
            settings.paste_safety.multiline_threshold,
            PasteSafetySettings::MAX_MULTILINE_THRESHOLD
        );
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
        ));
        assert_eq!(
            settings.paste_safety.multiline_threshold,
            PasteSafetySettings::MIN_MULTILINE_THRESHOLD
        );
        assert!(!apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
        ));
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(true),
        ));
        assert!(settings.paste_safety.skip_when_bracketed_paste);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(false),
        ));
        assert!(!settings.paste_safety.always_confirm_in_protected_env);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetPasteConfirmMultiline(false),
        ));
        assert!(!settings.paste_safety.confirm_multiline);

        // Audio bell mode + blank custom path sanitization
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::System),
        ));
        assert_eq!(settings.audio_bell, AudioBellMode::System);
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
                "/tmp/ding.wav",
            ))),
        ));
        assert_eq!(
            settings.audio_bell,
            AudioBellMode::Custom(PathBuf::from("/tmp/ding.wav"))
        );
        assert!(apply_terminal_advanced_action(
            &mut settings,
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from("   "))),
        ));
        assert_eq!(settings.audio_bell, AudioBellMode::Off);
    }

    #[test]
    fn bilingual_helper_covers_en_and_zh_cn_cleanly() {
        assert_eq!(bilingual(Locale::En, "Prompt", "每次询问"), "Prompt");
        assert_eq!(bilingual(Locale::ZhCn, "Prompt", "每次询问"), "每次询问");
    }
}
