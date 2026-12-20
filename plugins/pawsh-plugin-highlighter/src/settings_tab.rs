//! `Output Highlighting` Preferences tab contributed by `pawsh.highlighter`.
//!
//! Provides:
//! - Master enable toggle + live active-rule / regex-error counters
//! - One-click built-in preset pack toggles (`Log Levels`, `HTTP Status`, `Network & IDs`,
//!   `Git Diff`, `Reset Defaults`)
//! - Live highlighted terminal preview powered directly by [`HighlighterEngine`]
//! - Interactive rule list with inline editor (name, pattern + live regex error feedback,
//!   keyword/regex mode, case-insensitive/whole-word options, bold/italic/underline styles,
//!   foreground/background color swatches + hex input, priority controls, add/delete)

use crate::engine::{
    CompileError, HighlightRule, HighlighterConfig, HighlighterEngine, PresetGroup, RuleKind,
    build_col_map, is_preset_group_active, validate_rule_pattern,
};
use crate::{EditField, HighlighterMessage, HighlighterUiState, PLUGIN_ID};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{HighlightSpan, RgbColor, RowHighlighter};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, WhenExt, WorkspaceRenderView, quiet_chip,
    quiet_icon_button, rgb_to_hsla, section_divider, section_header, segmented_option, toggle_row,
};
use std::rc::Rc;

const PREVIEW_LINES: &[&str] = &[
    "2026-06-15T12:34:56Z ERROR HTTP 502 from 10.0.4.21 https://api.prod.internal/v1",
    "2026-06-15T12:34:57Z WARN  req=550e8400-e29b-41d4-a716-446655440000 status 200 OK",
    "@@ -42,3 +42,4 @@ fn deploy() // INFO DEBUG TRACE",
    "+ enabled zero-alloc SIMD highlighter",
    "- legacy slow matcher removed",
];

const FG_SWATCHES: &[RgbColor] = &[
    RgbColor::new(248, 113, 113), // red
    RgbColor::new(251, 146, 60),  // orange
    RgbColor::new(251, 191, 36),  // amber
    RgbColor::new(74, 222, 128),  // green
    RgbColor::new(52, 211, 153),  // emerald
    RgbColor::new(45, 212, 191),  // teal
    RgbColor::new(34, 211, 238),  // cyan
    RgbColor::new(56, 189, 248),  // sky
    RgbColor::new(129, 140, 248), // indigo
    RgbColor::new(167, 139, 250), // violet
    RgbColor::new(244, 114, 182), // pink
    RgbColor::new(148, 163, 184), // slate
];

const BG_SWATCHES_DARK: &[RgbColor] = &[
    RgbColor::new(69, 10, 10),  // dark red
    RgbColor::new(127, 29, 29), // deep crimson
    RgbColor::new(69, 26, 3),   // dark amber
    RgbColor::new(6, 78, 59),   // dark emerald
    RgbColor::new(12, 74, 110), // dark sky
    RgbColor::new(49, 46, 129), // dark indigo
    RgbColor::new(76, 29, 149), // dark violet
    RgbColor::new(30, 41, 59),  // dark slate
];

const BG_SWATCHES_LIGHT: &[RgbColor] = &[
    RgbColor::new(254, 226, 226), // soft rose
    RgbColor::new(254, 243, 199), // soft amber
    RgbColor::new(209, 250, 229), // soft emerald
    RgbColor::new(204, 251, 241), // soft teal
    RgbColor::new(224, 242, 254), // soft sky
    RgbColor::new(224, 231, 255), // soft indigo
    RgbColor::new(237, 233, 254), // soft violet
    RgbColor::new(226, 232, 240), // soft slate
];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: HighlighterMessage,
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

