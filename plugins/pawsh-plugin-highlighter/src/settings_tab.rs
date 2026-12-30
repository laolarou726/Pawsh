//! `Output Highlighting` Preferences tab contributed by `pawsh.highlighter`.
//!
//! Provides:
//! - Master enable toggle + live active-rule / regex-error badges
//! - One-click built-in preset pack chips (`Log Levels`, `HTTP Status`, `Network & IDs`,
//!   `Dates & Times`, `File Permissions`, `Git Diff`, `Reset Defaults`)
//! - Live highlighted terminal preview powered directly by [`HighlighterEngine`]
//! - Interactive rule list with inline editor (name, pattern + live regex error banner,
//!   keyword/regex segmented switcher, case-insensitive/whole-word options, bold/italic/underline
//!   styles, foreground/background color swatch pills + hex input, priority stepper, add/delete)

use crate::engine::{
    CaptureGroupStyle, CompileError, HighlightRule, HighlighterConfig, HighlighterEngine,
    PatternInspection, PresetGroup, RuleKind, build_col_map, inspect_rule_pattern,
    is_preset_group_active,
};
use crate::i18n::HighlighterKey;
use crate::{EditField, HighlighterMessage, HighlighterUiState, PLUGIN_ID};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{HighlightSpan, RgbColor, RowHighlighter};
use pawsh_plugin_api::{PluginActions, SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, Elevation, EmptyState,
    GroupRowPosition, IconButton, NumericStepper, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SettingsGroup, StatusDot, SwatchPill, Switch, TextEditState, TextInput,
    ToggleRow, Tone,
};
use pawsh_ui::motion::{
    MotionExt, SmoothScrollExt, TransitionPreset, lerp_hsla, with_hover_motion,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, WhenExt, WorkspaceRenderView, labeled_field,
    labeled_input, render_icon, rgb_to_hsla,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Sub-menu slug for Master Toggle, Presets & Live Preview.
pub const SUB_PRESETS: &str = "presets";
/// Sub-menu slug for Highlight Rules & Inline Rule Editor.
pub const SUB_RULES: &str = "rules";

/// Builds macOS-style secondary sub-menu topics for the `Highlighting` tab.
#[must_use]
pub fn build_sub_sections(
    config: &HighlighterConfig,
    engine: &HighlighterEngine,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let compiled = engine.snapshot();
    let error_count = compiled.errors().len();
    let enabled_count = config.rules.iter().filter(|r| r.enabled).count();
    let total_count = config.rules.len();

    let (master_badge, master_tone) = if config.enabled {
        (
            view.msg(HighlighterKey::StatusOn).to_string(),
            SettingsBadgeTone::Success,
        )
    } else {
        (
            view.msg(HighlighterKey::StatusOff).to_string(),
            SettingsBadgeTone::Neutral,
        )
    };

    let (rules_badge, rules_tone) = if error_count > 0 {
        (
            view.fmt(HighlighterKey::status_errors_count(error_count))
                .to_string(),
            SettingsBadgeTone::Danger,
        )
    } else {
        (
            view.fmt(HighlighterKey::status_rules_active(
                enabled_count,
                total_count,
            ))
            .to_string(),
            if config.enabled && enabled_count > 0 {
                SettingsBadgeTone::Accent
            } else {
                SettingsBadgeTone::Neutral
            },
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_PRESETS,
            HighlighterKey::SubPresetsTitle.key(),
            HighlighterKey::SubPresetsDesc.key(),
        )
        .with_icon_path(IconName::Eye.asset_path())
        .with_badge(master_badge, master_tone)
        .with_keywords([
            HighlighterKey::MasterTitle.key(),
            HighlighterKey::PresetLogLevels.key(),
            HighlighterKey::PresetHttpStatus.key(),
            HighlighterKey::PresetNetworkIds.key(),
            HighlighterKey::PresetGitDiff.key(),
            HighlighterKey::SectionPreview.key(),
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_RULES,
            HighlighterKey::SubRulesTitle.key(),
            HighlighterKey::SubRulesDesc.key(),
        )
        .with_icon_path(IconName::Highlighter.asset_path())
        .with_badge(rules_badge, rules_tone)
        .with_keywords([
            HighlighterKey::SectionRules.key(),
            HighlighterKey::ActionAddRule.key(),
            HighlighterKey::FieldPattern.key(),
            HighlighterKey::FieldGroupStyles.key(),
            "regex",
            "keyword",
        ]),
    ]
}

/// Renders the compact Level-1 status summary card above `Highlighting` sub-menu rows.
pub fn render_highlighter_overview_header(
    config: &HighlighterConfig,
    engine: &HighlighterEngine,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let compiled = engine.snapshot();
    let error_count = compiled.errors().len();
    let enabled_count = config.rules.iter().filter(|r| r.enabled).count();
    let total_count = config.rules.len();

    let mut stats = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(
                view.fmt(HighlighterKey::status_rules_active(
                    enabled_count,
                    total_count,
                )),
                ct,
            )
            .tone(if config.enabled {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Xs),
        );

    if error_count > 0 {
        stats = stats.child(
            Badge::new(
                view.fmt(HighlighterKey::status_errors_count(error_count)),
                ct,
            )
            .tone(Tone::Danger)
            .bordered(true)
            .icon(IconName::AlertCircle)
            .size(ControlSize::Xs),
        );
    }

    Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(12.0)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .child(render_icon(
                            IconName::Highlighter,
                            15.0,
                            if config.enabled {
                                ct.accent
                            } else {
                                ct.text_muted
                            },
                        ))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(view.msg(HighlighterKey::TabTitle)),
                        ),
                )
                .child(
                    Badge::new(
                        view.msg(if config.enabled {
                            HighlighterKey::StatusOn
                        } else {
                            HighlighterKey::StatusOff
                        }),
                        ct,
                    )
                    .tone(if config.enabled {
                        Tone::Success
                    } else {
                        Tone::Neutral
                    })
                    .size(ControlSize::Sm),
                ),
        )
        .child(stats)
        .into_any_element()
}

