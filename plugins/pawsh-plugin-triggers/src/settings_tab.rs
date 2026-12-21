//! Bilingual `Output Triggers` Preferences settings tab & Trigger Rules Manager UI
//! for `pawsh.triggers`.
//!
//! Provides:
//! - Master enable toggle, active/fired/suppressed badges, reset rate-limits & reset defaults
//! - Live interactive rule tester against any sample output line + optional sample host
//! - Complete rule list with enable toggle, move up/down reorder, delete, and inline editor
//!   for all 5 trigger actions and all 4 loop/rate-limit guardrails
//! - Trigger firing audit log & guardrail status section

use crate::engine::{
    SessionLogActionMode, TriggerAction, TriggerActionKind, TriggerMatchMode, TriggerRule,
    validate_trigger_pattern,
};
use crate::guardrails::SuppressionReason;
use crate::state::{
    TriggerAuditEntry, TriggerEditField, TriggerFireOutcome, TriggerRuleEditor, TriggersMessage,
    TriggersRuntime, TriggersSharedState,
};
use crate::{ICON_TRIGGERS_ASSET_PATH, PLUGIN_ID};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::RgbColor;
use pawsh_plugin_api::{HostAction, NotificationUrgency};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, Elevation, EmptyState,
    IconButton, NumericStepper, SectionHeader, SegmentedControl, SegmentedItem, SettingRow,
    SettingsGroup, SwatchPill, Switch, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, ICON_SM, IconName, WorkspaceRenderView, rgb_to_hsla};
use std::rc::Rc;

const BADGE_SWATCHES: &[(&str, RgbColor)] = &[
    ("#EF4444", RgbColor::new(239, 68, 68)),
    ("#F59E0B", RgbColor::new(245, 158, 11)),
    ("#10B981", RgbColor::new(16, 185, 129)),
    ("#3B82F6", RgbColor::new(59, 130, 246)),
    ("#8B5CF6", RgbColor::new(139, 92, 246)),
    ("#06B6D4", RgbColor::new(6, 182, 212)),
];

const BADGE_TTL_PRESETS: &[(&str, u64)] = &[
    ("5s", 5_000),
    ("10s", 10_000),
    ("30s", 30_000),
    ("60s", 60_000),
];

const ENV_PRESET_CHOICES: &[(&str, &str)] = &[
    ("prod", "PROD"),
    ("staging", "STAGING"),
    ("dev", "DEV"),
    ("testing", "TESTING"),
    ("sandbox", "SANDBOX"),
];

fn dispatch(
    sink: &HostActionSink,
    msg: TriggersMessage,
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

fn dispatch_selection(
    sink: &HostActionSink,
    field: TriggerEditField,
) -> impl Fn(Option<usize>, usize, &mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |anchor, cursor, window, cx| {
        sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                TriggersMessage::SetFieldSelection {
                    field,
                    anchor,
                    cursor,
                },
            ),
            window,
            cx,
        );
    }
}

