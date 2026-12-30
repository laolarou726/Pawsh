//! Preferences tab for `pawsh.env_isolation`: master layer switches, watermark intensity
//! slider & segmented tier presets, ordered environment rule cards, inline rule editor, and
//! custom rule CRUD.

use crate::PLUGIN_ID;
use crate::i18n::EnvIsolationKey;
use crate::rules::{
    COLOR_SWATCHES, DangerousCommandRule, EditField, EnvIsolationConfig, EnvIsolationMessage,
    EnvIsolationState, EnvironmentRule, RuleEditorState,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_plugin_api::{
    GuardSeverity, PluginActions, SettingsBadgeTone, SettingsSubSectionDescriptor,
};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, EmptyState, GroupRowPosition,
    IconButton, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow,
    SettingsGroup, Slider, StatusDot, SwatchPill, Switch, TextEditState, TextInput, ToggleRow,
    Tone, labeled_field, labeled_input,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, SliderPickHandler, WorkspaceRenderView,
    resolve_theme_catalog_entries, rgb_to_hsla, swatch_dot_border,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
const WATERMARK_TIER_SCALES: [f32; 4] = [0.50, 1.00, 1.50, 2.00];

/// Sub-section slug for Visual Indicators.
pub const SUB_ENV_VISUAL: &str = "visual";
/// Sub-section slug for Dangerous Command Guard.
pub const SUB_ENV_GUARD: &str = "guard";
/// Sub-section slug for Environment Rules & Presets.
pub const SUB_ENV_RULES: &str = "rules";

const TOTAL_VISUAL_LAYERS: usize = 7;

fn active_visual_layers_count(cfg: &EnvIsolationConfig) -> usize {
    [
        cfg.enable_titlebar_tint,
        cfg.enable_border_highlight,
        cfg.enable_watermark,
        cfg.enable_tab_accent,
        cfg.enable_pane_badge,
        cfg.enable_terminal_bg_tint,
        cfg.enable_auto_theme,
    ]
    .into_iter()
    .filter(|&enabled| enabled)
    .count()
}

/// Builds the macOS-style secondary sub-menu descriptors for `Environment Isolation`.
pub fn build_env_sub_sections(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let cfg = &state.config;
    let active_layers = active_visual_layers_count(cfg);
    let guard_cfg = &cfg.command_guard;
    let guard_active_rules = guard_cfg.rules.iter().filter(|r| r.enabled).count();
    let active_env_rules = cfg.rules.iter().filter(|r| r.enabled).count();
    let total_env_rules = cfg.rules.len();

    let guard_on = cfg.enabled && guard_cfg.enabled;
    let guard_badge = if guard_on {
        view.fmt(EnvIsolationKey::status_guard_summary(
            guard_cfg.protected_envs.len(),
            guard_active_rules,
        ))
        .to_string()
    } else {
        view.msg(EnvIsolationKey::SettingsRuleDisabled).to_string()
    };

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_ENV_VISUAL,
            EnvIsolationKey::SettingsSectionVisuals.key(),
            EnvIsolationKey::SubVisualDesc.key(),
        )
        .with_icon_path(IconName::Palette.asset_path())
        .with_badge(
            view.fmt(EnvIsolationKey::status_layers_count(
                active_layers,
                TOTAL_VISUAL_LAYERS,
            ))
            .to_string(),
            if cfg.enabled {
                SettingsBadgeTone::Accent
            } else {
                SettingsBadgeTone::Neutral
            },
        )
        .with_keywords([
            EnvIsolationKey::SettingsEnabledTitle.key(),
            EnvIsolationKey::SettingsTitlebarTintTitle.key(),
            EnvIsolationKey::SettingsBorderTitle.key(),
            EnvIsolationKey::SettingsWatermarkTitle.key(),
            EnvIsolationKey::SettingsTabAccentTitle.key(),
            EnvIsolationKey::SettingsPaneBadgeTitle.key(),
            EnvIsolationKey::SettingsTerminalBgTintTitle.key(),
            EnvIsolationKey::SettingsAutoThemeTitle.key(),
            "visual",
            "watermark",
            "tint",
            "auto theme",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_ENV_GUARD,
            EnvIsolationKey::SettingsSectionGuard.key(),
            EnvIsolationKey::SubGuardDesc.key(),
        )
        .with_icon_path(IconName::ShieldAlert.asset_path())
        .with_badge(
            guard_badge,
            if guard_on {
                SettingsBadgeTone::Warning
            } else {
                SettingsBadgeTone::Neutral
            },
        )
        .with_keywords([
            EnvIsolationKey::SettingsGuardEnabledTitle.key(),
            EnvIsolationKey::SettingsGuardEnvsLabel.key(),
            "dangerous command",
            "command guard",
            "rm -rf",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_ENV_RULES,
            EnvIsolationKey::SettingsSectionRules.key(),
            EnvIsolationKey::SubRulesDesc.key(),
        )
        .with_icon_path(IconName::Layers.asset_path())
        .with_badge(
            view.fmt(EnvIsolationKey::status_rules_count(
                active_env_rules,
                total_env_rules,
            ))
            .to_string(),
            if active_env_rules > 0 {
                SettingsBadgeTone::Accent
            } else {
                SettingsBadgeTone::Neutral
            },
        )
        .with_keywords([
            EnvIsolationKey::SettingsAddRule.key(),
            EnvIsolationKey::SettingsResetPresets.key(),
            "prod",
            "staging",
            "dev",
            "rules",
            "presets",
        ]),
    ]
}

/// Renders the compact Level-1 overview summary card shown above Environment Isolation sub-menu rows.
pub fn render_env_overview_header(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let active_layers = active_visual_layers_count(cfg);
    let guard_cfg = &cfg.command_guard;
    let guard_on = cfg.enabled && guard_cfg.enabled;
    let guard_active_rules = guard_cfg.rules.iter().filter(|r| r.enabled).count();
    let active_env_rules = cfg.rules.iter().filter(|r| r.enabled).count();
    let total_env_rules = cfg.rules.len();

    let master_tone = if cfg.enabled {
        Tone::Success
    } else {
        Tone::Neutral
    };
    let master_label = view.msg(if cfg.enabled {
        EnvIsolationKey::SettingsRuleEnabled
    } else {
        EnvIsolationKey::SettingsRuleDisabled
    });
    let guard_label = if guard_on {
        format!(
            "{}: {}",
            view.msg(EnvIsolationKey::SettingsSectionGuard),
            view.fmt(EnvIsolationKey::status_guard_summary(
                guard_cfg.protected_envs.len(),
                guard_active_rules,
            ))
        )
    } else {
        format!(
            "{}: {}",
            view.msg(EnvIsolationKey::SettingsSectionGuard),
            view.msg(EnvIsolationKey::SettingsRuleDisabled),
        )
    };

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
                                .child(StatusDot::from_tone(master_tone, ct).size(7.0))
                                .child(
                                    div()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .truncate()
                                        .child(view.msg(EnvIsolationKey::SettingsEnabledTitle)),
                                ),
                        )
                        .child(
                            Switch::new("env-overview-master-sw", cfg.enabled, ct)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_toggle(dispatch_msg(
                                    sink,
                                    EnvIsolationMessage::SetEnabled(!cfg.enabled),
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(ui_rem(6.0))
                        .child(
                            Badge::new(master_label, ct)
                                .tone(master_tone)
                                .size(ControlSize::Xs),
                        )
                        .child(
                            Badge::new(
                                view.fmt(EnvIsolationKey::status_layers_count(
                                    active_layers,
                                    TOTAL_VISUAL_LAYERS,
                                )),
                                ct,
                            )
                            .tone(if cfg.enabled {
                                Tone::Accent
                            } else {
                                Tone::Neutral
                            })
                            .size(ControlSize::Xs),
                        )
                        .child(
                            Badge::new(guard_label, ct)
                                .tone(if guard_on {
                                    Tone::Warning
                                } else {
                                    Tone::Neutral
                                })
                                .size(ControlSize::Xs),
                        )
                        .child(
                            Badge::new(
                                view.fmt(EnvIsolationKey::status_rules_count(
                                    active_env_rules,
                                    total_env_rules,
                                )),
                                ct,
                            )
                            .tone(Tone::Neutral)
                            .size(ControlSize::Xs),
                        ),
                ),
        )
        .into_any_element()
}

/// Renders a drilled-in sub-section for `Environment Isolation` in Sub-Menu mode.
pub fn render_settings_sub_section(
    state: &EnvIsolationState,
    sub_section_id: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    match sub_section_id {
        SUB_ENV_VISUAL => render_visuals_section(state, view, sink),
        SUB_ENV_GUARD => render_command_guard_section(state, view, sink),
        SUB_ENV_RULES => render_rules_section(state, view, sink),
        _ => render_settings_tab(state, view, sink),
    }
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: EnvIsolationMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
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

/// Renders the `Environment Isolation` Preferences tab (Flat mode).
pub fn render_settings_tab(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(render_visuals_section(state, view, sink))
        .child(render_command_guard_section(state, view, sink))
        .child(render_rules_section(state, view, sink))
        .into_any_element()
}

fn render_visuals_section(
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
            ACTIONS.message(EnvIsolationMessage::SetWatermarkScale(scale)),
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
                ACTIONS.message(EnvIsolationMessage::SetWatermarkScale(scale)),
                window,
                cx,
            );
        }
    });

    let watermark_slider_section = SettingRow::new(
        "env-watermark-opacity-row",
        view.msg(EnvIsolationKey::SettingsWatermarkOpacity),
        ct,
    )
    .badge(pct_label)
    .indent(true)
    .stacked(true)
    .disabled(watermark_disabled)
    .control(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(
                div().w_full().flex().flex_row().items_center().child(
                    Slider::new("env-watermark-opacity-slider", norm, ct, on_pick)
                        .disabled(watermark_disabled)
                        .motion(motion),
                ),
            )
            .child(tier_selector),
    )
    .motion(motion);

    let visuals_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "env-iso-enabled",
                view.msg(EnvIsolationKey::SettingsEnabledTitle),
                cfg.enabled,
                ct,
            )
            .group_position(GroupRowPosition::First)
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
            .group_position(GroupRowPosition::Middle)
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
            .group_position(GroupRowPosition::Middle)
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
            .group_position(GroupRowPosition::Middle)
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
            .group_position(GroupRowPosition::Middle)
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
            .group_position(GroupRowPosition::Middle)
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
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetDetectNestedRemote(!cfg.detect_nested_remote_sessions),
            )),
        )
        .child(
            ToggleRow::new(
                "env-iso-terminal-bg-tint",
                view.msg(EnvIsolationKey::SettingsTerminalBgTintTitle),
                cfg.enable_terminal_bg_tint,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetTerminalBgTint(!cfg.enable_terminal_bg_tint),
            )),
        )
        .child({
            let tint_disabled = !cfg.enabled || !cfg.enable_terminal_bg_tint;
            let tint_items = [
                view.msg(EnvIsolationKey::SettingsOpacitySubtle),
                view.msg(EnvIsolationKey::SettingsOpacityDefault),
                view.msg(EnvIsolationKey::SettingsOpacityClear),
                view.msg(EnvIsolationKey::SettingsOpacityStrong),
            ]
            .into_iter()
            .map(|label| SegmentedItem::new(label).disabled(tint_disabled))
            .collect();
            let tint_sink = Rc::clone(sink);
            let tint_seg = SegmentedControl::new(
                "env-bg-tint-tier-seg",
                tint_items,
                nearest_watermark_tier(cfg.bg_tint_intensity),
                ct,
            )
            .size(ControlSize::Xs)
            .pill_style(SegmentedPillStyle::Elevated)
            .disabled(tint_disabled)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&scale) = WATERMARK_TIER_SCALES.get(idx) {
                    tint_sink(
                        ACTIONS.message(EnvIsolationMessage::SetBgTintIntensity(scale)),
                        window,
                        cx,
                    );
                }
            });
            SettingRow::new(
                "env-bg-tint-intensity-row",
                view.msg(EnvIsolationKey::SettingsTerminalBgTintIntensity),
                ct,
            )
            .subtitle(view.msg(EnvIsolationKey::SettingsTerminalBgTintHcNote))
            .indent(true)
            .stacked(true)
            .disabled(tint_disabled)
            .control(tint_seg)
            .motion(motion)
        })
        .child(
            ToggleRow::new(
                "env-iso-auto-theme",
                view.msg(EnvIsolationKey::SettingsAutoThemeTitle),
                cfg.enable_auto_theme,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .indent(true)
            .disabled(layers_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                EnvIsolationMessage::SetAutoTheme(!cfg.enable_auto_theme),
            )),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionVisuals), ct)
                .icon(IconName::Palette),
        )
        .child(visuals_group)
        .into_any_element()
}