/// Renders the `Output Highlighting` Preferences tab.
pub fn render_highlighter_tab(
    config: &HighlighterConfig,
    engine: &HighlighterEngine,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let compiled = engine.snapshot();
    let errors = compiled.errors();

    let enabled_count = config.rules.iter().filter(|r| r.enabled).count();
    let total_count = config.rules.len();
    let enabled_s = enabled_count.to_string();
    let total_s = total_count.to_string();
    let active_badge = view.t_args(
        "highlighter.status.rules_active",
        &[("active", &enabled_s), ("total", &total_s)],
    );

    // 1. Master toggle + summary pills
    let mut status_pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(theme.pill_bg)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(active_badge),
        );
    if !errors.is_empty() {
        let err_s = errors.len().to_string();
        let err_badge = view.t_args("highlighter.status.errors_count", &[("count", &err_s)]);
        status_pills = status_pills.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.16))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.danger)
                .child(err_badge),
        );
    }

    let master_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(toggle_row(
            "hl-master-toggle",
            view.t("highlighter.master.title").into_owned(),
            view.t("highlighter.master.desc").into_owned(),
            config.enabled,
            theme,
            dispatch_msg(sink, HighlighterMessage::SetMasterEnabled(!config.enabled)),
        ))
        .child(status_pills);

    // 2. Preset quick-action chips
    let mut preset_row = div().flex().items_center().flex_wrap().gap(px(6.0));
    for (idx, group) in PresetGroup::ALL.iter().copied().enumerate() {
        let active = is_preset_group_active(&config.rules, group);
        preset_row = preset_row.child(quiet_chip(
            format!("hl-preset-{idx}"),
            view.t(group.i18n_key()).into_owned(),
            active,
            false,
            theme,
            dispatch_msg(sink, HighlighterMessage::TogglePreset(group)),
        ));
    }
    preset_row = preset_row.child(quiet_chip(
        "hl-preset-reset",
        view.t("highlighter.preset.reset_defaults").into_owned(),
        false,
        false,
        theme,
        dispatch_msg(sink, HighlighterMessage::ResetDefaults),
    ));

    let presets_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            view.t("highlighter.section.presets").into_owned(),
            None,
            theme,
        ))
        .child(preset_row);

    // 3. Live highlighted terminal preview box
    let preview_section = render_live_preview(config.enabled, engine, view);

    // 4. Rules header + Add Rule button + interactive list
    let add_btn = quiet_chip(
        "hl-add-rule",
        format!("+ {}", view.t("highlighter.action.add_rule")),
        true,
        false,
        theme,
        dispatch_msg(sink, HighlighterMessage::AddRule),
    );
    let rules_header = div()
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
                .truncate()
                .child(view.t("highlighter.section.rules").into_owned()),
        )
        .child(div().flex_shrink_0().child(add_btn));

    let mut rules_list = div().w_full().flex().flex_col().gap(px(6.0));
    if config.rules.is_empty() {
        rules_list = rules_list.child(
            div()
                .w_full()
                .py(px(14.0))
                .px(px(12.0))
                .rounded(px(8.0))
                .bg(theme.control_bg)
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("highlighter.rule.empty").into_owned()),
        );
    } else {
        for (idx, rule) in config.rules.iter().enumerate() {
            let is_selected = ui.selected_rule_id.as_deref() == Some(rule.id.as_str());
            let rule_err = errors.iter().find(|e| e.rule_id == rule.id);
            rules_list = rules_list.child(render_rule_card(
                idx,
                rule,
                is_selected,
                rule_err,
                ui,
                view,
                sink,
            ));
        }
    }

    let rules_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(rules_header)
        .child(rules_list);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(master_section)
        .child(section_divider(theme))
        .child(presets_section)
        .child(section_divider(theme))
        .child(preview_section)
        .child(section_divider(theme))
        .child(rules_section)
        .into_any_element()
}

fn render_live_preview(
    master_enabled: bool,
    engine: &HighlighterEngine,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let mono_font: SharedString = view.terminal_settings.font_family.clone().into();
    let mut lines_col = div()
        .id("hl-live-preview")
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.term_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_x_scroll()
        .font_family(mono_font)
        .text_size(px(11.0))
        .flex()
        .flex_col()
        .gap(px(3.0));

    if master_enabled {
        let mut spans: Vec<HighlightSpan> = Vec::with_capacity(16);
        for &sample in PREVIEW_LINES {
            spans.clear();
            let col_map = if sample.is_ascii() {
                None
            } else {
                Some(build_col_map(sample))
            };
            engine.highlight_row(sample, col_map.as_deref(), &mut spans);
            lines_col = lines_col.child(render_highlighted_line(sample, &spans, theme));
        }
    } else {
        lines_col = lines_col.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("highlighter.preview.disabled_hint").into_owned()),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            view.t("highlighter.section.preview").into_owned(),
            None,
            theme,
        ))
        .child(lines_col)
        .into_any_element()
}

