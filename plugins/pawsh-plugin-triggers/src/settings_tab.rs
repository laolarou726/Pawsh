//! Bilingual `Output Triggers` Preferences settings tab & Trigger Rules Manager UI
//! for `pawsh.triggers`.
//!
//! Provides:
//! - Master enable toggle, active/fired/suppressed badges, reset rate-limits & reset defaults
//! - Live interactive rule tester against any sample output line + optional sample host
//! - Complete rule list with enable toggle, move up/down reorder, delete, and inline editor
//!   for all 5 trigger actions and all 4 loop/rate-limit guardrails
//! - Trigger firing audit log & guardrail status section

use crate::PLUGIN_ID;
use crate::engine::{
    SessionLogActionMode, TriggerAction, TriggerActionKind, TriggerMatchMode, TriggerRule,
    TriggerScope, TriggerScopeKind, validate_trigger_pattern,
};
use crate::guardrails::SuppressionReason;
use crate::i18n::TriggersKey;
use crate::state::{
    TriggerAuditEntry, TriggerEditField, TriggerFireOutcome, TriggerRuleEditor, TriggersMessage,
    TriggersRuntime, TriggersSharedState,
};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::RgbColor;
use pawsh_plugin_api::{
    HostAction, NotificationUrgency, SettingsBadgeTone, SettingsSubSectionDescriptor,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, Elevation, EmptyState,
    GroupRowPosition, IconButton, NumericStepper, SectionHeader, SegmentedControl, SegmentedItem,
    SettingRow, SettingsGroup, StatusDot, SwatchPill, Switch, TextInput, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, ICON_SM, IconName, WorkspaceRenderView, rgb_to_hsla};
use std::rc::Rc;

/// Sub-section slug for Trigger Rules & inline editor.
pub const SUB_RULES: &str = "rules";
/// Sub-section slug for Live Rule Tester.
pub const SUB_TESTER: &str = "tester";
/// Sub-section slug for Audit Log & Guardrails.
pub const SUB_AUDIT: &str = "audit";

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
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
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
) -> impl Fn(Option<usize>, usize, &mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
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

/// Builds the macOS-style secondary sub-menu descriptors for `Output Triggers`.
pub fn build_triggers_sub_sections(
    shared: &TriggersSharedState,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let guard = shared.read();
    let compiled = shared.engine.snapshot();
    let error_count = compiled.errors().len();
    let status = guard.guardrails.status_snapshot();
    let active_count = guard.config.rules.iter().filter(|r| r.enabled).count();
    let total_count = guard.config.rules.len();

    let (rules_badge, rules_tone) = if error_count > 0 {
        (
            view.fmt(TriggersKey::status_errors_count(error_count))
                .to_string(),
            SettingsBadgeTone::Danger,
        )
    } else {
        (
            view.fmt(TriggersKey::status_rules_active(active_count, total_count))
                .to_string(),
            if guard.config.enabled {
                SettingsBadgeTone::Accent
            } else {
                SettingsBadgeTone::Neutral
            },
        )
    };

    let mut tester_desc = SettingsSubSectionDescriptor::new(
        SUB_TESTER,
        TriggersKey::SectionTester.key(),
        TriggersKey::SubTesterDesc.key(),
    )
    .with_icon_path(IconName::Play.asset_path())
    .with_keywords([
        TriggersKey::TesterLineLabel.key(),
        TriggersKey::TesterHostLabel.key(),
        TriggersKey::ActionTestRun.key(),
        "tester",
        "regex",
        "sample",
        "match",
    ]);
    if guard.tester_ran {
        let matched = guard.tester_results.len();
        let (label, tone) = if matched > 0 {
            (
                view.fmt(TriggersKey::tester_matched_count(matched))
                    .to_string(),
                SettingsBadgeTone::Success,
            )
        } else {
            (
                view.msg(TriggersKey::TesterNoMatch).to_string(),
                SettingsBadgeTone::Neutral,
            )
        };
        tester_desc = tester_desc.with_badge(label, tone);
    }

    let (audit_badge, audit_tone) = if status.total_suppressed > 0 {
        (
            view.fmt(TriggersKey::status_suppressed_count(
                status.total_suppressed,
            ))
            .to_string(),
            SettingsBadgeTone::Warning,
        )
    } else {
        (
            view.fmt(TriggersKey::badge_audit_count(guard.audit_log.len()))
                .to_string(),
            SettingsBadgeTone::Neutral,
        )
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_RULES,
            TriggersKey::SectionRules.key(),
            TriggersKey::SubRulesDesc.key(),
        )
        .with_icon_path(IconName::Zap.asset_path())
        .with_badge(rules_badge, rules_tone)
        .with_keywords([
            TriggersKey::MasterTitle.key(),
            TriggersKey::ActionAddRule.key(),
            TriggersKey::FieldPattern.key(),
            TriggersKey::FieldActionType.key(),
            TriggersKey::FieldGuardrails.key(),
            "rules",
            "trigger",
            "automation",
            "webhook",
            "script",
            "regex",
        ]),
        tester_desc,
        SettingsSubSectionDescriptor::new(
            SUB_AUDIT,
            TriggersKey::SectionAudit.key(),
            TriggersKey::SubAuditDesc.key(),
        )
        .with_icon_path(IconName::History.asset_path())
        .with_badge(audit_badge, audit_tone)
        .with_keywords([
            TriggersKey::ActionClearLog.key(),
            TriggersKey::ActionResetGuardrails.key(),
            TriggersKey::AuditFired.key(),
            TriggersKey::AuditSuppressed.key(),
            "audit",
            "log",
            "guardrails",
            "cooldown",
            "rate limit",
        ]),
    ]
}

