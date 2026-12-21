//! `Themes` settings tab: 2-column theme preset selector with 7-swatch color bars,
//! category filters (`All`, `Dark`, `Light`, `Custom`), and duplicate/reset/TOML/JSON
//! clipboard export & import actions.

use crate::importers::{ContrastWarningKind, ThemeImportFormat};
use crate::registry::ThemeRegistry;
use crate::state::{ThemeFilter, ThemesMessage, ThemesSharedState, ThemesUiState};
use crate::{PLUGIN_ID, effective_motion};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::{I18nSnapshot, RgbColor, ThemePalette, ThemeTone, relative_luminance};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, Divider, Elevation, EmptyState,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SelectableCard, StatusDot,
    SwatchPill, TextInput, ToggleRow,
};
use pawsh_ui::{
    ControlSize, HostActionSink, IconName, MotionPolicy, ResolvedTheme, Tone, WorkspaceRenderView,
    rgb_to_hsla,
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
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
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
                Badge::new(rgb.to_hex(), ct)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .bordered(true)
                    .tone(if enabled { Tone::Accent } else { Tone::Neutral }),
            )
    } else {
        div()
            .w_full()
            .px(px(6.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(StatusDot::from_tone(Tone::Neutral, ct).size(8.0))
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

    Card::new(ct)
        .tone(Tone::Neutral)
        .padding(6.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    ToggleRow::new(
                        format!("{id_prefix}-toggle"),
                        i18n.t("themes.system_accent.title").into_owned(),
                        enabled,
                        ct,
                    )
                    .subtitle(i18n.t("themes.system_accent.desc").into_owned())
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        ThemesMessage::SetUseSystemAccent(!enabled),
                    )),
                )
                .child(status_row),
        )
        .into_any_element()
}