fn render_highlighted_line(
    line: &str,
    spans: &[HighlightSpan],
    theme: &ResolvedTheme,
) -> AnyElement {
    if spans.is_empty() || !line.is_ascii() {
        return div()
            .w_full()
            .text_color(theme.term_fg)
            .whitespace_nowrap()
            .overflow_hidden()
            .child(line.to_string())
            .into_any_element();
    }

    let mut row = div().flex().flex_row().items_center().whitespace_nowrap();

    let len = line.len();
    let mut cursor = 0usize;

    for span in spans {
        let start = (span.start_col as usize).min(len);
        let end = (span.end_col as usize).min(len);
        if start > cursor {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(theme.term_fg)
                    .child(line[cursor..start].to_string()),
            );
        }
        if end > start {
            let fg = span.style.fg.map_or(theme.term_fg, |c| rgb_to_hsla(c, 1.0));
            let mut seg = div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(fg)
                .when(span.style.bold, |d| d.font_weight(FontWeight::BOLD))
                .when(span.style.italic, Styled::italic)
                .when(span.style.underline, Styled::underline);
            if let Some(bg) = span.style.bg {
                seg = seg.px(px(2.0)).rounded(px(3.0)).bg(rgb_to_hsla(bg, 1.0));
            }
            row = row.child(seg.child(line[start..end].to_string()));
        }
        cursor = cursor.max(end);
    }

    if cursor < len {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(theme.term_fg)
                .child(line[cursor..].to_string()),
        );
    }

    row.into_any_element()
}

fn render_rule_card(
    idx: usize,
    rule: &HighlightRule,
    is_selected: bool,
    compile_err: Option<&CompileError>,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let fg = rule.fg.map_or(theme.term_fg, |c| rgb_to_hsla(c, 1.0));
    let bg = rule.bg.map_or(theme.term_bg, |c| rgb_to_hsla(c, 1.0));

    let toggle_cb = dispatch_msg(sink, HighlighterMessage::ToggleRuleEnabled(rule.id.clone()));
    let select_cb = dispatch_msg(
        sink,
        HighlighterMessage::SelectRule(if is_selected {
            None
        } else {
            Some(rule.id.clone())
        }),
    );
    let delete_cb = dispatch_msg(sink, HighlighterMessage::DeleteRule(rule.id.clone()));

    let kind_label = match rule.kind {
        RuleKind::Keyword => "KW",
        RuleKind::Regex => "RE",
    };

    let sample_badge = div()
        .flex_shrink_0()
        .max_w(px(120.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .bg(bg)
        .border_1()
        .border_color(theme.subtle_border)
        .text_size(px(11.0))
        .text_color(fg)
        .whitespace_nowrap()
        .truncate()
        .when(rule.bold, |d| d.font_weight(FontWeight::BOLD))
        .when(rule.italic, Styled::italic)
        .when(rule.underline, Styled::underline)
        .child(if rule.name.is_empty() {
            rule.pattern.clone()
        } else {
            rule.name.clone()
        });

    let pattern_preview = if rule.pattern.chars().count() > 28 {
        let cut: String = rule.pattern.chars().take(28).collect();
        format!("{cut}…")
    } else {
        rule.pattern.clone()
    };

    let mut summary_row = div()
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.0))
                .min_w_0()
                .flex_1()
                // Rule enabled switch pill
                .child(
                    div()
                        .id(("hl-rule-toggle", idx))
                        .w(px(26.0))
                        .h(px(15.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .p(px(2.0))
                        .cursor_pointer()
                        .bg(if rule.enabled {
                            theme.accent
                        } else {
                            theme.control_active_bg
                        })
                        .flex()
                        .items_center()
                        .when(rule.enabled, Styled::justify_end)
                        .on_click(move |_, window, cx| toggle_cb(window, cx))
                        .child(
                            div()
                                .w(px(11.0))
                                .h(px(11.0))
                                .rounded_full()
                                .bg(rgb_to_hsla(RgbColor::WHITE, 0.96)),
                        ),
                )
                .child(
                    div()
                        .id(("hl-rule-select", idx))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| select_cb(window, cx))
                        .child(sample_badge)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(10.5))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(pattern_preview),
                        ),
                ),
        );

    let mut right_meta = div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(4.0))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(kind_label),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .text_size(px(9.5))
                .text_color(theme.text_muted)
                .child(format!("P{}", rule.priority)),
        );

    if compile_err.is_some() {
        right_meta = right_meta.child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(theme.danger),
        );
    }

    let edit_cb = dispatch_msg(
        sink,
        HighlighterMessage::SelectRule(if is_selected {
            None
        } else {
            Some(rule.id.clone())
        }),
    );
    right_meta = right_meta
        .child(quiet_icon_button(
            format!("hl-rule-edit-{idx}"),
            if is_selected {
                IconName::ChevronUp
            } else {
                IconName::Edit
            },
            ICON_SM,
            22.0,
            false,
            theme,
            edit_cb,
        ))
        .child(quiet_icon_button(
            format!("hl-rule-del-{idx}"),
            IconName::Trash,
            ICON_SM,
            22.0,
            false,
            theme,
            delete_cb,
        ));

    summary_row = summary_row.child(right_meta);

    let mut card = div()
        .w_full()
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(if is_selected {
            theme.elevated
        } else {
            theme.control_bg
        })
        .border_1()
        .border_color(if compile_err.is_some() {
            theme.danger
        } else if is_selected {
            theme.focus_ring
        } else {
            theme.subtle_border
        })
        .flex()
        .flex_col()
        .child(summary_row);

    if is_selected {
        card = card.child(render_rule_editor(rule, compile_err, ui, view, sink));
    }

    card.into_any_element()
}