fn render_rules_section(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;

    let rules_header = SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionRules), ct)
        .icon(IconName::ShieldAlert)
        .trailing_element(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "env-add-custom-rule",
                        view.msg(EnvIsolationKey::SettingsAddRule),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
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
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, EnvIsolationMessage::ResetPresets)),
                ),
        );

    let mut rules_list = div().w_full().flex().flex_col().gap(ui_rem(8.0));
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

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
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

    let header = SectionHeader::new(view.msg(EnvIsolationKey::SettingsSectionGuard), ct)
        .icon(IconName::ShieldAlert)
        .trailing_element(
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
    .group_position(GroupRowPosition::First)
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
        .gap(ui_rem(6.0));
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
        .gap(ui_rem(6.0))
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
                            ACTIONS.message(EnvIsolationMessage::SetGuardPatternSelection {
                                anchor,
                                cursor,
                            }),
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

    let mut rules_col = div().w_full().flex().flex_col().gap(ui_rem(5.0));
    if guard_cfg.rules.is_empty() {
        rules_col = rules_col.child(
            div()
                .px(ui_rem(10.0))
                .py(ui_rem(8.0))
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
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(header)
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(enable_row)
                .child(
                    div()
                        .w_full()
                        .px(ui_rem(ct.metrics.row_pad_x))
                        .py(ui_rem(ct.metrics.row_pad_y))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(8.0))
                        .child(labeled_field(
                            view.msg(EnvIsolationKey::SettingsGuardEnvsLabel),
                            env_chips,
                            ct,
                        ))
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
        .gap(ui_rem(5.0))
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
        .px(ui_rem(8.0))
        .py(ui_rem(5.5))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(1.5))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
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
                        .min_w(ui_rem(0.0))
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
        .min_w(ui_rem(120.0))
        .overflow_hidden()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(StatusDot::new(accent_hsla).size(9.0))
        .child(
            div()
                .min_w(ui_rem(48.0))
                .max_w(ui_rem(220.0))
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
                .max_w(ui_rem(108.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .px(ui_rem(6.0))
                .py(ui_rem(1.5))
                .rounded(ui_rem(ct.radius_xs))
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

    if let Some(ref tid) = rule.style.terminal_theme_id
        && !tid.trim().is_empty()
    {
        title_cluster = title_cluster.child(
            Badge::new(tid.clone(), ct)
                .tone(Tone::Accent)
                .icon(IconName::Palette)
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
        .gap(ui_rem(5.0))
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
            .size(ControlSize::Xs)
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
        .gap(ui_rem(7.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(6.0))
                .child(title_cluster)
                .child(actions),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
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

    let mut swatches_row = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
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

    let theme_catalog = resolve_theme_catalog_entries(view.services);
    let selected_theme_id = rule.style.terminal_theme_id.as_deref();
    let mut theme_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            Chip::new(
                SharedString::from(format!("env-rule-theme-none-{}", rule.id)),
                view.msg(EnvIsolationKey::SettingsRuleThemeNone),
                ct,
            )
            .size(ControlSize::Xs)
            .active(selected_theme_id.is_none())
            .bordered(true)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                EnvIsolationMessage::SetRuleThemeId {
                    rule_id: rule.id.clone(),
                    theme_id: None,
                },
            )),
        );
    for entry in theme_catalog {
        let is_selected = selected_theme_id.is_some_and(|sel| {
            sel.eq_ignore_ascii_case(&entry.id) || sel.eq_ignore_ascii_case(&entry.name)
        });
        let bg_dot = rgb_to_hsla(entry.bg, 1.0);
        let accent_dot = rgb_to_hsla(entry.accent, 1.0);
        let dot_border = swatch_dot_border(entry.bg, view.theme.as_ref());
        let on_pick = dispatch_msg(
            sink,
            EnvIsolationMessage::SetRuleThemeId {
                rule_id: rule.id.clone(),
                theme_id: Some(entry.id.clone()),
            },
        );
        theme_row = theme_row.child(
            div()
                .id(SharedString::from(format!(
                    "env-rule-theme-{}-{}",
                    rule.id, entry.id
                )))
                .px(ui_rem(7.0))
                .py(ui_rem(3.5))
                .rounded(ui_rem(ct.radius_sm))
                .border_1()
                .border_color(if is_selected {
                    ct.accent
                } else {
                    ct.border_subtle
                })
                .bg(if is_selected {
                    ct.accent_subtle
                } else {
                    ct.control_bg
                })
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .on_click(move |_, window, cx| {
                    on_pick(window, cx);
                })
                .child(
                    div()
                        .w(ui_rem(10.0))
                        .h(ui_rem(10.0))
                        .flex_shrink_0()
                        .rounded(ui_rem(3.0))
                        .bg(bg_dot)
                        .border_1()
                        .border_color(dot_border)
                        .flex()
                        .items_end()
                        .justify_end()
                        .child(
                            div()
                                .w(ui_rem(4.0))
                                .h(ui_rem(4.0))
                                .rounded_full()
                                .bg(accent_dot),
                        ),
                )
                .child(
                    div()
                        .max_w(ui_rem(148.0))
                        .text_size(ui_rem(10.5))
                        .font_weight(if is_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_selected { ct.text } else { ct.text_muted })
                        .whitespace_nowrap()
                        .truncate()
                        .child(entry.name),
                ),
        );
    }

    div()
        .w_full()
        .pt(ui_rem(2.0))
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(ui_rem(8.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(render_text_field(
                    format!("env-edit-name-{}", rule.id),
                    view.msg(EnvIsolationKey::SettingsRuleFieldName),
                    &editor.name_edit,
                    editor.focused_field == EditField::Name,
                    EditField::Name,
                    view,
                    sink,
                )))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(render_text_field(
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
        .child(labeled_field(
            view.msg(EnvIsolationKey::SettingsRuleFieldColor),
            swatches_row,
            ct,
        ))
        .child(labeled_field(
            view.msg(EnvIsolationKey::SettingsRuleFieldTheme),
            theme_row,
            ct,
        ))
        .child(
            SettingsGroup::new(ct).motion(motion).child(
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
            ),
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
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let monospace = matches!(field, EditField::TagAliases | EditField::HostPatterns);
    let sel_sink = Rc::clone(sink);

    labeled_input(
        label,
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
                    ACTIONS.message(EnvIsolationMessage::SetFieldSelection {
                        field,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            }),
        ct,
    )
    .into_any_element()
}