/// Renders an inline status/error toast banner when `toast_message` is set.
pub fn render_toast_banner(
    toast: Option<&(String, bool)>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let (message, is_error) = toast?;
    let (tone, icon) = if *is_error {
        (Tone::Danger, IconName::ShieldAlert)
    } else {
        (Tone::Accent, IconName::Sparkles)
    };

    Some(
        Banner::new("themes-toast-banner", message.clone(), &theme.components)
            .tone(tone)
            .icon(icon)
            .dismiss(
                IconName::Close,
                dispatch_msg(sink, ThemesMessage::ClearToast),
            )
            .dismiss_tooltip(i18n.t("themes.tooltip.close").into_owned())
            .motion(motion)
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
    let ct = &theme.components;
    let motion = effective_motion(view);
    let i18n = view.i18n.as_ref();
    let registry = &shared.registry;
    let active_theme_id = shared.effective_theme_id_for_tone(view.system_tone);
    let all_themes = registry.list();
    let filtered: Vec<&ThemePalette> = all_themes
        .iter()
        .copied()
        .filter(|t| ui.theme_filter.matches(t))
        .collect();

    // Follow System Appearance section
    let follow_system_section =
        render_follow_system_section(shared, &all_themes, view, motion, sink);

    // Animated segmented category filter bar (`All`, `Dark`, `Light`, `Custom`)
    let mut active_filter_idx = 0usize;
    let filter_items: Vec<SegmentedItem> = ThemeFilter::ALL
        .iter()
        .enumerate()
        .map(|(idx, &filter)| {
            if ui.theme_filter == filter {
                active_filter_idx = idx;
            }
            let count = all_themes.iter().filter(|t| filter.matches(t)).count();
            let label = if filter == ThemeFilter::All {
                let count_s = count.to_string();
                i18n.t_args("themes.filter.all", &[("count", &count_s)])
            } else {
                i18n.t(filter.i18n_key()).into_owned()
            };
            SegmentedItem::new(label)
                .on_select(dispatch_msg(sink, ThemesMessage::SetThemeFilter(filter)))
        })
        .collect();

    let filter_control = SegmentedControl::new(
        "theme-filter-segmented",
        filter_items,
        active_filter_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion);

    // 2-column theme selector grid (equal-height CardRow + SelectableCard with 7-swatch strip)
    let mut grid = div().w_full().flex().flex_col().gap(px(8.0));
    if filtered.is_empty() {
        let empty_dup_id = active_theme_id.to_string();
        grid = grid.child(
            Card::new(ct).padding(4.0).motion(motion).child(
                EmptyState::new(i18n.t("themes.empty.custom.title").into_owned(), ct)
                    .description(i18n.t("themes.empty.custom.desc").into_owned())
                    .icon(IconName::Palette)
                    .action(
                        i18n.t("themes.empty.custom.action").into_owned(),
                        dispatch_msg(sink, ThemesMessage::DuplicateTheme(empty_dup_id)),
                    )
                    .motion(motion),
            ),
        );
    } else {
        for (row_idx, pair) in filtered.chunks(2).enumerate() {
            let mut row = CardRow::new().gap(8.0);
            for (col_idx, preset) in pair.iter().enumerate() {
                let card_idx = row_idx * 2 + col_idx;
                let is_active = preset.id == active_theme_id;
                row = row.child(render_theme_card(
                    card_idx, preset, is_active, i18n, theme, motion, sink,
                ));
            }
            if pair.len() == 1 {
                row = row.child(div().w_full());
            }
            grid = grid.child(row);
        }
    }

    // Inline management actions: Duplicate, Reset/Delete, Copy TOML, Copy JSON, Paste (TOML/JSON)
    let active_id_dup = active_theme_id.to_string();
    let active_id_reset = active_theme_id.to_string();
    let is_custom_active = !ThemeRegistry::is_builtin_id(active_theme_id);
    let is_modified_builtin = registry.is_modified_builtin(active_theme_id);
    let can_reset = is_custom_active || is_modified_builtin || shared.use_system_accent;
    let active_theme_name = registry
        .get(active_theme_id)
        .map_or_else(|| theme.palette.name.clone(), |t| t.name.clone());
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
    let reset_variant = if is_custom_active {
        ButtonVariant::DangerOutline
    } else {
        ButtonVariant::Secondary
    };

    let actions_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            Button::new(
                "theme-btn-duplicate",
                i18n.t("themes.btn.duplicate").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                ThemesMessage::DuplicateTheme(active_id_dup),
            )),
        )
        .child(
            Button::new("theme-btn-reset", reset_label, ct)
                .variant(reset_variant)
                .size(ControlSize::Sm)
                .icon(reset_icon)
                .disabled(!can_reset)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::ResetTheme(active_id_reset),
                )),
        )
        .child(
            Button::new(
                "theme-btn-export-toml",
                i18n.t("themes.btn.copy_toml").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Copy)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ExportActiveThemeToml)),
        )
        .child(
            Button::new(
                "theme-btn-export-json",
                i18n.t("themes.btn.copy_json").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Copy)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ExportActiveThemeJson)),
        )
        .child(
            Button::new(
                "theme-btn-import",
                i18n.t("themes.btn.paste").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard)),
        );

    let mut active_header =
        SectionHeader::new(i18n.t("themes.section.active_theme").into_owned(), ct)
            .trailing(active_theme_name);
    if is_custom_active {
        active_header = active_header
            .badge(Badge::new(i18n.t("themes.badge.custom").into_owned(), ct).tone(Tone::Accent));
    } else if is_modified_builtin {
        active_header = active_header.badge(
            Badge::new(i18n.t("themes.badge.modified").into_owned(), ct).tone(Tone::Warning),
        );
    }

    let mut root = div().w_full().flex().flex_col().gap(px(12.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), i18n, theme, motion, sink)
    {
        root = root.child(banner);
    }

    let community_import_section = render_community_import_section(ui, i18n, theme, motion, sink);

    root.child(follow_system_section)
        .child(Divider::horizontal(ct))
        .child(filter_control)
        .child(grid)
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(active_header)
                .child(actions_row),
        )
        .child(Divider::horizontal(ct))
        .child(community_import_section)
        .into_any_element()
}