fn render_rule_editor(
    rule: &HighlightRule,
    compile_err: Option<&CompileError>,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let live_err = compile_err.map(|e| e.message.clone()).or_else(|| {
        validate_rule_pattern(
            &rule.pattern,
            rule.kind,
            rule.case_insensitive,
            rule.whole_word,
        )
        .err()
    });

    let name_focused = ui.focused_field == Some(EditField::Name);
    let pattern_focused = ui.focused_field == Some(EditField::Pattern);
    let fg_hex_focused = ui.focused_field == Some(EditField::FgHex);
    let bg_hex_focused = ui.focused_field == Some(EditField::BgHex);

    // Name & Pattern text fields
    let name_field = render_text_box(
        "hl-edit-name",
        view.t("highlighter.field.name").into_owned(),
        &rule.name,
        view.t("highlighter.placeholder.name").into_owned(),
        name_focused,
        false,
        theme,
        dispatch_msg(sink, HighlighterMessage::FocusField(Some(EditField::Name))),
    );
    let pattern_field = render_text_box(
        "hl-edit-pattern",
        view.t("highlighter.field.pattern").into_owned(),
        &rule.pattern,
        view.t("highlighter.placeholder.pattern").into_owned(),
        pattern_focused,
        live_err.is_some(),
        theme,
        dispatch_msg(
            sink,
            HighlighterMessage::FocusField(Some(EditField::Pattern)),
        ),
    );

    // Kind segmented control (Keyword vs Regex)
    let kind_control = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(7.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "hl-kind-keyword",
            view.t("highlighter.kind.keyword").into_owned(),
            None,
            rule.kind == RuleKind::Keyword,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::SetRuleKind {
                    id: rule.id.clone(),
                    kind: RuleKind::Keyword,
                },
            ),
        ))
        .child(segmented_option(
            "hl-kind-regex",
            view.t("highlighter.kind.regex").into_owned(),
            None,
            rule.kind == RuleKind::Regex,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::SetRuleKind {
                    id: rule.id.clone(),
                    kind: RuleKind::Regex,
                },
            ),
        ));

    // Match options & style toggles
    let options_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(quiet_chip(
            "hl-opt-ci",
            view.t("highlighter.option.case_insensitive").into_owned(),
            rule.case_insensitive,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::ToggleRuleCaseInsensitive(rule.id.clone()),
            ),
        ))
        .child(quiet_chip(
            "hl-opt-word",
            view.t("highlighter.option.whole_word").into_owned(),
            rule.whole_word,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::ToggleRuleWholeWord(rule.id.clone()),
            ),
        ));

    let style_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(quiet_chip(
            "hl-style-bold",
            view.t("highlighter.style.bold").into_owned(),
            rule.bold,
            false,
            theme,
            dispatch_msg(sink, HighlighterMessage::ToggleRuleBold(rule.id.clone())),
        ))
        .child(quiet_chip(
            "hl-style-italic",
            view.t("highlighter.style.italic").into_owned(),
            rule.italic,
            false,
            theme,
            dispatch_msg(sink, HighlighterMessage::ToggleRuleItalic(rule.id.clone())),
        ))
        .child(quiet_chip(
            "hl-style-underline",
            view.t("highlighter.style.underline").into_owned(),
            rule.underline,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::ToggleRuleUnderline(rule.id.clone()),
            ),
        ));

    // Foreground & Background color swatch rows + hex input
    let fg_section = render_color_picker_row(
        "fg",
        view.t("highlighter.field.fg").into_owned(),
        view.t("highlighter.action.clear_color").into_owned(),
        rule.fg,
        &ui.fg_hex_input,
        fg_hex_focused,
        FG_SWATCHES,
        theme,
        &rule.id,
        true,
        sink,
    );
    let bg_swatches = if theme.palette.is_light {
        BG_SWATCHES_LIGHT
    } else {
        BG_SWATCHES_DARK
    };
    let bg_section = render_color_picker_row(
        "bg",
        view.t("highlighter.field.bg").into_owned(),
        view.t("highlighter.action.clear_color").into_owned(),
        rule.bg,
        &ui.bg_hex_input,
        bg_hex_focused,
        bg_swatches,
        theme,
        &rule.id,
        false,
        sink,
    );

    // Priority presets + stepper
    let priority_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(quiet_chip(
            "hl-prio-minus",
            "-5",
            false,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::AdjustRulePriority {
                    id: rule.id.clone(),
                    delta: -5,
                },
            ),
        ))
        .child(
            div()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .bg(theme.pill_bg)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(rule.priority.to_string()),
        )
        .child(quiet_chip(
            "hl-prio-plus",
            "+5",
            false,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::AdjustRulePriority {
                    id: rule.id.clone(),
                    delta: 5,
                },
            ),
        ))
        .child(quiet_chip(
            "hl-prio-high",
            view.t("highlighter.priority.high").into_owned(),
            rule.priority == 10,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::SetRulePriority {
                    id: rule.id.clone(),
                    priority: 10,
                },
            ),
        ))
        .child(quiet_chip(
            "hl-prio-normal",
            view.t("highlighter.priority.normal").into_owned(),
            rule.priority == 50,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::SetRulePriority {
                    id: rule.id.clone(),
                    priority: 50,
                },
            ),
        ))
        .child(quiet_chip(
            "hl-prio-low",
            view.t("highlighter.priority.low").into_owned(),
            rule.priority == 100,
            false,
            theme,
            dispatch_msg(
                sink,
                HighlighterMessage::SetRulePriority {
                    id: rule.id.clone(),
                    priority: 100,
                },
            ),
        ));

    let mut editor = div()
        .w_full()
        .px(px(10.0))
        .pb(px(10.0))
        .pt(px(6.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(name_field)
        .child(pattern_field);

    if let Some(err_msg) = live_err {
        let banner_text = if rule.pattern.is_empty() {
            view.t("highlighter.error.empty_pattern").into_owned()
        } else {
            view.t_args("highlighter.error.invalid_regex", &[("message", &err_msg)])
        };
        editor = editor.child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.14))
                .border_1()
                .border_color(rgb_to_hsla(theme.palette.colors.danger, 0.40))
                .text_size(px(10.5))
                .text_color(theme.danger)
                .child(banner_text),
        );
    }

    editor
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(field_label(
                    view.t("highlighter.field.kind").into_owned(),
                    theme,
                ))
                .child(kind_control),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(field_label(
                    view.t("highlighter.field.options").into_owned(),
                    theme,
                ))
                .child(options_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(field_label(
                    view.t("highlighter.field.style").into_owned(),
                    theme,
                ))
                .child(style_row),
        )
        .child(fg_section)
        .child(bg_section)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(field_label(
                    view.t("highlighter.field.priority").into_owned(),
                    theme,
                ))
                .child(priority_row),
        )
        .into_any_element()
}