/// Renders the `Output Triggers` Preferences tab.
pub fn render_triggers_tab(
    shared: &TriggersSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let guard = shared.read();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let compiled = shared.engine.snapshot();
    let errors = compiled.errors();
    let status = guard.guardrails.status_snapshot();

    let active_count = guard.config.rules.iter().filter(|r| r.enabled).count();
    let total_count = guard.config.rules.len();
    let active_s = active_count.to_string();
    let total_s = total_count.to_string();
    let fired_s = status.total_fired.to_string();
    let supp_s = status.total_suppressed.to_string();

    let mut summary_pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Badge::new(
                view.t_args(
                    "triggers.status.rules_active",
                    &[("active", &active_s), ("total", &total_s)],
                ),
                ct,
            )
            .tone(if guard.config.enabled {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Sm),
        )
        .child(
            Badge::new(
                view.t_args("triggers.status.fired_count", &[("count", &fired_s)]),
                ct,
            )
            .tone(Tone::Success)
            .size(ControlSize::Sm),
        )
        .child(
            Badge::new(
                view.t_args("triggers.status.suppressed_count", &[("count", &supp_s)]),
                ct,
            )
            .tone(if status.total_suppressed > 0 {
                Tone::Warning
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Sm),
        );

    if !errors.is_empty() {
        let err_s = errors.len().to_string();
        summary_pills = summary_pills.child(
            Badge::new(
                view.t_args("triggers.status.errors_count", &[("count", &err_s)]),
                ct,
            )
            .tone(Tone::Danger)
            .bordered(true)
            .icon(IconName::ShieldAlert)
            .size(ControlSize::Sm),
        );
    }

    let master_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            SettingsGroup::new(ct).motion(motion).child(
                ToggleRow::new(
                    "trig-master-toggle",
                    view.t("triggers.master.title").into_owned(),
                    guard.config.enabled,
                    ct,
                )
                .motion(motion)
                .on_toggle(dispatch(
                    sink,
                    TriggersMessage::SetMasterEnabled(!guard.config.enabled),
                )),
            ),
        )
        .child(summary_pills)
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "trig-reset-guardrails",
                        view.t("triggers.action.reset_guardrails").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ResetGuardrails)),
                )
                .child(
                    Button::new(
                        "trig-reset-defaults",
                        view.t("triggers.action.reset_defaults").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ResetDefaults)),
                ),
        );

    let tester_section = render_tester_section(&guard, view, sink);
    let rules_section = render_rules_section(&guard, view, sink);
    let audit_section = render_audit_section(&guard, view, sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(master_section)
        .child(Divider::horizontal(ct))
        .child(tester_section)
        .child(Divider::horizontal(ct))
        .child(rules_section)
        .child(Divider::horizontal(ct))
        .child(audit_section)
        .into_any_element()
}

fn render_tester_section(
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut card = Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(10.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div().flex_1().min_w(px(0.0)).child(SectionHeader::new(
                                view.t("triggers.section.tester").into_owned(),
                                ct,
                            )),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                Button::new(
                                    "trig-test-run",
                                    view.t("triggers.action.test_run").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Xs)
                                .icon(IconName::Zap)
                                .motion(motion)
                                .on_click(dispatch(sink, TriggersMessage::RunRuleTester)),
                            ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(ct.text)
                                .child(view.t("triggers.tester.line_label").into_owned()),
                        )
                        .child(
                            TextInput::new(
                                "trig-tester-line",
                                guard.tester_line.text().to_string(),
                                ct,
                            )
                            .selection(
                                guard.tester_line.selection_anchor(),
                                guard.tester_line.cursor(),
                            )
                            .placeholder(view.t("triggers.tester.line_placeholder").into_owned())
                            .focused(guard.focused_field == Some(TriggerEditField::TesterLine))
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                TriggersMessage::FocusField(Some(TriggerEditField::TesterLine)),
                            ))
                            .on_selection_change(dispatch_selection(
                                sink,
                                TriggerEditField::TesterLine,
                            )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(ct.text)
                                .child(view.t("triggers.tester.host_label").into_owned()),
                        )
                        .child(
                            TextInput::new(
                                "trig-tester-host",
                                guard.tester_host.text().to_string(),
                                ct,
                            )
                            .selection(
                                guard.tester_host.selection_anchor(),
                                guard.tester_host.cursor(),
                            )
                            .placeholder(view.t("triggers.tester.host_placeholder").into_owned())
                            .focused(guard.focused_field == Some(TriggerEditField::TesterHost))
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                TriggersMessage::FocusField(Some(TriggerEditField::TesterHost)),
                            ))
                            .on_selection_change(dispatch_selection(
                                sink,
                                TriggerEditField::TesterHost,
                            )),
                        ),
                ),
        );

    if guard.tester_ran {
        if guard.tester_results.is_empty() {
            card = card.child(
                div()
                    .pt(px(6.0))
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(view.t("triggers.tester.no_match").into_owned()),
            );
        } else {
            let cnt = guard.tester_results.len().to_string();
            let mut results_box = div()
                .w_full()
                .pt(px(6.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    Badge::new(
                        view.t_args("triggers.tester.matched_count", &[("count", &cnt)]),
                        ct,
                    )
                    .tone(Tone::Success)
                    .size(ControlSize::Xs),
                );
            for res in &guard.tester_results {
                let cap_str = if res.captures.is_empty() {
                    String::new()
                } else {
                    let joined: Vec<String> = res
                        .captures
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect();
                    format!(" [{}]", joined.join(", "))
                };
                results_box = results_box.child(
                    div()
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(ct.elevated)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(format!("{}{cap_str}", res.rule_name)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .child(res.preview_action.clone()),
                        ),
                );
            }
            card = card.child(results_box);
        }
    }

    card.into_any_element()
}