fn render_community_import_section(
    ui: &ThemesUiState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;

    let mut format_chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for (idx, &fmt) in ThemeImportFormat::SELECTABLE.iter().enumerate() {
        let active = ui.import_format == fmt;
        format_chips = format_chips.child(
            Chip::new(
                format!("theme-import-fmt-{idx}"),
                i18n.t(fmt.i18n_key()).into_owned(),
                ct,
            )
            .active(active)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::SetImportFormat(fmt))),
        );
    }

    let sel_sink = Rc::clone(sink);
    let path_input = TextInput::from_state("theme-import-path-input", &ui.import_path_input, ct)
        .placeholder(i18n.t("themes.import.path_placeholder").into_owned())
        .focused(ui.import_path_focused)
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(sink, ThemesMessage::SetImportPathFocus(true)))
        .on_clear(dispatch_msg(sink, ThemesMessage::ClearImportPath))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    ThemesMessage::SetImportPathSelection { anchor, cursor },
                ),
                window,
                cx,
            );
        });

    let buttons_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            Button::new(
                "theme-import-file-btn",
                i18n.t("themes.import.btn_file").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Folder)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromFileInput)),
        )
        .child(
            Button::new(
                "theme-import-clip-btn",
                i18n.t("themes.import.btn_clipboard").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Download)
            .motion(motion)
            .on_click(dispatch_msg(sink, ThemesMessage::ImportThemeFromClipboard)),
        );

    let mut card = Card::new(ct)
        .padding(10.0)
        .gap(8.0)
        .elevation(Elevation::Control)
        .motion(motion)
        .child(
            div()
                .text_size(px(11.0))
                .text_color(ct.text_muted)
                .child(i18n.t("themes.import.supported_hint").into_owned()),
        )
        .child(format_chips)
        .child(path_input)
        .child(buttons_row);

    if let Some(ref fb) = ui.last_import_feedback {
        let fmt_label = i18n.t(fb.detected_format.i18n_key());
        let term_s = format!("{:.1}", fb.terminal_contrast);
        let ui_s = format!("{:.1}", fb.ui_contrast);
        let summary = i18n.t_args(
            "themes.import.detected_summary",
            &[
                ("format", fmt_label.as_ref()),
                ("term", &term_s),
                ("ui", &ui_s),
            ],
        );

        let has_warnings = !fb.warnings.is_empty();
        card = card.child(
            Banner::new("theme-import-summary-banner", summary, ct)
                .tone(if has_warnings {
                    Tone::Warning
                } else {
                    Tone::Success
                })
                .icon(if has_warnings {
                    IconName::ShieldAlert
                } else {
                    IconName::Check
                })
                .dismiss(
                    IconName::Close,
                    dispatch_msg(sink, ThemesMessage::ClearImportFeedback),
                )
                .dismiss_tooltip(i18n.t("themes.tooltip.close").into_owned())
                .motion(motion),
        );

        if fb.adjusted_slots_count > 0 {
            let cnt = fb.adjusted_slots_count.to_string();
            card = card.child(
                div()
                    .text_size(px(10.5))
                    .text_color(ct.text_muted)
                    .child(i18n.t_args("themes.import.adjusted_slots", &[("count", &cnt)])),
            );
        }

        for (w_idx, warn) in fb.warnings.iter().enumerate() {
            let warn_text = match warn {
                ContrastWarningKind::LowTerminalContrast { ratio } => {
                    let r_s = format!("{ratio:.1}");
                    i18n.t_args("themes.import.warning.low_term", &[("ratio", &r_s)])
                }
                ContrastWarningKind::LowUiContrast { ratio } => {
                    let r_s = format!("{ratio:.1}");
                    i18n.t_args("themes.import.warning.low_ui", &[("ratio", &r_s)])
                }
            };
            card = card.child(
                Banner::new(format!("theme-import-warn-{w_idx}"), warn_text, ct)
                    .tone(Tone::Warning)
                    .icon(IconName::ShieldAlert)
                    .motion(motion),
            );
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SectionHeader::new(i18n.t("themes.section.community_import").into_owned(), ct)
                .icon(IconName::Download)
                .trailing(ui.import_format.extension_hint()),
        )
        .child(card)
        .into_any_element()
}