/// Renders the compact Level-1 overview summary card shown above the sub-menu rows.
pub fn render_triggers_overview_header(
    shared: &TriggersSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let guard = shared.read();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let compiled = shared.engine.snapshot();
    let error_count = compiled.errors().len();
    let status = guard.guardrails.status_snapshot();
    let active_count = guard.config.rules.iter().filter(|r| r.enabled).count();
    let total_count = guard.config.rules.len();
    let captured_count = guard.captured_output.len();
    let enabled = guard.config.enabled;

    let status_tone = if enabled {
        Tone::Success
    } else {
        Tone::Neutral
    };
    let status_label = view.msg(if enabled {
        TriggersKey::StatusEnabled
    } else {
        TriggersKey::StatusDisabled
    });

    let mut pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Badge::new(status_label, ct)
                .tone(status_tone)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(TriggersKey::status_rules_active(active_count, total_count)),
                ct,
            )
            .tone(if enabled { Tone::Accent } else { Tone::Neutral })
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(TriggersKey::status_fired_count(status.total_fired)),
                ct,
            )
            .tone(Tone::Success)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.fmt(TriggersKey::status_suppressed_count(
                    status.total_suppressed,
                )),
                ct,
            )
            .tone(if status.total_suppressed > 0 {
                Tone::Warning
            } else {
                Tone::Neutral
            })
            .size(ControlSize::Xs),
        );

    if captured_count > 0 {
        pills = pills.child(
            Badge::new(
                view.fmt(TriggersKey::badge_captured_count(captured_count)),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        );
    }

    if error_count > 0 {
        pills = pills.child(
            Badge::new(view.fmt(TriggersKey::status_errors_count(error_count)), ct)
                .tone(Tone::Danger)
                .bordered(true)
                .icon(IconName::AlertCircle)
                .size(ControlSize::Xs),
        );
    }

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(8.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui_rem(8.0))
                                .min_w(ui_rem(0.0))
                                .flex_1()
                                .child(StatusDot::from_tone(status_tone, ct).size(7.0))
                                .child(
                                    div()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .truncate()
                                        .child(view.msg(TriggersKey::MasterTitle)),
                                ),
                        )
                        .child(
                            Switch::new("trig-overview-master-sw", enabled, ct)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_toggle(dispatch(
                                    sink,
                                    TriggersMessage::SetMasterEnabled(!enabled),
                                )),
                        ),
                )
                .child(pills)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(ui_rem(6.0))
                        .child(
                            Button::new(
                                "trig-overview-open-captured",
                                view.msg(TriggersKey::CapturedPanelTitle),
                                ct,
                            )
                            .variant(ButtonVariant::Subtle)
                            .size(ControlSize::Sm)
                            .icon(IconName::Flag)
                            .motion(motion)
                            .on_click(dispatch(sink, TriggersMessage::ToggleCapturedPanel)),
                        )
                        .child(
                            Button::new(
                                "trig-overview-reset-guardrails",
                                view.msg(TriggersKey::ActionResetGuardrails),
                                ct,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .icon(IconName::RefreshCw)
                            .motion(motion)
                            .on_click(dispatch(sink, TriggersMessage::ResetGuardrails)),
                        ),
                ),
        )
        .into_any_element()
}