fn field_label(label: String, theme: &ResolvedTheme) -> AnyElement {
    div()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .child(label)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_text_box(
    id: &'static str,
    label: String,
    value: &str,
    placeholder: String,
    focused: bool,
    has_error: bool,
    theme: &ResolvedTheme,
    on_focus: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let is_placeholder = value.is_empty() && !focused;
    let mut input = div()
        .id(id)
        .w_full()
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .cursor_text()
        .bg(theme.surface)
        .border_1()
        .border_color(if has_error {
            theme.danger
        } else if focused {
            theme.accent
        } else {
            theme.subtle_border
        })
        .flex()
        .items_center()
        .text_size(px(11.5))
        .text_color(if is_placeholder {
            theme.text_muted
        } else {
            theme.text
        })
        .on_click(move |_, window, cx| on_focus(window, cx));

    if is_placeholder {
        input = input.child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .child(placeholder),
        );
    } else {
        if !value.is_empty() {
            input = input.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(value.to_string()),
            );
        }
        if focused {
            input = input.child(
                div()
                    .w(px(1.5))
                    .h(px(13.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent),
            );
        }
    }

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(field_label(label, theme))
        .child(input)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_color_picker_row(
    prefix: &'static str,
    label: String,
    clear_label: String,
    current: Option<RgbColor>,
    hex_buf: &str,
    hex_focused: bool,
    swatches: &[RgbColor],
    theme: &ResolvedTheme,
    rule_id: &str,
    is_fg: bool,
    sink: &HostActionSink,
) -> AnyElement {
    let mut row = div().flex().items_center().flex_wrap().gap(px(5.0));

    // Clear ("None") chip
    let clear_msg = if is_fg {
        HighlighterMessage::SetRuleFg {
            id: rule_id.to_string(),
            color: None,
        }
    } else {
        HighlighterMessage::SetRuleBg {
            id: rule_id.to_string(),
            color: None,
        }
    };
    row = row.child(quiet_chip(
        format!("hl-{prefix}-none"),
        clear_label,
        current.is_none(),
        false,
        theme,
        dispatch_msg(sink, clear_msg),
    ));

    // Curated swatches
    for (i, &swatch) in swatches.iter().enumerate() {
        let selected = current == Some(swatch);
        let msg = if is_fg {
            HighlighterMessage::SetRuleFg {
                id: rule_id.to_string(),
                color: Some(swatch),
            }
        } else {
            HighlighterMessage::SetRuleBg {
                id: rule_id.to_string(),
                color: Some(swatch),
            }
        };
        let cb = dispatch_msg(sink, msg);
        row = row.child(
            div()
                .id((prefix, i))
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded(px(5.0))
                .cursor_pointer()
                .bg(rgb_to_hsla(swatch, 1.0))
                .border_1()
                .border_color(if selected {
                    theme.accent
                } else {
                    theme.subtle_border
                })
                .on_click(move |_, window, cx| cb(window, cx)),
        );
    }

    // Inline hex input box
    let focus_field = if is_fg {
        EditField::FgHex
    } else {
        EditField::BgHex
    };
    let focus_cb = dispatch_msg(sink, HighlighterMessage::FocusField(Some(focus_field)));
    let hex_display = if hex_focused {
        format!("{hex_buf}▏")
    } else if !hex_buf.is_empty() {
        hex_buf.to_string()
    } else {
        "#RRGGBB".to_string()
    };

    row = row.child(
        div()
            .id(format!("hl-{prefix}-hex"))
            .w(px(78.0))
            .h(px(22.0))
            .flex_shrink_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .px(px(6.0))
            .rounded(px(5.0))
            .cursor_text()
            .bg(theme.surface)
            .border_1()
            .border_color(if hex_focused {
                theme.accent
            } else {
                theme.subtle_border
            })
            .flex()
            .items_center()
            .text_size(px(10.5))
            .text_color(if hex_buf.is_empty() && !hex_focused {
                theme.text_muted
            } else {
                theme.text
            })
            .on_click(move |_, window, cx| focus_cb(window, cx))
            .child(hex_display),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(field_label(label, theme))
        .child(row)
        .into_any_element()
}
