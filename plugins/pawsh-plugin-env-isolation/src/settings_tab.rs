//! Preferences tab for `pawsh.env_isolation`: master layer switches, watermark intensity
//! slider & segmented tier presets, ordered environment rule cards, inline rule editor, and
//! custom rule CRUD.

use crate::PLUGIN_ID;
use crate::i18n::EnvIsolationKey;
use crate::rules::{
    COLOR_SWATCHES, DangerousCommandRule, EditField, EnvIsolationConfig, EnvIsolationMessage,
    EnvIsolationState, EnvironmentRule, RuleEditorState,
};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::{GuardSeverity, HostAction};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, EmptyState, IconButton,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingsGroup, Slider,
    StatusDot, SwatchPill, Switch, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, SliderPickHandler, WorkspaceRenderView, rgb_to_hsla,
};
use std::rc::Rc;

const WATERMARK_TIER_SCALES: [f32; 4] = [0.50, 1.00, 1.50, 2.00];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: EnvIsolationMessage,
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

fn nearest_watermark_tier(scale: f32) -> usize {
    if scale < 0.75 {
        0
    } else if scale < 1.25 {
        1
    } else if scale < 1.75 {
        2
    } else {
        3
    }
}

/// Renders the `Environment Isolation` Preferences tab.
pub fn render_settings_tab(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let layers_disabled = !cfg.enabled;
    let watermark_disabled = !cfg.enabled || !cfg.enable_watermark;

    // Watermark intensity slider + segmented tier presets
    let min_scale = EnvIsolationConfig::MIN_WATERMARK_SCALE;
    let max_scale = EnvIsolationConfig::MAX_WATERMARK_SCALE;
    let norm =
        ((cfg.watermark_opacity_scale - min_scale) / (max_scale - min_scale)).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "watermark opacity scale is a bounded non-negative UI percentage"
    )]
    let pct_value = (cfg.watermark_opacity_scale * 100.0).round() as u32;
    let pct_label = format!("{pct_value}%");
    let slider_sink = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let scale = min_scale + t.clamp(0.0, 1.0) * (max_scale - min_scale);
        slider_sink(
            HostAction::plugin_message(PLUGIN_ID, EnvIsolationMessage::SetWatermarkScale(scale)),
            window,
            cx,
        );
    });

    let tier_items = [
        view.msg(EnvIsolationKey::SettingsOpacitySubtle),
        view.msg(EnvIsolationKey::SettingsOpacityDefault),
        view.msg(EnvIsolationKey::SettingsOpacityClear),
        view.msg(EnvIsolationKey::SettingsOpacityStrong),
    ]
    .into_iter()
    .map(|label| SegmentedItem::new(label).disabled(watermark_disabled))
    .collect();

    let tier_sink = Rc::clone(sink);
    let tier_selector = SegmentedControl::new(
        "env-wm-tier-seg",
        tier_items,
        nearest_watermark_tier(cfg.watermark_opacity_scale),
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(watermark_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&scale) = WATERMARK_TIER_SCALES.get(idx) {
            tier_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    EnvIsolationMessage::SetWatermarkScale(scale),
                ),
                window,
                cx,
            );
        }
    });

    let watermark_slider_section = div()
        .w_full()
        .pl(px(26.0))
        .pr(px(12.0))
        .py(px(9.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(view.msg(EnvIsolationKey::SettingsWatermarkOpacity), ct)
                .trailing(pct_label),
        )
        .child(
            div().w_full().flex().flex_row().items_center().child(
                Slider::new("env-watermark-opacity-slider", norm, ct, on_pick)
                    .disabled(watermark_disabled)
                    .motion(motion),
            ),
        )
        .child(tier_selector);

    // Rules header with Add + Reset actions
    let rules_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(ui_rem(100.0)).child(
                SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionRules), ct)
                    .icon(IconName::ShieldAlert),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "env-add-custom-rule",
                        view.msg(EnvIsolationKey::SettingsAddRule),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::Plus)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, EnvIsolationMessage::AddCustomRule)),
                )
                .child(
                    Button::new(
                        "env-reset-presets",
                        view.msg(EnvIsolationKey::SettingsResetPresets),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, EnvIsolationMessage::ResetPresets)),
                ),
        );

    let mut rules_list = div().w_full().flex().flex_col().gap(px(8.0));
    if cfg.rules.is_empty() {
        rules_list = rules_list.child(
            Card::new(ct).padding(4.0).motion(motion).child(
                EmptyState::new(view.msg(EnvIsolationKey::SettingsRulePatternsEmpty), ct)
                    .icon(IconName::ShieldAlert)
                    .action(
                        view.msg(EnvIsolationKey::SettingsAddRule),
                        dispatch_msg(sink, EnvIsolationMessage::AddCustomRule),
                    )
                    .motion(motion),
            ),
        );
    } else {
        for rule in &cfg.rules {
            let active_editor = state.editor.as_ref().filter(|ed| ed.rule_id == rule.id);
            rules_list = rules_list.child(render_rule_card(rule, active_editor, view, sink));
        }
    }

    let root = div().w_full().flex().flex_col().gap(px(10.0)).child(
        SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionVisuals), ct)
            .icon(IconName::Palette),
    );

    let visuals_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "env-iso-enabled",
                view.msg(EnvIsolationKey::SettingsEnabledTitle),
                cfg.enabled,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetEnabled(!cfg.enabled),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-titlebar",
                view.msg(EnvIsolationKey::SettingsTitlebarTintTitle),
                cfg.enable_titlebar_tint,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetTitlebarTint(!cfg.enable_titlebar_tint),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-border",
                view.msg(EnvIsolationKey::SettingsBorderTitle),
                cfg.enable_border_highlight,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetBorderHighlight(!cfg.enable_border_highlight),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-watermark",
                view.msg(EnvIsolationKey::SettingsWatermarkTitle),
                cfg.enable_watermark,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetWatermark(!cfg.enable_watermark),
            )),
        )
        .child(watermark_slider_section)
        .child(
            ToggleRow::new(
                "env-iso-tab-accent",
                view.msg(EnvIsolationKey::SettingsTabAccentTitle),
                cfg.enable_tab_accent,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetTabAccent(!cfg.enable_tab_accent),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-pane-badge",
                view.msg(EnvIsolationKey::SettingsPaneBadgeTitle),
                cfg.enable_pane_badge,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetPaneBadge(!cfg.enable_pane_badge),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-detect-nested-remote",
                view.msg(EnvIsolationKey::SettingsDetectNestedRemoteTitle),
                cfg.detect_nested_remote_sessions,
                ct,
            )
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetDetectNestedRemote(!cfg.detect_nested_remote_sessions),
            )),
        );

    root.child(visuals_group)
        .child(Divider::horizontal(ct))
        .child(render_command_guard_section(state, view, sink))
        .child(Divider::horizontal(ct))
        .child(rules_header)
        .child(rules_list)
        .into_any_element()
}