fn render_rules_section(
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(SectionHeader::new(
            view.t("triggers.section.rules").into_owned(),
            ct,
        ))
        .child(
            Button::new(
                "trig-add-rule",
                view.t("triggers.action.add_rule").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .motion(motion)
            .on_click(dispatch(sink, TriggersMessage::AddRule)),
        );

    let mut body = div().w_full().flex().flex_col().gap(px(8.0)).child(header);

    if guard.config.rules.is_empty() {
        body = body.child(
            EmptyState::new(view.t("triggers.rules.empty").into_owned(), ct)
                .icon(ICON_TRIGGERS_ASSET_PATH)
                .motion(motion),
        );
    } else {
        let total = guard.config.rules.len();
        for (idx, rule) in guard.config.rules.iter().enumerate() {
            let expanded = guard.expanded_rule_id.as_deref() == Some(rule.id.as_str());
            let editor = if expanded {
                guard.editor.as_ref().filter(|ed| ed.rule_id == rule.id)
            } else {
                None
            };
            body = body.child(render_rule_card(
                idx,
                total,
                rule,
                expanded,
                editor,
                guard.focused_field,
                view,
                sink,
            ));
        }
    }

    body.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_rule_card(
    idx: usize,
    total: usize,
    rule: &TriggerRule,
    expanded: bool,
    editor: Option<&TriggerRuleEditor>,
    focused_field: Option<TriggerEditField>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let scope_badge = if rule.scope.is_global() {
        view.t("triggers.scope.global").into_owned()
    } else {
        let pats = rule.scope.patterns().join(", ");
        if pats.is_empty() {
            view.t("triggers.scope.scoped").into_owned()
        } else {
            pats
        }
    };

    let action_badge = view.t(rule.action.kind().i18n_key()).into_owned();
    let action_tone = match rule.action.kind() {
        TriggerActionKind::SendText => Tone::Warning,
        TriggerActionKind::Notify => Tone::Accent,
        TriggerActionKind::HighlightBadge => Tone::Danger,
        TriggerActionKind::OverrideEnvPreset => Tone::Success,
        TriggerActionKind::ToggleSessionLogging => Tone::Neutral,
    };

    let mut badges = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(4.0))
        .child(
            Badge::new(action_badge, ct)
                .tone(action_tone)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(scope_badge, ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    if rule.guardrails.fire_once {
        badges = badges.child(
            Badge::new("1×", ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );
    }

    let top_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w(px(0.0))
                .child(
                    Switch::new(
                        SharedString::from(format!("trig-rule-sw-{idx}")),
                        rule.enabled,
                        ct,
                    )
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        TriggersMessage::ToggleRuleEnabled(rule.id.clone()),
                    )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(rule.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(rule.pattern.clone()),
                        ),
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
                        SharedString::from(format!("trig-up-{idx}")),
                        IconName::ArrowUp,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .disabled(idx == 0)
                    .tooltip(view.t("triggers.action.move_up").into_owned())
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::MoveRuleUp(rule.id.clone()))),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("trig-down-{idx}")),
                        IconName::ArrowDown,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .disabled(idx + 1 >= total)
                    .tooltip(view.t("triggers.action.move_down").into_owned())
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::MoveRuleDown(rule.id.clone()),
                    )),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("trig-exp-{idx}")),
                        if expanded {
                            IconName::ChevronUp
                        } else {
                            IconName::Edit
                        },
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(ICON_SM)
                    .tooltip(
                        view.t(if expanded {
                            "triggers.action.collapse"
                        } else {
                            "triggers.action.edit"
                        })
                        .into_owned(),
                    )
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::ToggleExpandRule(rule.id.clone()),
                    )),
                )
                .child(
                    IconButton::new(
                        SharedString::from(format!("trig-del-{idx}")),
                        IconName::Trash,
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon_size(12.0)
                    .tooltip(view.t("triggers.action.delete").into_owned())
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::DeleteRule(rule.id.clone()))),
                ),
        );

    let mut card = Card::new(ct)
        .elevation(Elevation::Flat)
        .padding(10.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(top_row)
                .child(badges),
        );

    if let Some(ed) = editor {
        card = card.child(render_inline_editor(
            idx,
            rule,
            ed,
            focused_field,
            view,
            sink,
        ));
    }

    card.into_any_element()
}

