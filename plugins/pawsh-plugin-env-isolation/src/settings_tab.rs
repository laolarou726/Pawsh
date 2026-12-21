//! Preferences tab for `pawsh.env_isolation`: master layer switches, watermark intensity
//! slider & segmented tier presets, ordered environment rule cards, inline rule editor, and
//! custom rule CRUD.

use crate::PLUGIN_ID;
use crate::rules::{
    COLOR_SWATCHES, DangerousCommandRule, EditField, EnvIsolationConfig, EnvIsolationMessage,
    EnvIsolationState, EnvironmentRule, RuleEditorState,
};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_plugin_api::{GuardSeverity, HostAction};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, Divider, Elevation, EmptyState,
    IconButton, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, Slider,
    StatusDot, SwatchPill, Switch, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, SliderPickHandler, WorkspaceRenderView, rgb_to_hsla,
};
use std::rc::Rc;

const WATERMARK_TIER_SCALES: [f32; 4] = [0.50, 1.00, 1.50, 2.00];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: EnvIsolationMessage,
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
    let pct_label = format!("{}%", (cfg.watermark_opacity_scale * 100.0).round() as u32);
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
        view.t("env_isolation.settings.opacity.subtle").into_owned(),
        view.t("env_isolation.settings.opacity.default")
            .into_owned(),
        view.t("env_isolation.settings.opacity.clear").into_owned(),
        view.t("env_isolation.settings.opacity.strong").into_owned(),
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

    let watermark_slider_section = Card::new(ct).padding(10.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                SectionHeader::new(
                    view.t("env_isolation.settings.watermark_opacity")
                        .into_owned(),
                    ct,
                )
                .trailing(pct_label),
            )
            .child(
                div().w_full().flex().flex_row().items_center().child(
                    Slider::new("env-watermark-opacity-slider", norm, ct, on_pick)
                        .disabled(watermark_disabled)
                        .motion(motion),
                ),
            )
            .child(tier_selector),
    );

    // Rules header with Add + Reset actions
    let rules_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(px(100.0)).child(
                SectionHeader::new(
                    view.t("env_isolation.settings.section.rules").into_owned(),
                    ct,
                )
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
                        view.t("env_isolation.settings.add_rule").into_owned(),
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
                        view.t("env_isolation.settings.reset_presets").into_owned(),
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
                EmptyState::new(
                    view.t("env_isolation.settings.rule.patterns_empty")
                        .into_owned(),
                    ct,
                )
                .icon(IconName::ShieldAlert)
                .action(
                    view.t("env_isolation.settings.add_rule").into_owned(),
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

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(
                view.t("env_isolation.settings.section.visuals")
                    .into_owned(),
                ct,
            )
            .icon(IconName::Layers),
        )
        .child(
            ToggleRow::new(
                "env-iso-enabled",
                view.t("env_isolation.settings.enabled.title").into_owned(),
                cfg.enabled,
                ct,
            )
            .subtitle(
                view.t("env_isolation.settings.enabled.subtitle")
                    .into_owned(),
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetEnabled(!cfg.enabled),
            )),
        );

    if !cfg.enabled {
        root = root.child(
            Banner::new(
                "env-iso-disabled-banner",
                view.t("env_isolation.settings.enabled.subtitle")
                    .into_owned(),
                ct,
            )
            .title(view.t("env_isolation.settings.rule.disabled").into_owned())
            .tone(Tone::Warning)
            .icon(IconName::ShieldAlert)
            .motion(motion),
        );
    }

    root.child(
        ToggleRow::new(
            "env-iso-titlebar",
            view.t("env_isolation.settings.titlebar_tint.title")
                .into_owned(),
            cfg.enable_titlebar_tint,
            ct,
        )
        .subtitle(
            view.t("env_isolation.settings.titlebar_tint.subtitle")
                .into_owned(),
        )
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
            view.t("env_isolation.settings.border.title").into_owned(),
            cfg.enable_border_highlight,
            ct,
        )
        .subtitle(
            view.t("env_isolation.settings.border.subtitle")
                .into_owned(),
        )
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
            view.t("env_isolation.settings.watermark.title")
                .into_owned(),
            cfg.enable_watermark,
            ct,
        )
        .subtitle(
            view.t("env_isolation.settings.watermark.subtitle")
                .into_owned(),
        )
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
            view.t("env_isolation.settings.tab_accent.title")
                .into_owned(),
            cfg.enable_tab_accent,
            ct,
        )
        .subtitle(
            view.t("env_isolation.settings.tab_accent.subtitle")
                .into_owned(),
        )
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
            view.t("env_isolation.settings.pane_badge.title")
                .into_owned(),
            cfg.enable_pane_badge,
            ct,
        )
        .subtitle(
            view.t("env_isolation.settings.pane_badge.subtitle")
                .into_owned(),
        )
        .disabled(layers_disabled)
        .motion(motion)
        .on_toggle(dispatch_msg(
            sink,
            EnvIsolationMessage::SetPaneBadge(!cfg.enable_pane_badge),
        )),
    )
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
            div().flex_1().min_w(px(120.0)).child(
                SectionHeader::new(
                    view.t("env_isolation.settings.section.guard").into_owned(),
                    ct,
                )
                .icon(IconName::ShieldAlert),
            ),
        )
        .child(
            Button::new(
                "env-guard-reset-rules",
                view.t("env_isolation.settings.guard.reset_btn")
                    .into_owned(),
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
        view.t("env_isolation.settings.guard.enabled.title")
            .into_owned(),
        guard_cfg.enabled,
        ct,
    )
    .subtitle(
        view.t("env_isolation.settings.guard.enabled.subtitle")
            .into_owned(),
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
        .items_center()
        .gap(px(6.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                TextInput::from_state("env-guard-new-pattern", &state.guard_pattern_input, ct)
                    .placeholder(
                        view.t("env_isolation.settings.guard.add_placeholder")
                            .into_owned(),
                    )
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
                view.t("env_isolation.settings.guard.regex_toggle")
                    .into_owned(),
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
                view.t("env_isolation.settings.guard.add_btn").into_owned(),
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
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .child(
                    view.t("env_isolation.settings.guard.rules_empty")
                        .into_owned(),
                ),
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
        .child(enable_row)
        .child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text_muted)
                            .child(
                                view.t("env_isolation.settings.guard.envs_label")
                                    .into_owned(),
                            ),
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
        GuardSeverity::Critical => (
            "env_isolation.settings.guard.severity.critical",
            Tone::Danger,
        ),
        GuardSeverity::High => ("env_isolation.settings.guard.severity.high", Tone::Warning),
        GuardSeverity::Warning => (
            "env_isolation.settings.guard.severity.warning",
            Tone::Neutral,
        ),
    };
    let mode_key = if rule.is_regex {
        "env_isolation.settings.guard.mode_regex"
    } else {
        "env_isolation.settings.guard.mode_text"
    };

    let mut right = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            Badge::new(view.t(mode_key).into_owned(), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        )
        .child(
            Badge::new(view.t(sev_key).into_owned(), ct)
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
            .tooltip(view.t("env_isolation.settings.rule.delete").into_owned())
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
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if rule.enabled && !parent_disabled {
                            ct.text
                        } else {
                            ct.disabled_text()
                        })
                        .truncate()
                        .child(rule.pattern.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(ct.text_muted)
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
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(StatusDot::new(accent_hsla).size(9.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.5))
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
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(badge_fg)
                .child(rule.style.label.clone()),
        );
    }

    if rule.style.require_broadcast_confirm {
        title_cluster = title_cluster.child(
            Badge::new(
                view.t("env_isolation.settings.rule.guard_badge")
                    .into_owned(),
                ct,
            )
            .tone(Tone::Danger)
            .icon(IconName::ShieldAlert)
            .max_width(110.0)
            .size(ControlSize::Xs),
        );
    }

    let edit_btn = Button::new(
        SharedString::from(format!("env-rule-edit-{}", rule.id)),
        if is_editing {
            view.t("env_isolation.settings.rule.done").into_owned()
        } else {
            view.t("env_isolation.settings.rule.edit").into_owned()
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
            .tooltip(view.t("env_isolation.settings.rule.delete").into_owned())
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::DeleteRule(rule.id.clone()),
            )),
        );
    }

    let pattern_summary = if rule.host_patterns.is_empty() {
        view.t("env_isolation.settings.rule.patterns_empty")
            .into_owned()
    } else {
        rule.host_patterns.join(", ")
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
                .text_size(px(10.5))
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
        .elevation(if is_editing {
            Elevation::Control
        } else {
            Elevation::Flat
        })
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
                .child(
                    div().flex_1().min_w(px(0.0)).child(render_text_field(
                        format!("env-edit-name-{}", rule.id),
                        view.t("env_isolation.settings.rule.field_name")
                            .into_owned(),
                        &editor.name_edit,
                        editor.focused_field == EditField::Name,
                        EditField::Name,
                        view,
                        sink,
                    )),
                )
                .child(
                    div().flex_1().min_w(px(0.0)).child(render_text_field(
                        format!("env-edit-badge-{}", rule.id),
                        view.t("env_isolation.settings.rule.field_badge")
                            .into_owned(),
                        &editor.badge_edit,
                        editor.focused_field == EditField::BadgeLabel,
                        EditField::BadgeLabel,
                        view,
                        sink,
                    )),
                ),
        )
        .child(render_text_field(
            format!("env-edit-tags-{}", rule.id),
            view.t("env_isolation.settings.rule.field_tags")
                .into_owned(),
            &editor.tags_edit,
            editor.focused_field == EditField::TagAliases,
            EditField::TagAliases,
            view,
            sink,
        ))
        .child(render_text_field(
            format!("env-edit-patterns-{}", rule.id),
            view.t("env_isolation.settings.rule.field_patterns")
                .into_owned(),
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
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(
                            view.t("env_isolation.settings.rule.field_color")
                                .into_owned(),
                        ),
                )
                .child(swatches_row),
        )
        .child(
            ToggleRow::new(
                SharedString::from(format!("env-edit-guard-{}", rule.id)),
                view.t("env_isolation.settings.rule.guard_badge")
                    .into_owned(),
                rule.style.require_broadcast_confirm,
                ct,
            )
            .subtitle(
                view.t("env_isolation.settings.rule.guard_toggle")
                    .into_owned(),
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
    label: String,
    edit: &TextEditState,
    focused: bool,
    field: EditField,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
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
                .text_size(px(10.5))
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