fn render_command_guard_section(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let guard_cfg = &state.config.command_guard;
    let guard_disabled = !state.config.enabled || !guard_cfg.enabled;

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(ui_rem(120.0)).child(
                SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionGuard), ct)
                    .icon(IconName::ShieldAlert),
            ),
        )
        .child(
            Button::new(
                "env-guard-reset-rules",
                view.msg(EnvIsolationKey::SettingsGuardResetBtn),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .disabled(!state.config.enabled)
            .motion(motion)
            .on_click(dispatch_msg(sink, EnvIsolationMessage::ResetGuardRules)),
        );

    let enable_row = ToggleRow::new(
        "env-guard-enabled",
        view.msg(EnvIsolationKey::SettingsGuardEnabledTitle),
        guard_cfg.enabled,
        ct,
    )
    .disabled(!state.config.enabled)
    .motion(motion)
    .on_toggle(dispatch_msg(
        sink,
        EnvIsolationMessage::SetCommandGuardEnabled(!guard_cfg.enabled),
    ));

    // Protected environments chips (derived from configured environment rules)
    let mut env_chips = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for env_rule in &state.config.rules {
        let env_id = env_rule.id.clone();
        let active = guard_cfg
            .protected_envs
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&env_id));
        let label = if env_rule.style.label.trim().is_empty() {
            env_rule.name.clone()
        } else {
            env_rule.style.label.clone()
        };
        env_chips = env_chips.child(
            Chip::new(
                SharedString::from(format!("env-guard-env-{env_id}")),
                label,
                ct,
            )
            .active(active)
            .disabled(guard_disabled)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleProtectedEnv(env_id),
            )),
        );
    }

    let sel_sink = Rc::clone(sink);
    let add_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            div().flex_1().min_w(ui_rem(140.0)).child(
                TextInput::from_state("env-guard-new-pattern", &state.guard_pattern_input, ct)
                    .placeholder(view.msg(EnvIsolationKey::SettingsGuardAddPlaceholder))
                    .focused(state.guard_pattern_focused)
                    .monospace(true)
                    .size(ControlSize::Sm)
                    .disabled(guard_disabled)
                    .motion(motion)
                    .on_focus(dispatch_msg(
                        sink,
                        EnvIsolationMessage::FocusGuardPatternInput,
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sel_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                EnvIsolationMessage::SetGuardPatternSelection { anchor, cursor },
                            ),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(
            Chip::new(
                "env-guard-new-regex",
                view.msg(EnvIsolationKey::SettingsGuardRegexToggle),
                ct,
            )
            .active(state.guard_new_is_regex)
            .disabled(guard_disabled)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleGuardNewIsRegex,
            )),
        )
        .child(
            Button::new(
                "env-guard-add-rule",
                view.msg(EnvIsolationKey::SettingsGuardAddBtn),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Plus)
            .disabled(guard_disabled || state.guard_pattern_input.text().trim().is_empty())
            .motion(motion)
            .on_click(dispatch_msg(sink, EnvIsolationMessage::AddCustomGuardRule)),
        );

    let mut rules_col = div().w_full().flex().flex_col().gap(px(5.0));
    if guard_cfg.rules.is_empty() {
        rules_col = rules_col.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(EnvIsolationKey::SettingsGuardRulesEmpty)),
        );
    } else {
        for rule in &guard_cfg.rules {
            rules_col = rules_col.child(render_guard_rule_row(rule, guard_disabled, view, sink));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(enable_row)
                .child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text_muted)
                                .child(view.msg(EnvIsolationKey::SettingsGuardEnvsLabel)),
                        )
                        .child(env_chips)
                        .child(Divider::horizontal(ct).margin(0.0))
                        .child(add_row)
                        .child(rules_col),
                ),
        )
        .into_any_element()
}