/// Renders a single drilled-in `Highlighting` sub-section in Sub-Menu mode.
pub fn render_highlighter_sub_section(
    sub_section_id: &str,
    config: &HighlighterConfig,
    engine: &HighlighterEngine,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let compiled = engine.snapshot();
    let errors = compiled.errors();

    match sub_section_id {
        SUB_PRESETS => div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(render_master_section(config, errors, view, sink))
            .child(Divider::horizontal(ct))
            .child(render_presets_section(config, view, sink))
            .child(Divider::horizontal(ct))
            .child(render_live_preview(config.enabled, engine, view))
            .into_any_element(),
        SUB_RULES => render_rules_section(config, errors, ui, view, sink),
        _ => render_highlighter_tab(config, engine, ui, view, sink),
    }
}

const PREVIEW_LINES: &[&str] = &[
    "2026-06-15T12:34:56Z ERROR HTTP 502 from 10.0.4.21:8443 https://api.prod.internal/v1",
    "Last login: Mon Dec 28 20:45:09 2026 from [2001:db8::1]:443 status 200 OK",
    "drwxr-xr-x+ lrwxrwxrwx 4096 Dec 28 20:45 release_20261228.tar.gz // INFO DEBUG",
    "darhsl -a-h--  2025/02/24     10:30  WARN req=550e8400-e29b-41d4-a716-446655440000",
    "@@ -42,3 +42,4 @@ fn deploy() // TRACE SUCCESS",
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
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

fn dispatch_selection(
    sink: &HostActionSink,
    field: EditField,
) -> impl Fn(Option<usize>, usize, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |anchor, cursor, window, cx| {
        sink(
            ACTIONS.message(HighlighterMessage::SetFieldSelection {
                field,
                anchor,
                cursor,
            }),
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
    let ct = &view.theme.components;
    let compiled = engine.snapshot();
    let errors = compiled.errors();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_master_section(config, errors, view, sink))
        .child(Divider::horizontal(ct))
        .child(render_presets_section(config, view, sink))
        .child(Divider::horizontal(ct))
        .child(render_live_preview(config.enabled, engine, view))
        .child(Divider::horizontal(ct))
        .child(render_rules_section(config, errors, ui, view, sink))
        .into_any_element()
}

fn render_master_section(
    config: &HighlighterConfig,
    errors: &[CompileError],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let enabled_count = config.rules.iter().filter(|r| r.enabled).count();
    let total_count = config.rules.len();
    let active_badge = view.fmt(HighlighterKey::status_rules_active(
        enabled_count,
        total_count,
    ));

    let mut status_pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Badge::new(active_badge, ct)
                .tone(if config.enabled {
                    Tone::Accent
                } else {
                    Tone::Neutral
                })
                .size(ControlSize::Sm),
        );
    if !errors.is_empty() {
        let err_badge = view.fmt(HighlighterKey::status_errors_count(errors.len()));
        status_pills = status_pills.child(
            Badge::new(err_badge, ct)
                .tone(Tone::Danger)
                .bordered(true)
                .icon(IconName::AlertCircle)
                .size(ControlSize::Sm),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SettingsGroup::new(ct).motion(motion).child(
                ToggleRow::new(
                    "hl-master-toggle",
                    view.msg(HighlighterKey::MasterTitle),
                    config.enabled,
                    ct,
                )
                .group_position(GroupRowPosition::Only)
                .motion(motion)
                .on_toggle(dispatch_msg(
                    sink,
                    HighlighterMessage::SetMasterEnabled(!config.enabled),
                )),
            ),
        )
        .child(status_pills)
        .into_any_element()
}

fn render_presets_section(
    config: &HighlighterConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let mut preset_row = div().flex().items_center().flex_wrap().gap(px(6.0));
    for (idx, group) in PresetGroup::ALL.iter().copied().enumerate() {
        let active = is_preset_group_active(&config.rules, group);
        preset_row = preset_row.child(
            Chip::new(
                SharedString::from(format!("hl-preset-{idx}")),
                view.msg(group.msg_key()),
                ct,
            )
            .active(active)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch_msg(sink, HighlighterMessage::TogglePreset(group))),
        );
    }
    preset_row = preset_row.child(
        Button::new(
            "hl-preset-reset",
            view.msg(HighlighterKey::PresetResetDefaults),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::RotateCcw)
        .motion(motion)
        .on_click(dispatch_msg(sink, HighlighterMessage::ResetDefaults)),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SectionHeader::new(view.msg(HighlighterKey::SectionPresets), ct)
                .icon(IconName::Highlighter),
        )
        .child(preset_row)
        .into_any_element()
}

fn render_rules_section(
    config: &HighlighterConfig,
    errors: &[CompileError],
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let add_btn = Button::new("hl-add-rule", view.msg(HighlighterKey::ActionAddRule), ct)
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .icon(IconName::Plus)
        .motion(motion)
        .on_click(dispatch_msg(sink, HighlighterMessage::AddRule));

    let rules_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(div().flex_1().min_w(px(0.0)).child(SectionHeader::new(
            view.msg(HighlighterKey::SectionRules),
            ct,
        )))
        .child(add_btn);

    let mut rules_list = div().w_full().flex().flex_col().gap(px(6.0));
    if config.rules.is_empty() {
        rules_list = rules_list.child(
            Card::new(ct).padding(4.0).motion(motion).child(
                EmptyState::new(view.msg(HighlighterKey::RuleEmpty), ct)
                    .icon(IconName::Highlighter)
                    .action(
                        view.msg(HighlighterKey::ActionAddRule),
                        dispatch_msg(sink, HighlighterMessage::AddRule),
                    )
                    .motion(motion),
            ),
        );
    } else {
        for rule in &config.rules {
            let is_selected = ui.selected_rule_id.as_deref() == Some(rule.id.as_str());
            let rule_err = errors.iter().find(|e| e.rule_id == rule.id);
            rules_list = rules_list.child(render_rule_card(
                rule,
                is_selected,
                rule_err,
                ui,
                view,
                sink,
            ));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(rules_header)
        .child(rules_list)
        .into_any_element()
}

fn render_live_preview(
    master_enabled: bool,
    engine: &HighlighterEngine,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;

    if !master_enabled {
        return div().into_any_element();
    }

    let mono_font: SharedString = view.terminal_settings.font_family.clone().into();
    let mut lines_col = div()
        .id("hl-live-preview")
        .w_full()
        .p(px(10.0))
        .rounded(px(ct.radius_md))
        .bg(theme.term_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .overflow_x_scroll()
        .font_family(mono_font)
        .text_size(ui_rem(11.0))
        .flex()
        .flex_col()
        .gap(px(3.0));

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
    let preview_body = lines_col.smooth_scroll().into_any_element();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(view.msg(HighlighterKey::SectionPreview), ct).icon(IconName::Eye))
        .child(preview_body)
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
    rule: &HighlightRule,
    is_selected: bool,
    compile_err: Option<&CompileError>,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let fg = rule.fg.map_or(theme.term_fg, |c| rgb_to_hsla(c, 1.0));
    let bg = rule.bg.map_or(theme.term_bg, |c| rgb_to_hsla(c, 1.0));
    let id_key = &rule.id;
    let muted_card = !rule.enabled && !is_selected;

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

    let (kind_label, kind_tone) = match rule.kind {
        RuleKind::Keyword => ("KW", Tone::Neutral),
        RuleKind::Regex => ("RE", Tone::Accent),
    };

    let sample_badge = div()
        .flex_shrink_0()
        .max_w(ui_rem(108.0))
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(ct.radius_xs))
        .bg(bg)
        .border_1()
        .border_color(ct.border_subtle)
        .text_size(ui_rem(11.0))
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

    let edit_cb = dispatch_msg(
        sink,
        HighlighterMessage::SelectRule(if is_selected {
            None
        } else {
            Some(rule.id.clone())
        }),
    );

    let mut right_meta = div().flex().items_center().flex_shrink_0().gap(px(4.0));

    if rule.kind == RuleKind::Regex && !rule.group_styles.is_empty() {
        let mut dots = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(2.0))
            .mr(px(2.0));
        for gs in rule.group_styles.iter().take(6) {
            let dot_color = gs
                .fg
                .or(gs.bg)
                .map_or(ct.text_muted, |c| rgb_to_hsla(c, 1.0));
            dots = dots.child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(dot_color));
        }
        right_meta = right_meta.child(dots);
    }

    right_meta = right_meta
        .child(
            Badge::new(kind_label, ct)
                .tone(kind_tone)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(format!("P{}", rule.priority), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );

    if compile_err.is_some() {
        right_meta = right_meta.child(
            StatusDot::from_tone(Tone::Danger, ct)
                .size(7.0)
                .pulsing(
                    SharedString::from(format!("hl-rule-err-dot-{id_key}")),
                    true,
                )
                .motion(motion),
        );
    }

    right_meta = right_meta
        .child(
            IconButton::new(
                SharedString::from(format!("hl-rule-edit-{id_key}")),
                IconName::ChevronRight,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .rotate_deg(if is_selected { 90.0 } else { 0.0 })
            .animate_rotation(true)
            .active(is_selected)
            .tooltip(view.msg(if is_selected {
                HighlighterKey::TooltipCollapseRule
            } else {
                HighlighterKey::TooltipExpandRule
            }))
            .motion(motion)
            .on_click(edit_cb),
        )
        .child(
            IconButton::new(
                SharedString::from(format!("hl-rule-del-{id_key}")),
                IconName::Trash,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .danger_hover(true)
            .box_size(22.0)
            .icon_size(ICON_SM)
            .tooltip(view.msg(HighlighterKey::ActionDelete))
            .motion(motion)
            .on_click(delete_cb),
        );

    let hover_bg = ct.control_hover;
    let summary_row = div()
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
                .child(
                    Switch::new(
                        SharedString::from(format!("hl-rule-toggle-{id_key}")),
                        rule.enabled,
                        ct,
                    )
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_toggle(toggle_cb),
                )
                .child(with_hover_motion(
                    SharedString::from(format!("hl-rule-select-hover-{id_key}")),
                    true,
                    &motion,
                    {
                        let select_id = SharedString::from(format!("hl-rule-select-{id_key}"));
                        let pattern = rule.pattern.clone();
                        let text_muted = ct.text_muted;
                        let radius_xs = ct.radius_xs;
                        move |hover_t| {
                            div()
                                .id(select_id)
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .flex_1()
                                .px(px(4.0))
                                .py(px(2.0))
                                .rounded(px(radius_xs))
                                .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                                .overflow_hidden()
                                .cursor_pointer()
                                .when(muted_card, |d| d.opacity(0.62))
                                .on_click(move |_, window, cx| select_cb(window, cx))
                                .child(sample_badge)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(ui_rem(10.5))
                                        .text_color(text_muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(pattern),
                                )
                        }
                    },
                )),
        )
        .child(right_meta);

    let mut inner = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(summary_row);

    if is_selected {
        let editor_enter_id = SharedString::from(format!("hl-rule-editor-{}", rule.id));
        inner = inner.child(Divider::horizontal(ct).margin(0.0)).child(
            div()
                .w_full()
                .child(render_rule_editor(rule, compile_err, ui, view, sink))
                .motion_enter(editor_enter_id, &motion, TransitionPreset::Fade),
        );
    }

    Card::new(ct)
        .padding(0.0)
        .elevation(if is_selected {
            Elevation::Control
        } else {
            Elevation::Flat
        })
        .tone(if compile_err.is_some() {
            Tone::Danger
        } else {
            Tone::Neutral
        })
        .motion(motion)
        .child(inner)
        .into_any_element()
}

fn render_rule_editor(
    rule: &HighlightRule,
    compile_err: Option<&CompileError>,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let inspection = inspect_rule_pattern(
        &rule.pattern,
        rule.kind,
        rule.case_insensitive,
        rule.whole_word,
    );
    let live_err = compile_err
        .map(|e| e.message.clone())
        .or_else(|| inspection.error.clone());

    let name_focused = ui.focused_field == Some(EditField::Name);
    let pattern_focused = ui.focused_field == Some(EditField::Pattern);
    let fg_hex_focused = ui.focused_field == Some(EditField::FgHex);
    let bg_hex_focused = ui.focused_field == Some(EditField::BgHex);

    let name_fallback;
    let name_state = if ui.name_edit.text() == rule.name {
        &ui.name_edit
    } else {
        name_fallback = TextEditState::new(rule.name.clone());
        &name_fallback
    };
    let pattern_fallback;
    let pattern_state = if ui.pattern_edit.text() == rule.pattern {
        &ui.pattern_edit
    } else {
        pattern_fallback = TextEditState::new(rule.pattern.clone());
        &pattern_fallback
    };

    // Name & Pattern text fields
    let name_field = labeled_input(
        view.msg(HighlighterKey::FieldName),
        TextInput::from_state("hl-edit-name", name_state, ct)
            .placeholder(view.msg(HighlighterKey::PlaceholderName))
            .focused(name_focused)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .motion(motion)
            .on_focus(dispatch_msg(
                sink,
                HighlighterMessage::FocusField(Some(EditField::Name)),
            ))
            .on_clear(dispatch_msg(
                sink,
                HighlighterMessage::ClearField(EditField::Name),
            ))
            .on_selection_change(dispatch_selection(sink, EditField::Name)),
        ct,
    );
    let pattern_field = labeled_input(
        view.msg(HighlighterKey::FieldPattern),
        TextInput::from_state("hl-edit-pattern", pattern_state, ct)
            .placeholder(view.msg(HighlighterKey::PlaceholderPattern))
            .focused(pattern_focused)
            .invalid(live_err.is_some())
            .monospace(true)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .motion(motion)
            .on_focus(dispatch_msg(
                sink,
                HighlighterMessage::FocusField(Some(EditField::Pattern)),
            ))
            .on_clear(dispatch_msg(
                sink,
                HighlighterMessage::ClearField(EditField::Pattern),
            ))
            .on_selection_change(dispatch_selection(sink, EditField::Pattern)),
        ct,
    );

    // Kind segmented control (Keyword vs Regex)
    let kind_idx = match rule.kind {
        RuleKind::Keyword => 0,
        RuleKind::Regex => 1,
    };
    let rule_id_kind = rule.id.clone();
    let sink_kind = Rc::clone(sink);
    let kind_control = SegmentedControl::new(
        SharedString::from(format!("hl-kind-seg-{}", rule.id)),
        vec![
            SegmentedItem::new(view.msg(HighlighterKey::KindKeyword)),
            SegmentedItem::new(view.msg(HighlighterKey::KindRegex)),
        ],
        kind_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let kind = if idx == 0 {
            RuleKind::Keyword
        } else {
            RuleKind::Regex
        };
        sink_kind(
            ACTIONS.message(HighlighterMessage::SetRuleKind {
                id: rule_id_kind.clone(),
                kind,
            }),
            window,
            cx,
        );
    });

    // Match options & style toggle chips
    let options_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(
            Chip::new(
                "hl-opt-ci",
                view.msg(HighlighterKey::OptionCaseInsensitive),
                ct,
            )
            .active(rule.case_insensitive)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                HighlighterMessage::ToggleRuleCaseInsensitive(rule.id.clone()),
            )),
        )
        .child(
            Chip::new("hl-opt-word", view.msg(HighlighterKey::OptionWholeWord), ct)
                .active(rule.whole_word)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleRuleWholeWord(rule.id.clone()),
                )),
        );

    let style_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(
            Chip::new("hl-style-bold", view.msg(HighlighterKey::StyleBold), ct)
                .active(rule.bold)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleRuleBold(rule.id.clone()),
                )),
        )
        .child(
            Chip::new("hl-style-italic", view.msg(HighlighterKey::StyleItalic), ct)
                .active(rule.italic)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleRuleItalic(rule.id.clone()),
                )),
        )
        .child(
            Chip::new(
                "hl-style-underline",
                view.msg(HighlighterKey::StyleUnderline),
                ct,
            )
            .active(rule.underline)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                HighlighterMessage::ToggleRuleUnderline(rule.id.clone()),
            )),
        );

    // Foreground & Background color swatch rows + hex input
    let hex_placeholder = view.msg(HighlighterKey::PlaceholderHex);
    let fg_section = render_color_picker_row(
        ColorPickerArgs {
            prefix: "fg",
            label: view.msg(HighlighterKey::FieldFg),
            clear_label: view.msg(HighlighterKey::ActionClearColor),
            hex_placeholder: hex_placeholder.clone(),
            current: rule.fg,
            hex_edit: &ui.fg_hex_edit,
            hex_focused: fg_hex_focused,
            swatches: FG_SWATCHES,
            rule_id: &rule.id,
            group_index: None,
            is_fg: true,
        },
        view,
        sink,
    );
    let bg_swatches = if theme.palette.is_light {
        BG_SWATCHES_LIGHT
    } else {
        BG_SWATCHES_DARK
    };
    let bg_section = render_color_picker_row(
        ColorPickerArgs {
            prefix: "bg",
            label: view.msg(HighlighterKey::FieldBg),
            clear_label: view.msg(HighlighterKey::ActionClearColor),
            hex_placeholder,
            current: rule.bg,
            hex_edit: &ui.bg_hex_edit,
            hex_focused: bg_hex_focused,
            swatches: bg_swatches,
            rule_id: &rule.id,
            group_index: None,
            is_fg: false,
        },
        view,
        sink,
    );

    // Priority stepper + preset chips
    let priority_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            NumericStepper::new(
                SharedString::from(format!("hl-prio-stepper-{}", rule.id)),
                rule.priority.to_string(),
                IconName::Minus,
                IconName::Plus,
                ct,
            )
            .size(ControlSize::Xs)
            .min_value_width(36.0)
            .can_decrement(rule.priority > 0)
            .can_increment(rule.priority < 999)
            .tooltips(
                view.msg(HighlighterKey::TooltipDecrease),
                view.msg(HighlighterKey::TooltipIncrease),
            )
            .motion(motion)
            .on_decrement(dispatch_msg(
                sink,
                HighlighterMessage::AdjustRulePriority {
                    id: rule.id.clone(),
                    delta: -5,
                },
            ))
            .on_increment(dispatch_msg(
                sink,
                HighlighterMessage::AdjustRulePriority {
                    id: rule.id.clone(),
                    delta: 5,
                },
            )),
        )
        .child(
            Chip::new("hl-prio-high", view.msg(HighlighterKey::PriorityHigh), ct)
                .active(rule.priority == 10)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::SetRulePriority {
                        id: rule.id.clone(),
                        priority: 10,
                    },
                )),
        )
        .child(
            Chip::new(
                "hl-prio-normal",
                view.msg(HighlighterKey::PriorityNormal),
                ct,
            )
            .active(rule.priority == 50)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                HighlighterMessage::SetRulePriority {
                    id: rule.id.clone(),
                    priority: 50,
                },
            )),
        )
        .child(
            Chip::new("hl-prio-low", view.msg(HighlighterKey::PriorityLow), ct)
                .active(rule.priority == 100)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::SetRulePriority {
                        id: rule.id.clone(),
                        priority: 100,
                    },
                )),
        );

    let mut editor = div()
        .w_full()
        .px(px(10.0))
        .pb(px(10.0))
        .pt(px(8.0))
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(name_field)
        .child(pattern_field);

    if let Some(err_msg) = live_err {
        let banner_text = if rule.pattern.is_empty() {
            view.msg(HighlighterKey::ErrorEmptyPattern)
        } else {
            view.fmt(HighlighterKey::error_invalid_regex(&err_msg))
        };
        editor = editor.child(
            Banner::new("hl-pattern-error", banner_text, ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    editor = editor
        .child(labeled_field(
            view.msg(HighlighterKey::FieldKind),
            div().w_full().min_w(px(0.0)).child(kind_control),
            ct,
        ))
        .child(labeled_field(
            view.msg(HighlighterKey::FieldOptions),
            options_row,
            ct,
        ))
        .child(labeled_field(
            view.msg(HighlighterKey::FieldStyle),
            style_row,
            ct,
        ))
        .child(fg_section)
        .child(bg_section);

    if rule.kind == RuleKind::Regex {
        editor =
            editor
                .child(Divider::horizontal(ct).margin(1.0))
                .child(render_capture_groups_section(
                    rule,
                    &inspection,
                    ui,
                    view,
                    sink,
                ));
    }

    editor
        .child(labeled_field(
            view.msg(HighlighterKey::FieldPriority),
            priority_row,
            ct,
        ))
        .into_any_element()
}

fn render_capture_groups_section(
    rule: &HighlightRule,
    inspection: &PatternInspection,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut label_row = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text_muted)
                .child(view.msg(HighlighterKey::FieldGroupStyles)),
        );
    if rule.group_styles.is_empty() {
        label_row = label_row.child(
            Badge::new(view.msg(HighlighterKey::GroupEmpty), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    } else {
        label_row = label_row.child(
            Badge::new(rule.group_styles.len().to_string(), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );
    }

    let add_group_btn = Button::new(
        SharedString::from(format!("hl-add-group-{}", rule.id)),
        view.msg(HighlighterKey::ActionAddGroup),
        ct,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Xs)
    .icon(IconName::Plus)
    .motion(motion)
    .on_click(dispatch_msg(
        sink,
        HighlighterMessage::AddGroupStyle(rule.id.clone()),
    ));

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(label_row)
        .child(add_group_btn);

    let mut section = div().w_full().flex().flex_col().gap(px(6.0)).child(header);

    if !rule.group_styles.is_empty() {
        let mut list = div().w_full().flex().flex_col().gap(px(4.0));
        for (idx, group) in rule.group_styles.iter().enumerate() {
            let is_expanded = ui.selected_group_index == Some(idx);
            list = list.child(render_capture_group_row(
                rule,
                idx,
                group,
                is_expanded,
                inspection,
                ui,
                view,
                sink,
            ));
        }
        section = section.child(list);
    }

    section.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "compact collapsible row renderer for a single CaptureGroupStyle"
)]
fn render_capture_group_row(
    rule: &HighlightRule,
    index: usize,
    group: &CaptureGroupStyle,
    is_expanded: bool,
    inspection: &PatternInspection,
    ui: &HighlighterUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let selector_valid =
        !group.group.trim().is_empty() && inspection.matches_selector(&group.group);

    let fg = group.fg.map_or(theme.term_fg, |c| rgb_to_hsla(c, 1.0));
    let bg = group.bg.map_or(theme.term_bg, |c| rgb_to_hsla(c, 1.0));
    let dot_color = group
        .fg
        .or(group.bg)
        .map_or(ct.border_subtle, |c| rgb_to_hsla(c, 1.0));

    let toggle_expand_cb = dispatch_msg(
        sink,
        HighlighterMessage::SelectGroupStyle(if is_expanded { None } else { Some(index) }),
    );
    let chevron_cb = dispatch_msg(
        sink,
        HighlighterMessage::SelectGroupStyle(if is_expanded { None } else { Some(index) }),
    );
    let remove_cb = dispatch_msg(
        sink,
        HighlighterMessage::RemoveGroupStyle {
            id: rule.id.clone(),
            index,
        },
    );

    let mono_font: SharedString = view.terminal_settings.font_family.clone().into();
    let display_selector = if group.group.trim().is_empty() {
        "?".to_string()
    } else if group.group.trim().chars().all(|c| c.is_ascii_digit()) {
        format!("${}", group.group.trim())
    } else {
        group.group.clone()
    };

    let selector_pill = div()
        .min_w_0()
        .max_w(ui_rem(148.0))
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(ct.radius_xs))
        .bg(bg)
        .border_1()
        .border_color(ct.border_subtle)
        .font_family(mono_font)
        .text_size(ui_rem(10.5))
        .text_color(fg)
        .whitespace_nowrap()
        .overflow_hidden()
        .truncate()
        .when(group.bold, |d| d.font_weight(FontWeight::BOLD))
        .when(group.italic, Styled::italic)
        .when(group.underline, Styled::underline)
        .child(display_selector);

    let mut style_flags = div().flex().items_center().flex_shrink_0().gap(px(3.0));
    if group.bold {
        style_flags = style_flags.child(
            Badge::new("B", ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }
    if group.italic {
        style_flags = style_flags.child(
            Badge::new("I", ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }
    if group.underline {
        style_flags = style_flags.child(
            Badge::new("U", ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    let hover_bg = ct.control_hover;
    let radius_xs = ct.radius_xs;
    let mut right_actions = div().flex().items_center().flex_shrink_0().gap(px(3.0));
    if !selector_valid {
        right_actions = right_actions.child(
            StatusDot::from_tone(Tone::Danger, ct)
                .size(6.0)
                .motion(motion),
        );
    }
    right_actions = right_actions
        .child(
            IconButton::new(
                SharedString::from(format!("hl-group-expand-{}-{index}", rule.id)),
                IconName::ChevronRight,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(ICON_SM)
            .rotate_deg(if is_expanded { 90.0 } else { 0.0 })
            .animate_rotation(true)
            .active(is_expanded)
            .motion(motion)
            .on_click(chevron_cb),
        )
        .child(
            IconButton::new(
                SharedString::from(format!("hl-group-del-{}-{index}", rule.id)),
                IconName::Trash,
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .danger_hover(true)
            .box_size(20.0)
            .icon_size(ICON_SM)
            .tooltip(view.msg(HighlighterKey::TooltipRemoveGroup))
            .motion(motion)
            .on_click(remove_cb),
        );

    let summary_row = div()
        .w_full()
        .px(px(6.0))
        .py(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(with_hover_motion(
            SharedString::from(format!("hl-group-hover-{}-{index}", rule.id)),
            true,
            &motion,
            {
                let row_id = SharedString::from(format!("hl-group-row-{}-{index}", rule.id));
                let border_subtle = ct.border_subtle;
                move |hover_t| {
                    div()
                        .id(row_id)
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .px(px(4.0))
                        .py(px(2.0))
                        .rounded(px(radius_xs))
                        .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| toggle_expand_cb(window, cx))
                        .child(
                            div()
                                .w(px(9.0))
                                .h(px(9.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(dot_color)
                                .border_1()
                                .border_color(border_subtle),
                        )
                        .child(selector_pill)
                        .child(style_flags)
                }
            },
        ))
        .child(right_actions);

    let mut container = div()
        .w_full()
        .rounded(px(ct.radius_sm))
        .border_1()
        .border_color(if !selector_valid {
            ct.danger_border()
        } else if is_expanded {
            ct.border_overlay
        } else {
            ct.border_subtle
        })
        .bg(if is_expanded { ct.elevated } else { ct.surface })
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(summary_row);

    if is_expanded {
        let selector_fallback;
        let selector_state = if ui.group_selector_edit.text() == group.group {
            &ui.group_selector_edit
        } else {
            selector_fallback = TextEditState::new(group.group.clone());
            &selector_fallback
        };

        let selector_input = TextInput::from_state(
            SharedString::from(format!("hl-group-selector-{index}")),
            selector_state,
            ct,
        )
        .placeholder(view.msg(HighlighterKey::PlaceholderGroupTarget))
        .focused(ui.focused_field == Some(EditField::GroupSelector))
        .invalid(!selector_valid)
        .monospace(true)
        .size(ControlSize::Xs)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(
            sink,
            HighlighterMessage::FocusField(Some(EditField::GroupSelector)),
        ))
        .on_clear(dispatch_msg(
            sink,
            HighlighterMessage::ClearField(EditField::GroupSelector),
        ))
        .on_selection_change(dispatch_selection(sink, EditField::GroupSelector));

        let mut selector_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(selector_input);

        if !inspection.capture_groups.is_empty() && inspection.capture_groups.len() <= 10 {
            let mut pick_row = div().flex().items_center().flex_wrap().gap(px(4.0));
            for (cand_idx, cand) in inspection.capture_groups.iter().enumerate() {
                let sel = cand.selector();
                let active = group.group.trim() == sel;
                let label = cand
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("${}", cand.index));
                pick_row = pick_row.child(
                    Chip::new(
                        SharedString::from(format!("hl-group-pick-{index}-{cand_idx}")),
                        label,
                        ct,
                    )
                    .active(active)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        HighlighterMessage::SetGroupSelector {
                            id: rule.id.clone(),
                            index,
                            group: sel,
                        },
                    )),
                );
            }
            selector_col = selector_col.child(pick_row);
        }

        let group_style_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(5.0))
            .child(
                Chip::new(
                    SharedString::from(format!("hl-group-bold-{index}")),
                    view.msg(HighlighterKey::StyleBold),
                    ct,
                )
                .active(group.bold)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleGroupBold {
                        id: rule.id.clone(),
                        index,
                    },
                )),
            )
            .child(
                Chip::new(
                    SharedString::from(format!("hl-group-italic-{index}")),
                    view.msg(HighlighterKey::StyleItalic),
                    ct,
                )
                .active(group.italic)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleGroupItalic {
                        id: rule.id.clone(),
                        index,
                    },
                )),
            )
            .child(
                Chip::new(
                    SharedString::from(format!("hl-group-underline-{index}")),
                    view.msg(HighlighterKey::StyleUnderline),
                    ct,
                )
                .active(group.underline)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    HighlighterMessage::ToggleGroupUnderline {
                        id: rule.id.clone(),
                        index,
                    },
                )),
            );

        let hex_placeholder = view.msg(HighlighterKey::PlaceholderHex);
        let group_fg_section = render_color_picker_row(
            ColorPickerArgs {
                prefix: "group-fg",
                label: view.msg(HighlighterKey::FieldFg),
                clear_label: view.msg(HighlighterKey::ActionClearColor),
                hex_placeholder: hex_placeholder.clone(),
                current: group.fg,
                hex_edit: &ui.group_fg_hex_edit,
                hex_focused: ui.focused_field == Some(EditField::GroupFgHex),
                swatches: FG_SWATCHES,
                rule_id: &rule.id,
                group_index: Some(index),
                is_fg: true,
            },
            view,
            sink,
        );
        let bg_swatches = if theme.palette.is_light {
            BG_SWATCHES_LIGHT
        } else {
            BG_SWATCHES_DARK
        };
        let group_bg_section = render_color_picker_row(
            ColorPickerArgs {
                prefix: "group-bg",
                label: view.msg(HighlighterKey::FieldBg),
                clear_label: view.msg(HighlighterKey::ActionClearColor),
                hex_placeholder,
                current: group.bg,
                hex_edit: &ui.group_bg_hex_edit,
                hex_focused: ui.focused_field == Some(EditField::GroupBgHex),
                swatches: bg_swatches,
                rule_id: &rule.id,
                group_index: Some(index),
                is_fg: false,
            },
            view,
            sink,
        );

        container = container.child(Divider::horizontal(ct).margin(0.0)).child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(7.0))
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(labeled_field(
                    view.msg(HighlighterKey::FieldGroupTarget),
                    selector_col,
                    ct,
                ))
                .child(labeled_field(
                    view.msg(HighlighterKey::FieldStyle),
                    group_style_row,
                    ct,
                ))
                .child(group_fg_section)
                .child(group_bg_section),
        );
    }

    container.into_any_element()
}