fn render_inline_editor(
    idx: usize,
    rule: &TriggerRule,
    ed: &TriggerRuleEditor,
    focused_field: Option<TriggerEditField>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let rule_id = rule.id.clone();

    let validation_err =
        validate_trigger_pattern(rule.match_mode, &rule.pattern, rule.case_insensitive).err();

    let match_mode_ctrl = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-mode-kw-{idx}")),
                view.t("triggers.match.keyword").into_owned(),
                ct,
            )
            .active(rule.match_mode == TriggerMatchMode::Keyword)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleMatchMode {
                    rule_id: rule_id.clone(),
                    mode: TriggerMatchMode::Keyword,
                },
            )),
        )
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-mode-re-{idx}")),
                view.t("triggers.match.regex").into_owned(),
                ct,
            )
            .active(rule.match_mode == TriggerMatchMode::Regex)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleMatchMode {
                    rule_id: rule_id.clone(),
                    mode: TriggerMatchMode::Regex,
                },
            )),
        );

    let scope_ctrl = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-scope-global-{idx}")),
                view.t("triggers.scope.global").into_owned(),
                ct,
            )
            .active(rule.scope.is_global())
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleScopeGlobal {
                    rule_id: rule_id.clone(),
                    global: true,
                },
            )),
        )
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-scope-scoped-{idx}")),
                view.t("triggers.scope.scoped").into_owned(),
                ct,
            )
            .active(!rule.scope.is_global())
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleScopeGlobal {
                    rule_id: rule_id.clone(),
                    global: false,
                },
            )),
        );

    let mut action_ctrl = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));
    for (kidx, kind) in TriggerActionKind::ALL.iter().copied().enumerate() {
        action_ctrl = action_ctrl.child(
            Chip::new(
                SharedString::from(format!("trig-ed-act-{idx}-{kidx}")),
                view.t(kind.i18n_key()).into_owned(),
                ct,
            )
            .active(rule.action.kind() == kind)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleActionKind {
                    rule_id: rule_id.clone(),
                    kind,
                },
            )),
        );
    }

    let labeled_input = |id: String,
                         label_key: &'static str,
                         placeholder_key: &'static str,
                         field: TriggerEditField| {
        let edit = ed.edit_for(field).expect("editor field exists");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(view.t(label_key).into_owned()),
            )
            .child(
                TextInput::new(SharedString::from(id), edit.text().to_string(), ct)
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(view.t(placeholder_key).into_owned())
                    .focused(focused_field == Some(field))
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch(sink, TriggersMessage::FocusField(Some(field))))
                    .on_selection_change(dispatch_selection(sink, field)),
            )
    };

    let mut form = div()
        .w_full()
        .pt(px(8.0))
        .mt(px(6.0))
        .border_t_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(labeled_input(
            format!("trig-ed-name-{idx}"),
            "triggers.field.name",
            "triggers.placeholder.name",
            TriggerEditField::RuleName,
        ))
        .child(match_mode_ctrl)
        .child(labeled_input(
            format!("trig-ed-pat-{idx}"),
            "triggers.field.pattern",
            "triggers.placeholder.pattern",
            TriggerEditField::RulePattern,
        ));

    if let Some(err) = validation_err {
        form = form.child(
            Banner::new(
                SharedString::from(format!("trig-ed-err-{idx}")),
                view.t_args("triggers.error.invalid_regex", &[("message", &err)]),
                ct,
            )
            .tone(Tone::Danger)
            .icon(IconName::ShieldAlert)
            .motion(motion),
        );
    }

    if rule.match_mode == TriggerMatchMode::Regex {
        form = form.child(labeled_input(
            format!("trig-ed-pf-{idx}"),
            "triggers.field.prefilter",
            "triggers.placeholder.prefilter",
            TriggerEditField::RulePrefilter,
        ));
    }

    form = form
        .child(
            ToggleRow::new(
                SharedString::from(format!("trig-ed-ci-{idx}")),
                view.t("triggers.field.case_insensitive").into_owned(),
                rule.case_insensitive,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch(
                sink,
                TriggersMessage::ToggleRuleCaseInsensitive(rule_id.clone()),
            )),
        )
        .child(scope_ctrl);

    if !rule.scope.is_global() {
        form = form.child(labeled_input(
            format!("trig-ed-scope-pats-{idx}"),
            "triggers.field.scope_patterns",
            "triggers.placeholder.scope",
            TriggerEditField::RuleScopePatterns,
        ));
    }

    form = form.child(Divider::horizontal(ct)).child(action_ctrl);

    // Action-specific configuration controls
    match &rule.action {
        TriggerAction::SendText {
            append_newline,
            mask_in_log,
            ..
        } => {
            form = form
                .child(labeled_input(
                    format!("trig-ed-send-{idx}"),
                    "triggers.field.send_text",
                    "triggers.placeholder.send_text",
                    TriggerEditField::SendText,
                ))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("triggers.hint.send_escapes").into_owned()),
                )
                .child(
                    SettingsGroup::new(ct)
                        .motion(motion)
                        .child(
                            ToggleRow::new(
                                SharedString::from(format!("trig-ed-cr-{idx}")),
                                view.t("triggers.field.append_newline").into_owned(),
                                *append_newline,
                                ct,
                            )
                            .motion(motion)
                            .on_toggle(dispatch(
                                sink,
                                TriggersMessage::ToggleSendAppendNewline(rule_id.clone()),
                            )),
                        )
                        .child(
                            ToggleRow::new(
                                SharedString::from(format!("trig-ed-mask-{idx}")),
                                view.t("triggers.field.mask_in_log").into_owned(),
                                *mask_in_log,
                                ct,
                            )
                            .motion(motion)
                            .on_toggle(dispatch(
                                sink,
                                TriggersMessage::ToggleSendMaskInLog(rule_id.clone()),
                            )),
                        ),
                );
        }
        TriggerAction::Notify { urgency, .. } => {
            let urg_idx = match urgency {
                NotificationUrgency::Low => 0,
                NotificationUrgency::Normal => 1,
                NotificationUrgency::Critical => 2,
            };
            let urg_sink = Rc::clone(sink);
            let urg_rid = rule_id.clone();
            form = form
                .child(labeled_input(
                    format!("trig-ed-ntitle-{idx}"),
                    "triggers.field.notify_title",
                    "triggers.placeholder.notify_title",
                    TriggerEditField::NotifyTitle,
                ))
                .child(labeled_input(
                    format!("trig-ed-nbody-{idx}"),
                    "triggers.field.notify_body",
                    "triggers.placeholder.notify_body",
                    TriggerEditField::NotifyBody,
                ))
                .child(
                    SegmentedControl::new(
                        SharedString::from(format!("trig-ed-urg-{idx}")),
                        vec![
                            SegmentedItem::new(view.t("triggers.urgency.low").into_owned()),
                            SegmentedItem::new(view.t("triggers.urgency.normal").into_owned()),
                            SegmentedItem::new(view.t("triggers.urgency.critical").into_owned()),
                        ],
                        urg_idx,
                        ct,
                    )
                    .size(ControlSize::Sm)
                    .compact()
                    .motion(motion)
                    .on_change(move |sel, window, cx| {
                        let next = match sel {
                            0 => NotificationUrgency::Low,
                            2 => NotificationUrgency::Critical,
                            _ => NotificationUrgency::Normal,
                        };
                        urg_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                TriggersMessage::SetNotifyUrgency {
                                    rule_id: urg_rid.clone(),
                                    urgency: next,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
                );
        }
        TriggerAction::HighlightBadge {
            color_hex, ttl_ms, ..
        } => {
            let mut swatches = div().flex().items_center().flex_wrap().gap(px(6.0));
            for (sidx, &(hex, rgb)) in BADGE_SWATCHES.iter().enumerate() {
                let selected = color_hex.eq_ignore_ascii_case(hex);
                swatches = swatches.child(
                    SwatchPill::new(
                        SharedString::from(format!("trig-swatch-{idx}-{sidx}")),
                        rgb_to_hsla(rgb, 1.0),
                        selected,
                        ct,
                    )
                    .check_icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::SetBadgeColor {
                            rule_id: rule_id.clone(),
                            color_hex: hex.to_string(),
                        },
                    )),
                );
            }
            let mut ttl_row = div().flex().items_center().flex_wrap().gap(px(6.0));
            for (tidx, &(label, ms)) in BADGE_TTL_PRESETS.iter().enumerate() {
                ttl_row = ttl_row.child(
                    Chip::new(
                        SharedString::from(format!("trig-ttl-{idx}-{tidx}")),
                        label,
                        ct,
                    )
                    .active(*ttl_ms == ms)
                    .bordered(true)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::SetBadgeTtl {
                            rule_id: rule_id.clone(),
                            ttl_ms: ms,
                        },
                    )),
                );
            }
            form = form
                .child(labeled_input(
                    format!("trig-ed-badge-{idx}"),
                    "triggers.field.badge_text",
                    "triggers.placeholder.badge_text",
                    TriggerEditField::BadgeText,
                ))
                .child(swatches)
                .child(ttl_row);
        }
        TriggerAction::OverrideEnvPreset { preset_id } => {
            let mut env_row = div().flex().items_center().flex_wrap().gap(px(6.0));
            for (eidx, &(pid, label)) in ENV_PRESET_CHOICES.iter().enumerate() {
                env_row = env_row.child(
                    Chip::new(
                        SharedString::from(format!("trig-env-{idx}-{eidx}")),
                        label,
                        ct,
                    )
                    .active(preset_id.eq_ignore_ascii_case(pid))
                    .bordered(true)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        TriggersMessage::SetEnvPreset {
                            rule_id: rule_id.clone(),
                            preset_id: pid.to_string(),
                        },
                    )),
                );
            }
            form = form.child(env_row);
        }
        TriggerAction::ToggleSessionLogging { mode } => {
            let log_sink = Rc::clone(sink);
            let log_rid = rule_id.clone();
            form = form.child(
                SegmentedControl::new(
                    SharedString::from(format!("trig-ed-log-{idx}")),
                    SessionLogActionMode::ALL
                        .iter()
                        .map(|m| SegmentedItem::new(view.t(m.i18n_key()).into_owned()))
                        .collect(),
                    mode.index(),
                    ct,
                )
                .size(ControlSize::Sm)
                .compact()
                .motion(motion)
                .on_change(move |sel, window, cx| {
                    log_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            TriggersMessage::SetLogMode {
                                rule_id: log_rid.clone(),
                                mode: SessionLogActionMode::from_index(sel),
                            },
                        ),
                        window,
                        cx,
                    );
                }),
            );
        }
    }

    // Guardrails section
    let g = &rule.guardrails;
    let guardrails_box = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("triggers.field.guardrails").into_owned(),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        SharedString::from(format!("trig-cool-row-{idx}")),
                        view.t("triggers.field.cooldown_ms").into_owned(),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-cool-{idx}")),
                            format!("{}ms", g.cooldown_ms),
                            IconName::Minimize,
                            IconName::Plus,
                            ct,
                        )
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_decrement(dispatch(
                            sink,
                            TriggersMessage::AdjustCooldown {
                                rule_id: rule_id.clone(),
                                delta_ms: -500,
                            },
                        ))
                        .on_increment(dispatch(
                            sink,
                            TriggersMessage::AdjustCooldown {
                                rule_id: rule_id.clone(),
                                delta_ms: 500,
                            },
                        )),
                    )
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        SharedString::from(format!("trig-rate-row-{idx}")),
                        view.t("triggers.field.max_per_min").into_owned(),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-rate-{idx}")),
                            format!("{}/m", g.max_per_minute),
                            IconName::Minimize,
                            IconName::Plus,
                            ct,
                        )
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_decrement(dispatch(
                            sink,
                            TriggersMessage::AdjustMaxPerMin {
                                rule_id: rule_id.clone(),
                                delta: -1,
                            },
                        ))
                        .on_increment(dispatch(
                            sink,
                            TriggersMessage::AdjustMaxPerMin {
                                rule_id: rule_id.clone(),
                                delta: 1,
                            },
                        )),
                    )
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        SharedString::from(format!("trig-consec-row-{idx}")),
                        view.t("triggers.field.max_consec").into_owned(),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-consec-{idx}")),
                            g.max_consecutive_auto_sends.to_string(),
                            IconName::Minimize,
                            IconName::Plus,
                            ct,
                        )
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_decrement(dispatch(
                            sink,
                            TriggersMessage::AdjustMaxConsecutive {
                                rule_id: rule_id.clone(),
                                delta: -1,
                            },
                        ))
                        .on_increment(dispatch(
                            sink,
                            TriggersMessage::AdjustMaxConsecutive {
                                rule_id: rule_id.clone(),
                                delta: 1,
                            },
                        )),
                    )
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        SharedString::from(format!("trig-once-{idx}")),
                        view.t("triggers.field.fire_once").into_owned(),
                        g.fire_once,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        TriggersMessage::ToggleFireOnce(rule_id.clone()),
                    )),
                )
                .child(
                    ToggleRow::new(
                        SharedString::from(format!("trig-stop-{idx}")),
                        view.t("triggers.field.stop_on_match").into_owned(),
                        rule.stop_on_match,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, TriggersMessage::ToggleStopOnMatch(rule_id))),
                ),
        );

    form.child(guardrails_box).into_any_element()
}