fn render_guard_rule_row(
    rule: &DangerousCommandRule,
    parent_disabled: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let (sev_key, sev_tone) = match rule.severity {
        GuardSeverity::Critical => (EnvIsolationKey::SettingsGuardSeverityCritical, Tone::Danger),
        GuardSeverity::High => (EnvIsolationKey::SettingsGuardSeverityHigh, Tone::Warning),
        GuardSeverity::Warning => (EnvIsolationKey::SettingsGuardSeverityWarning, Tone::Neutral),
    };
    let mode_key = if rule.is_regex {
        EnvIsolationKey::SettingsGuardModeRegex
    } else {
        EnvIsolationKey::SettingsGuardModeText
    };

    let mut right = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            Badge::new(view.msg(mode_key), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(view.msg(sev_key), ct)
                .tone(sev_tone)
                .size(ControlSize::Xs),
        )
        .child(
            Switch::new(
                SharedString::from(format!("env-guard-rule-toggle-{}", rule.id)),
                rule.enabled,
                ct,
            )
            .size(ControlSize::Xs)
            .disabled(parent_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleGuardRuleEnabled(rule.id.clone()),
            )),
        );

    if !rule.builtin {
        right = right.child(
            IconButton::new(
                SharedString::from(format!("env-guard-rule-del-{}", rule.id)),
                IconName::Trash,
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .box_size(20.0)
            .icon_size(ICON_SM - 2.0)
            .disabled(parent_disabled)
            .tooltip(view.msg(EnvIsolationKey::SettingsRuleDelete))
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::DeleteGuardRule(rule.id.clone()),
            )),
        );
    }

    div()
        .w_full()
        .px(px(8.0))
        .py(px(5.5))
        .rounded(px(ct.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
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
                .gap(px(1.5))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if rule.enabled && !parent_disabled {
                            ct.text
                        } else {
                            ct.disabled_text()
                        })
                        .whitespace_nowrap()
                        .truncate()
                        .child(rule.pattern.clone()),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(10.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(rule.description.clone()),
                ),
        )
        .child(right)
        .into_any_element()
}