/// Renders a drilled-in sub-section for `Output Triggers` in Sub-Menu mode.
pub fn render_triggers_sub_section(
    shared: &TriggersSharedState,
    sub_section_id: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let guard = shared.read();
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    match sub_section_id {
        SUB_RULES => {
            let compiled = shared.engine.snapshot();
            let errors = compiled.errors();
            let active_count = guard.config.rules.iter().filter(|r| r.enabled).count();
            let total_count = guard.config.rules.len();

            let mut header_bar = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div().flex().items_center().flex_wrap().gap(px(6.0)).child(
                        Badge::new(
                            view.fmt(TriggersKey::status_rules_active(active_count, total_count)),
                            ct,
                        )
                        .tone(if guard.config.enabled {
                            Tone::Accent
                        } else {
                            Tone::Neutral
                        })
                        .size(ControlSize::Sm),
                    ),
                )
                .child(
                    Button::new(
                        "trig-sub-reset-defaults",
                        view.msg(TriggersKey::ActionResetDefaults),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ResetDefaults)),
                );

            if !errors.is_empty() {
                header_bar = header_bar.child(
                    Badge::new(view.fmt(TriggersKey::status_errors_count(errors.len())), ct)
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
                .gap(px(12.0))
                .child(
                    SettingsGroup::new(ct).motion(motion).child(
                        ToggleRow::new(
                            "trig-sub-master-toggle",
                            view.msg(TriggersKey::MasterTitle),
                            guard.config.enabled,
                            ct,
                        )
                        .group_position(GroupRowPosition::Only)
                        .motion(motion)
                        .on_toggle(dispatch(
                            sink,
                            TriggersMessage::SetMasterEnabled(!guard.config.enabled),
                        )),
                    ),
                )
                .child(header_bar)
                .child(render_rules_section(&guard, view, sink))
                .into_any_element()
        }
        SUB_TESTER => render_tester_section(&guard, view, sink),
        SUB_AUDIT => {
            let status = guard.guardrails.status_snapshot();
            let stats_row = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            Badge::new(
                                view.fmt(TriggersKey::status_fired_count(status.total_fired)),
                                ct,
                            )
                            .tone(Tone::Success)
                            .size(ControlSize::Sm),
                        )
                        .child(
                            Badge::new(
                                view.fmt(TriggersKey::status_suppressed_count(
                                    status.total_suppressed,
                                )),
                                ct,
                            )
                            .tone(if status.total_suppressed > 0 {
                                Tone::Warning
                            } else {
                                Tone::Neutral
                            })
                            .size(ControlSize::Sm),
                        ),
                )
                .child(
                    Button::new(
                        "trig-sub-reset-guardrails",
                        view.msg(TriggersKey::ActionResetGuardrails),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ResetGuardrails)),
                );

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(stats_row)
                .child(render_audit_section(&guard, view, sink))
                .into_any_element()
        }
        _ => {
            drop(guard);
            render_triggers_tab(shared, view, sink)
        }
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

    let mut summary_pills = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Badge::new(
                view.fmt(TriggersKey::status_rules_active(active_count, total_count)),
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
                view.fmt(TriggersKey::status_fired_count(status.total_fired)),
                ct,
            )
            .tone(Tone::Success)
            .size(ControlSize::Sm),
        )
        .child(
            Badge::new(
                view.fmt(TriggersKey::status_suppressed_count(
                    status.total_suppressed,
                )),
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
        summary_pills = summary_pills.child(
            Badge::new(view.fmt(TriggersKey::status_errors_count(errors.len())), ct)
                .tone(Tone::Danger)
                .bordered(true)
                .icon(IconName::AlertCircle)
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
                    view.msg(TriggersKey::MasterTitle),
                    guard.config.enabled,
                    ct,
                )
                .group_position(GroupRowPosition::Only)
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
                        view.msg(TriggersKey::ActionResetGuardrails),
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
                        "trig-open-captured",
                        view.msg(TriggersKey::CapturedPanelTitle),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Flag)
                    .motion(motion)
                    .on_click(dispatch(sink, TriggersMessage::ToggleCapturedPanel)),
                )
                .child(
                    Button::new(
                        "trig-reset-defaults",
                        view.msg(TriggersKey::ActionResetDefaults),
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
                .gap(ui_rem(8.0))
                .child(
                    SectionHeader::new(view.msg(TriggersKey::SectionTester), ct).trailing_element(
                        Button::new("trig-test-run", view.msg(TriggersKey::ActionTestRun), ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Xs)
                            .icon(IconName::Zap)
                            .motion(motion)
                            .on_click(dispatch(sink, TriggersMessage::RunRuleTester)),
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(4.0))
                        .child(
                            div()
                                .text_size(ui_rem(11.5))
                                .text_color(ct.text)
                                .child(view.msg(TriggersKey::TesterLineLabel)),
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
                            .placeholder(view.msg(TriggersKey::TesterLinePlaceholder))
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
                                .text_size(ui_rem(11.5))
                                .text_color(ct.text)
                                .child(view.msg(TriggersKey::TesterHostLabel)),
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
                            .placeholder(view.msg(TriggersKey::TesterHostPlaceholder))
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
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(view.msg(TriggersKey::TesterNoMatch)),
            );
        } else {
            let mut results_box = div()
                .w_full()
                .pt(px(6.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    Badge::new(
                        view.fmt(TriggersKey::tester_matched_count(
                            guard.tester_results.len(),
                        )),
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
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(format!("{}{cap_str}", res.rule_name)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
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

    let header = SectionHeader::new(view.msg(TriggersKey::SectionRules), ct).trailing_element(
        Button::new("trig-add-rule", view.msg(TriggersKey::ActionAddRule), ct)
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .motion(motion)
            .on_click(dispatch(sink, TriggersMessage::AddRule)),
    );

    let mut body = div().w_full().flex().flex_col().gap(px(8.0)).child(header);

    if guard.config.rules.is_empty() {
        body = body.child(
            EmptyState::new(view.msg(TriggersKey::RulesEmpty), ct)
                .icon(IconName::Zap)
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
                idx, total, rule, expanded, editor, guard, view, sink,
            ));
        }
    }

    body.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "trigger rule card renderer accepts index, count, rule, expand state, editor, runtime, view, and action sink"
)]
fn render_rule_card(
    idx: usize,
    total: usize,
    rule: &TriggerRule,
    expanded: bool,
    editor: Option<&TriggerRuleEditor>,
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let scope_badge: SharedString = match &rule.scope {
        TriggerScope::Global => view.msg(TriggersKey::ScopeGlobal),
        TriggerScope::RemoteOnly => view.msg(TriggersKey::ScopeRemoteOnly),
        TriggerScope::Scoped { patterns } => {
            let pats = patterns.join(", ");
            if pats.is_empty() {
                view.msg(TriggersKey::ScopeScoped)
            } else {
                SharedString::from(pats)
            }
        }
    };

    let action_badge = view.msg(rule.action.kind().msg_key());
    let action_tone = match rule.action.kind() {
        TriggerActionKind::SendText | TriggerActionKind::RunScript => Tone::Warning,
        TriggerActionKind::Notify
        | TriggerActionKind::SendWebhook
        | TriggerActionKind::CaptureOutput => Tone::Accent,
        TriggerActionKind::HighlightBadge | TriggerActionKind::HighlightInline => Tone::Danger,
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
                .max_width(180.0)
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
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .truncate()
                                .child(rule.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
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
                    .tooltip(view.msg(TriggersKey::ActionMoveUp))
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
                    .tooltip(view.msg(TriggersKey::ActionMoveDown))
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
                    .tooltip(view.msg(if expanded {
                        TriggersKey::ActionCollapse
                    } else {
                        TriggersKey::ActionEdit
                    }))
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
                    .tooltip(view.msg(TriggersKey::ActionDelete))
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
        card = card.child(render_inline_editor(idx, rule, ed, guard, view, sink));
    }

    card.into_any_element()
}

fn render_inline_editor(
    idx: usize,
    rule: &TriggerRule,
    ed: &TriggerRuleEditor,
    guard: &TriggersRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let focused_field = guard.focused_field;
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
                view.msg(TriggersKey::MatchKeyword),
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
                view.msg(TriggersKey::MatchRegex),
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
                view.msg(TriggersKey::ScopeGlobal),
                ct,
            )
            .active(rule.scope.kind() == TriggerScopeKind::Global)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleScopeKind {
                    rule_id: rule_id.clone(),
                    kind: TriggerScopeKind::Global,
                },
            )),
        )
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-scope-remote-{idx}")),
                view.msg(TriggersKey::ScopeRemoteOnly),
                ct,
            )
            .active(rule.scope.kind() == TriggerScopeKind::RemoteOnly)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleScopeKind {
                    rule_id: rule_id.clone(),
                    kind: TriggerScopeKind::RemoteOnly,
                },
            )),
        )
        .child(
            Chip::new(
                SharedString::from(format!("trig-ed-scope-scoped-{idx}")),
                view.msg(TriggersKey::ScopeScoped),
                ct,
            )
            .active(rule.scope.kind() == TriggerScopeKind::Scoped)
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch(
                sink,
                TriggersMessage::SetRuleScopeKind {
                    rule_id: rule_id.clone(),
                    kind: TriggerScopeKind::Scoped,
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
                view.msg(kind.msg_key()),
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
                         label_key: TriggersKey,
                         placeholder_key: TriggersKey,
                         field: TriggerEditField| {
        let edit = ed.edit_for(field).expect("editor field exists");
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(view.msg(label_key)),
            )
            .child(
                TextInput::new(SharedString::from(id), edit.text().to_string(), ct)
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(view.msg(placeholder_key))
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
            TriggersKey::FieldName,
            TriggersKey::PlaceholderName,
            TriggerEditField::RuleName,
        ))
        .child(match_mode_ctrl)
        .child(labeled_input(
            format!("trig-ed-pat-{idx}"),
            TriggersKey::FieldPattern,
            TriggersKey::PlaceholderPattern,
            TriggerEditField::RulePattern,
        ));

    if let Some(err) = validation_err {
        form = form.child(
            Banner::new(
                SharedString::from(format!("trig-ed-err-{idx}")),
                view.fmt(TriggersKey::error_invalid_regex(&err)),
                ct,
            )
            .tone(Tone::Danger)
            .icon(IconName::AlertCircle)
            .motion(motion),
        );
    }

    if rule.match_mode == TriggerMatchMode::Regex {
        form = form.child(labeled_input(
            format!("trig-ed-pf-{idx}"),
            TriggersKey::FieldPrefilter,
            TriggersKey::PlaceholderPrefilter,
            TriggerEditField::RulePrefilter,
        ));
    }

    form = form
        .child(
            SettingsGroup::new(ct).motion(motion).child(
                ToggleRow::new(
                    SharedString::from(format!("trig-ed-ci-{idx}")),
                    view.msg(TriggersKey::FieldCaseInsensitive),
                    rule.case_insensitive,
                    ct,
                )
                .group_position(GroupRowPosition::Only)
                .motion(motion)
                .on_toggle(dispatch(
                    sink,
                    TriggersMessage::ToggleRuleCaseInsensitive(rule_id.clone()),
                )),
            ),
        )
        .child(scope_ctrl);

    if matches!(rule.scope, TriggerScope::Scoped { .. }) {
        form = form.child(labeled_input(
            format!("trig-ed-scope-pats-{idx}"),
            TriggersKey::FieldScopePatterns,
            TriggersKey::PlaceholderScope,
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
                    TriggersKey::FieldSendText,
                    TriggersKey::PlaceholderSendText,
                    TriggerEditField::SendText,
                ))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(view.fmt(TriggersKey::hint_send_escapes("${name}"))),
                )
                .child(
                    SettingsGroup::new(ct)
                        .motion(motion)
                        .child(
                            ToggleRow::new(
                                SharedString::from(format!("trig-ed-cr-{idx}")),
                                view.msg(TriggersKey::FieldAppendNewline),
                                *append_newline,
                                ct,
                            )
                            .group_position(GroupRowPosition::First)
                            .motion(motion)
                            .on_toggle(dispatch(
                                sink,
                                TriggersMessage::ToggleSendAppendNewline(rule_id.clone()),
                            )),
                        )
                        .child(
                            ToggleRow::new(
                                SharedString::from(format!("trig-ed-mask-{idx}")),
                                view.msg(TriggersKey::FieldMaskInLog),
                                *mask_in_log,
                                ct,
                            )
                            .group_position(GroupRowPosition::Last)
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
                    TriggersKey::FieldNotifyTitle,
                    TriggersKey::PlaceholderNotifyTitle,
                    TriggerEditField::NotifyTitle,
                ))
                .child(labeled_input(
                    format!("trig-ed-nbody-{idx}"),
                    TriggersKey::FieldNotifyBody,
                    TriggersKey::PlaceholderNotifyBody,
                    TriggerEditField::NotifyBody,
                ))
                .child(
                    SegmentedControl::new(
                        SharedString::from(format!("trig-ed-urg-{idx}")),
                        vec![
                            SegmentedItem::new(view.msg(TriggersKey::UrgencyLow)),
                            SegmentedItem::new(view.msg(TriggersKey::UrgencyNormal)),
                            SegmentedItem::new(view.msg(TriggersKey::UrgencyCritical)),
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
                    TriggersKey::FieldBadgeText,
                    TriggersKey::PlaceholderBadgeText,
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
                        .map(|m| SegmentedItem::new(view.msg(m.msg_key())))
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
        other => {
            if let Some(ext_ctrl) = crate::settings_actions_ui::render_extended_action_controls(
                idx, &rule.id, other, ed, guard, view, sink,
            ) {
                form = form.child(ext_ctrl);
            }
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
            view.msg(TriggersKey::FieldGuardrails),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        SharedString::from(format!("trig-cool-row-{idx}")),
                        view.msg(TriggersKey::FieldCooldownMs),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-cool-{idx}")),
                            format!("{}ms", g.cooldown_ms),
                            IconName::Minus,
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
                        view.msg(TriggersKey::FieldMaxPerMin),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-rate-{idx}")),
                            format!("{}/m", g.max_per_minute),
                            IconName::Minus,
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
                        view.msg(TriggersKey::FieldMaxConsec),
                        ct,
                    )
                    .control(
                        NumericStepper::new(
                            SharedString::from(format!("trig-consec-{idx}")),
                            g.max_consecutive_auto_sends.to_string(),
                            IconName::Minus,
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
                        view.msg(TriggersKey::FieldFireOnce),
                        g.fire_once,
                        ct,
                    )
                    .group_position(GroupRowPosition::Middle)
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        TriggersMessage::ToggleFireOnce(rule_id.clone()),
                    )),
                )
                .child(
                    ToggleRow::new(
                        SharedString::from(format!("trig-stop-{idx}")),
                        view.msg(TriggersKey::FieldStopOnMatch),
                        rule.stop_on_match,
                        ct,
                    )
                    .group_position(GroupRowPosition::Last)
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

    let header = SectionHeader::new(view.msg(TriggersKey::SectionAudit), ct).trailing_element(
        Button::new(
            "trig-clear-audit",
            view.msg(TriggersKey::ActionClearLog),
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
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(TriggersKey::AuditEmpty)),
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

    let (status_badge, status_tone, detail): (SharedString, Tone, SharedString) =
        match entry.outcome {
            TriggerFireOutcome::Fired => (
                view.msg(TriggersKey::AuditFired),
                Tone::Success,
                SharedString::from(entry.action_summary.clone()),
            ),
            TriggerFireOutcome::Suppressed(reason) => {
                let reason_text = match reason {
                    SuppressionReason::FireOnceAlreadyFired => view.msg(TriggersKey::GuardFireOnce),
                    SuppressionReason::CooldownActive { remaining_ms } => {
                        view.fmt(TriggersKey::guard_cooldown(remaining_ms))
                    }
                    SuppressionReason::RateLimitExceeded { limit_per_minute } => {
                        view.fmt(TriggersKey::guard_rate_limit(limit_per_minute))
                    }
                    SuppressionReason::MaxConsecutiveAutoSends { limit } => {
                        view.fmt(TriggersKey::guard_consecutive(limit))
                    }
                };
                (
                    view.msg(TriggersKey::AuditSuppressed),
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
                        .text_size(ui_rem(12.0))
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
                .text_size(ui_rem(11.0))
                .text_color(ct.text)
                .truncate()
                .child(detail),
        )
        .child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(entry.matched_excerpt.clone()),
        )
        .into_any_element()
}