fn render_audit_section(
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(SectionHeader::new(
            view.t("triggers.section.audit").into_owned(),
            ct,
        ))
        .child(
            Button::new(
                "trig-clear-audit",
                view.t("triggers.action.clear_log").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Trash)
            .disabled(guard.audit_log.is_empty())
            .motion(motion)
            .on_click(dispatch(sink, TriggersMessage::ClearAuditLog)),
        );

    let mut box_el = div().w_full().flex().flex_col().gap(px(6.0)).child(header);

    if guard.audit_log.is_empty() {
        box_el = box_el.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("triggers.audit.empty").into_owned()),
        );
    } else {
        for entry in guard.audit_log.iter().take(20) {
            box_el = box_el.child(render_audit_row(entry, view));
        }
    }

    box_el.into_any_element()
}

fn render_audit_row(entry: &TriggerAuditEntry, view: &WorkspaceRenderView<'_>) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;

    let (status_badge, status_tone, detail) = match entry.outcome {
        TriggerFireOutcome::Fired => (
            view.t("triggers.audit.fired").into_owned(),
            Tone::Success,
            entry.action_summary.clone(),
        ),
        TriggerFireOutcome::Suppressed(reason) => {
            let reason_text = match reason {
                SuppressionReason::FireOnceAlreadyFired => {
                    view.t("triggers.guard.fire_once").into_owned()
                }
                SuppressionReason::CooldownActive { remaining_ms } => {
                    let ms = remaining_ms.to_string();
                    view.t_args("triggers.guard.cooldown", &[("ms", &ms)])
                }
                SuppressionReason::RateLimitExceeded { limit_per_minute } => {
                    let lim = limit_per_minute.to_string();
                    view.t_args("triggers.guard.rate_limit", &[("limit", &lim)])
                }
                SuppressionReason::MaxConsecutiveAutoSends { limit } => {
                    let lim = limit.to_string();
                    view.t_args("triggers.guard.consecutive", &[("limit", &lim)])
                }
            };
            (
                view.t("triggers.audit.suppressed").into_owned(),
                Tone::Warning,
                reason_text,
            )
        }
    };

    div()
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(ct.elevated)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(2.0))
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
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(format!("{} · {}", entry.rule_name, entry.session_label)),
                )
                .child(
                    div().flex_shrink_0().child(
                        Badge::new(status_badge, ct)
                            .tone(status_tone)
                            .size(ControlSize::Xs),
                    ),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(ct.text)
                .truncate()
                .child(detail),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(entry.matched_excerpt.clone()),
        )
        .into_any_element()
}