fn render_rule_card(
    rule: &EnvironmentRule,
    editor: Option<&RuleEditorState>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let accent_rgb = rule
        .style
        .border_color
        .or(rule.style.titlebar_tint)
        .unwrap_or(theme.palette.colors.accent);
    let accent_hsla = rgb_to_hsla(accent_rgb, 1.0);
    let badge_fg = if theme.palette.is_light {
        rgb_to_hsla(accent_rgb.lerp(theme.palette.colors.text, 0.35), 1.0)
    } else {
        accent_hsla
    };
    let badge_bg = rgb_to_hsla(accent_rgb, 0.16);
    let badge_border = rgb_to_hsla(accent_rgb, 0.45);
    let is_editing = editor.is_some();

    let mut title_cluster = div()
        .flex_1()
        .min_w(px(120.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(StatusDot::new(accent_hsla).size(9.0))
        .child(
            div()
                .min_w(px(48.0))
                .max_w(px(220.0))
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if rule.enabled {
                    ct.text
                } else {
                    ct.disabled_text()
                })
                .whitespace_nowrap()
                .truncate()
                .child(rule.name.clone()),
        );

    if !rule.style.label.trim().is_empty() {
        title_cluster = title_cluster.child(
            div()
                .flex_shrink_0()
                .max_w(px(108.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(ct.radius_xs))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_border)
                .text_size(ui_rem(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(badge_fg)
                .child(rule.style.label.clone()),
        );
    }

    if rule.style.require_broadcast_confirm {
        title_cluster = title_cluster.child(
            Badge::new(view.msg(EnvIsolationKey::SettingsRuleGuardBadge), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .max_width(110.0)
                .size(ControlSize::Xs),
        );
    }

    let edit_btn = Button::new(
        SharedString::from(format!("env-rule-edit-{}", rule.id)),
        if is_editing {
            view.msg(EnvIsolationKey::SettingsRuleDone)
        } else {
            view.msg(EnvIsolationKey::SettingsRuleEdit)
        },
        ct,
    )
    .variant(if is_editing {
        ButtonVariant::Subtle
    } else {
        ButtonVariant::Secondary
    })
    .size(ControlSize::Xs)
    .icon(if is_editing {
        IconName::Check
    } else {
        IconName::Edit
    })
    .motion(motion)
    .on_click(if is_editing {
        dispatch_msg(sink, EnvIsolationMessage::FinishEditRule)
    } else {
        dispatch_msg(sink, EnvIsolationMessage::StartEditRule(rule.id.clone()))
    });

    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(5.0))
        .child(
            Switch::new(
                SharedString::from(format!("env-rule-toggle-{}", rule.id)),
                rule.enabled,
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleRuleEnabled(rule.id.clone()),
            )),
        )
        .child(edit_btn);

    if !rule.builtin {
        actions = actions.child(
            IconButton::new(
                SharedString::from(format!("env-rule-del-{}", rule.id)),
                IconName::Trash,
                ct,
            )
            .variant(ButtonVariant::DangerOutline)
            .box_size(22.0)
            .icon_size(ICON_SM - 1.0)
            .tooltip(view.msg(EnvIsolationKey::SettingsRuleDelete))
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::DeleteRule(rule.id.clone()),
            )),
        );
    }

    let pattern_summary: SharedString = if rule.host_patterns.is_empty() {
        view.msg(EnvIsolationKey::SettingsRulePatternsEmpty)
    } else {
        SharedString::from(rule.host_patterns.join(", "))
    };

    let mut inner = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(title_cluster)
                .child(actions),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(ui_rem(10.5))
                .text_color(if rule.enabled {
                    ct.text_muted
                } else {
                    ct.disabled_text()
                })
                .whitespace_nowrap()
                .truncate()
                .child(pattern_summary),
        );

    if let Some(ed) = editor {
        let editor_enter_id = SharedString::from(format!("env-rule-editor-{}", rule.id));
        inner = inner.child(Divider::horizontal(ct).margin(0.0)).child(
            div()
                .w_full()
                .child(render_inline_editor(rule, ed, view, sink))
                .motion_enter(editor_enter_id, &motion, TransitionPreset::Fade),
        );
    }

    Card::new(ct)
        .padding(10.0)
        .motion(motion)
        .child(inner)
        .into_any_element()
}