fn render_follow_system_section(
    shared: &ThemesSharedState,
    all_themes: &[&ThemePalette],
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let i18n = view.i18n.as_ref();
    let tone_label = match view.system_tone {
        ThemeTone::Light => i18n.t("themes.tone.light"),
        ThemeTone::Dark => i18n.t("themes.tone.dark"),
    };

    let mut header = SectionHeader::new(i18n.t("themes.follow_system.section").into_owned(), ct);
    if shared.follow_system {
        header = header.trailing(i18n.t_args(
            "themes.follow_system.active_hint",
            &[("tone", tone_label.as_ref())],
        ));
    }

    let mut follow_card_body = div().w_full().flex().flex_col().gap(px(6.0)).child(
        ToggleRow::new(
            "theme-toggle-follow-system",
            i18n.t("themes.follow_system.title").into_owned(),
            shared.follow_system,
            ct,
        )
        .subtitle(i18n.t("themes.follow_system.desc").into_owned())
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            ThemesMessage::SetFollowSystem(!shared.follow_system),
        )),
    );

    if shared.follow_system {
        let light_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| t.is_light).collect();
        let dark_themes: Vec<&ThemePalette> =
            all_themes.iter().copied().filter(|t| !t.is_light).collect();

        let mut light_swatches = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (idx, preset) in light_themes.iter().enumerate() {
            let is_selected = preset.id == shared.light_theme_id;
            light_swatches = light_swatches.child(
                SwatchPill::new(
                    format!("follow-light-{idx}"),
                    rgb_to_hsla(preset.colors.accent, 1.0),
                    is_selected,
                    ct,
                )
                .label(preset.name.clone())
                .max_width(152.0)
                .tooltip(preset.name.clone())
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::SetLightTheme(preset.id.clone()),
                )),
            );
        }

        let mut dark_swatches = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (idx, preset) in dark_themes.iter().enumerate() {
            let is_selected = preset.id == shared.dark_theme_id;
            dark_swatches = dark_swatches.child(
                SwatchPill::new(
                    format!("follow-dark-{idx}"),
                    rgb_to_hsla(preset.colors.accent, 1.0),
                    is_selected,
                    ct,
                )
                .label(preset.name.clone())
                .max_width(152.0)
                .tooltip(preset.name.clone())
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::SetDarkTheme(preset.id.clone()),
                )),
            );
        }

        follow_card_body = follow_card_body
            .child(Divider::horizontal(ct).margin(1.0))
            .child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .pb(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(SectionHeader::new(
                                i18n.t("themes.follow_system.light_theme").into_owned(),
                                ct,
                            ))
                            .child(light_swatches),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(SectionHeader::new(
                                i18n.t("themes.follow_system.dark_theme").into_owned(),
                                ct,
                            ))
                            .child(dark_swatches),
                    ),
            );
    }

    let detected_accent = view.system_accent.or(shared.system_accent);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(
            Card::new(ct)
                .padding(6.0)
                .motion(motion)
                .child(follow_card_body),
        )
        .child(render_system_accent_card(
            "themes-system-accent",
            shared.use_system_accent,
            detected_accent,
            i18n,
            theme,
            motion,
            sink,
        ))
        .into_any_element()
}

/// Renders a theme card with animated [`SelectableCard`], check badge, and 7-swatch strip.
fn render_theme_card(
    card_idx: usize,
    preset: &ThemePalette,
    is_active: bool,
    i18n: &I18nSnapshot,
    app_theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &app_theme.components;
    let sink_click = Rc::clone(sink);
    let preset_id = preset.id.clone();
    let c = &preset.colors;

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
        .rounded(px(ct.radius_xs))
        .overflow_hidden()
        .border_1()
        .border_color(ct.border_overlay)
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

    SelectableCard::new(("theme-card", card_idx), is_active, ct)
        .padding(10.0)
        .fill_height(true)
        .compact_check(true)
        .check_icon(IconName::Check)
        .motion(motion)
        .on_click(move |window, cx| {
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
                .flex_1()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .pr(px(24.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.5))
                        .child(
                            div()
                                .min_w(px(0.0))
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
                                .min_w(px(0.0))
                                .text_size(px(10.5))
                                .text_color(app_theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(meta_caption),
                        ),
                )
                .child(swatch_bar),
        )
        .into_any_element()
}