struct ColorPickerArgs<'a> {
    prefix: &'static str,
    label: SharedString,
    clear_label: SharedString,
    hex_placeholder: SharedString,
    current: Option<RgbColor>,
    hex_edit: &'a TextEditState,
    hex_focused: bool,
    swatches: &'a [RgbColor],
    rule_id: &'a str,
    group_index: Option<usize>,
    is_fg: bool,
}

fn color_picker_msg(
    rule_id: &str,
    group_index: Option<usize>,
    is_fg: bool,
    color: Option<RgbColor>,
) -> HighlighterMessage {
    match (group_index, is_fg) {
        (None, true) => HighlighterMessage::SetRuleFg {
            id: rule_id.to_string(),
            color,
        },
        (None, false) => HighlighterMessage::SetRuleBg {
            id: rule_id.to_string(),
            color,
        },
        (Some(index), true) => HighlighterMessage::SetGroupFg {
            id: rule_id.to_string(),
            index,
            color,
        },
        (Some(index), false) => HighlighterMessage::SetGroupBg {
            id: rule_id.to_string(),
            index,
            color,
        },
    }
}

fn render_color_picker_row(
    args: ColorPickerArgs<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0));

    // Clear ("None") chip
    let clear_msg = color_picker_msg(args.rule_id, args.group_index, args.is_fg, None);
    row = row.child(
        Chip::new(
            SharedString::from(format!("hl-{}-none", args.prefix)),
            args.clear_label,
            ct,
        )
        .active(args.current.is_none())
        .bordered(true)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(dispatch_msg(sink, clear_msg)),
    );

    // Curated swatches (ControlSize::Xs = 22px, matching Chip::Xs & TextInput::Xs)
    for (i, &swatch) in args.swatches.iter().enumerate() {
        let selected = args.current == Some(swatch);
        let msg = color_picker_msg(args.rule_id, args.group_index, args.is_fg, Some(swatch));
        row = row.child(
            SwatchPill::new((args.prefix, i), rgb_to_hsla(swatch, 1.0), selected, ct)
                .size(ControlSize::Xs)
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(sink, msg)),
        );
    }

    // Inline hex input box (ControlSize::Xs = 22px) with live color preview dot
    let focus_field = match (args.group_index.is_some(), args.is_fg) {
        (false, true) => EditField::FgHex,
        (false, false) => EditField::BgHex,
        (true, true) => EditField::GroupFgHex,
        (true, false) => EditField::GroupBgHex,
    };
    let hex_str = args.hex_edit.text();
    let parsed_hex = RgbColor::from_hex(hex_str).ok();
    let hex_invalid = !hex_str.trim().is_empty() && parsed_hex.is_none();
    let mut hex_input = TextInput::from_state(
        SharedString::from(format!("hl-{}-hex", args.prefix)),
        args.hex_edit,
        ct,
    )
    .placeholder(args.hex_placeholder)
    .focused(args.hex_focused)
    .invalid(hex_invalid)
    .monospace(true)
    .size(ControlSize::Xs)
    .motion(motion)
    .on_focus(dispatch_msg(
        sink,
        HighlighterMessage::FocusField(Some(focus_field)),
    ))
    .on_selection_change(dispatch_selection(sink, focus_field));

    if let Some(preview_color) = parsed_hex.or(args.current) {
        hex_input = hex_input.trailing(
            div()
                .w(ui_rem(10.0))
                .h(ui_rem(10.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(rgb_to_hsla(preview_color, 1.0))
                .border_1()
                .border_color(ct.border_subtle),
        );
    }

    row = row.child(div().w(ui_rem(112.0)).flex_shrink_0().child(hex_input));

    labeled_field(args.label, row, ct).into_any_element()
}