fn render_inline_editor(
    rule: &EnvironmentRule,
    editor: &RuleEditorState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let mut swatches_row = div().flex().items_center().flex_wrap().gap(px(5.0));
    for swatch in COLOR_SWATCHES {
        let selected = rule.style.border_color == Some(swatch.border_color);
        let on_pick = dispatch_msg(
            sink,
            EnvIsolationMessage::ApplyRuleSwatch {
                rule_id: rule.id.clone(),
                swatch_id: swatch.id,
            },
        );
        swatches_row = swatches_row.child(
            SwatchPill::new(
                SharedString::from(format!("env-swatch-{}-{}", rule.id, swatch.id)),
                rgb_to_hsla(swatch.border_color, 1.0),
                selected,
                ct,
            )
            .size(ControlSize::Sm)
            .label(swatch.label)
            .check_icon(IconName::Check)
            .motion(motion)
            .on_click(on_pick),
        );
    }

    div()
        .w_full()
        .pt(px(2.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    format!("env-edit-name-{}", rule.id),
                    view.msg(EnvIsolationKey::SettingsRuleFieldName),
                    &editor.name_edit,
                    editor.focused_field == EditField::Name,
                    EditField::Name,
                    view,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    format!("env-edit-badge-{}", rule.id),
                    view.msg(EnvIsolationKey::SettingsRuleFieldBadge),
                    &editor.badge_edit,
                    editor.focused_field == EditField::BadgeLabel,
                    EditField::BadgeLabel,
                    view,
                    sink,
                ))),
        )
        .child(render_text_field(
            format!("env-edit-tags-{}", rule.id),
            view.msg(EnvIsolationKey::SettingsRuleFieldTags),
            &editor.tags_edit,
            editor.focused_field == EditField::TagAliases,
            EditField::TagAliases,
            view,
            sink,
        ))
        .child(render_text_field(
            format!("env-edit-patterns-{}", rule.id),
            view.msg(EnvIsolationKey::SettingsRuleFieldPatterns),
            &editor.patterns_edit,
            editor.focused_field == EditField::HostPatterns,
            EditField::HostPatterns,
            view,
            sink,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(view.msg(EnvIsolationKey::SettingsRuleFieldColor)),
                )
                .child(swatches_row),
        )
        .child(
            ToggleRow::new(
                SharedString::from(format!("env-edit-guard-{}", rule.id)),
                view.msg(EnvIsolationKey::SettingsRuleGuardToggle),
                rule.style.require_broadcast_confirm,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleRuleBroadcastGuard(rule.id.clone()),
            )),
        )
        .into_any_element()
}

fn render_text_field(
    id: String,
    label: impl Into<SharedString>,
    edit: &TextEditState,
    focused: bool,
    field: EditField,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let label = label.into();
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let monospace = matches!(field, EditField::TagAliases | EditField::HostPatterns);
    let sel_sink = Rc::clone(sink);

    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .min_w(px(0.0))
                .whitespace_nowrap()
                .truncate()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if focused { ct.accent } else { ct.text_muted })
                .child(label),
        )
        .child(
            TextInput::from_state(SharedString::from(id), edit, ct)
                .focused(focused)
                .monospace(monospace)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch_msg(
                    sink,
                    EnvIsolationMessage::FocusEditField(field),
                ))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            EnvIsolationMessage::SetFieldSelection {
                                field,
                                anchor,
                                cursor,
                            },
                        ),
                        window,
                        cx,
                    );
                }),
        )
        .into_any_element()
}
