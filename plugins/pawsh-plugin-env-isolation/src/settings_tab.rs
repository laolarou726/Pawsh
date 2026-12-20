//! Preferences tab for `pawsh.env_isolation`: master layer switches, watermark intensity
//! slider/presets, ordered environment rule cards, inline rule editor, and custom rule CRUD.

use crate::PLUGIN_ID;
use crate::rules::{
    COLOR_SWATCHES, EditField, EnvIsolationConfig, EnvIsolationMessage, EnvIsolationState,
    EnvironmentRule, RuleEditorState,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, SliderPickHandler, WorkspaceRenderView,
    continuous_fill_slider, icon_action_button, quiet_chip, render_icon, rgb_to_hsla,
    section_divider, section_header, toggle_row,
};
use std::rc::Rc;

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

/// Renders the `Environment Isolation` Preferences tab.
pub fn render_settings_tab(
    state: &EnvIsolationState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let cfg = &state.config;

    // Watermark intensity slider + quick presets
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

    let opacity_presets = [
        (
            "subtle",
            0.50f32,
            view.t("env_isolation.settings.opacity.subtle").into_owned(),
        ),
        (
            "default",
            1.00f32,
            view.t("env_isolation.settings.opacity.default")
                .into_owned(),
        ),
        (
            "clear",
            1.50f32,
            view.t("env_isolation.settings.opacity.clear").into_owned(),
        ),
        (
            "strong",
            2.00f32,
            view.t("env_isolation.settings.opacity.strong").into_owned(),
        ),
    ];
    let mut preset_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (slug, scale, label) in opacity_presets {
        let active = (cfg.watermark_opacity_scale - scale).abs() < 0.08;
        preset_chips = preset_chips.child(quiet_chip(
            format!("env-wm-preset-{slug}"),
            label,
            active,
            !cfg.enable_watermark,
            theme,
            dispatch_msg(sink, EnvIsolationMessage::SetWatermarkScale(scale)),
        ));
    }

    let watermark_slider_section = div()
        .w_full()
        .px(px(6.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_header(
            view.t("env_isolation.settings.watermark_opacity")
                .into_owned(),
            Some(SharedString::from(pct_label)),
            theme,
        ))
        .child(continuous_fill_slider(
            "env-watermark-opacity-slider",
            norm,
            !cfg.enable_watermark,
            theme,
            on_pick,
        ))
        .child(preset_chips);

    // Rules header with Add + Reset actions
    let rules_header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(100.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .truncate()
                .child(view.t("env_isolation.settings.section.rules").into_owned()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(6.0))
                .child(icon_action_button(
                    "env-add-custom-rule",
                    IconName::Plus,
                    view.t("env_isolation.settings.add_rule").into_owned(),
                    true,
                    theme,
                    dispatch_msg(sink, EnvIsolationMessage::AddCustomRule),
                ))
                .child(icon_action_button(
                    "env-reset-presets",
                    IconName::RotateCcw,
                    view.t("env_isolation.settings.reset_presets").into_owned(),
                    false,
                    theme,
                    dispatch_msg(sink, EnvIsolationMessage::ResetPresets),
                )),
        );

    let mut rules_list = div().w_full().flex().flex_col().gap(px(8.0));
    for rule in &cfg.rules {
        let active_editor = state.editor.as_ref().filter(|ed| ed.rule_id == rule.id);
        rules_list = rules_list.child(render_rule_card(rule, active_editor, view, sink));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(section_header(
            view.t("env_isolation.settings.section.visuals")
                .into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "env-iso-enabled",
            view.t("env_isolation.settings.enabled.title").into_owned(),
            view.t("env_isolation.settings.enabled.subtitle")
                .into_owned(),
            cfg.enabled,
            theme,
            dispatch_msg(sink, EnvIsolationMessage::SetEnabled(!cfg.enabled)),
        ))
        .child(toggle_row(
            "env-iso-titlebar",
            view.t("env_isolation.settings.titlebar_tint.title")
                .into_owned(),
            view.t("env_isolation.settings.titlebar_tint.subtitle")
                .into_owned(),
            cfg.enable_titlebar_tint,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::SetTitlebarTint(!cfg.enable_titlebar_tint),
            ),
        ))
        .child(toggle_row(
            "env-iso-border",
            view.t("env_isolation.settings.border.title").into_owned(),
            view.t("env_isolation.settings.border.subtitle")
                .into_owned(),
            cfg.enable_border_highlight,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::SetBorderHighlight(!cfg.enable_border_highlight),
            ),
        ))
        .child(toggle_row(
            "env-iso-watermark",
            view.t("env_isolation.settings.watermark.title")
                .into_owned(),
            view.t("env_isolation.settings.watermark.subtitle")
                .into_owned(),
            cfg.enable_watermark,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::SetWatermark(!cfg.enable_watermark),
            ),
        ))
        .child(watermark_slider_section)
        .child(toggle_row(
            "env-iso-tab-accent",
            view.t("env_isolation.settings.tab_accent.title")
                .into_owned(),
            view.t("env_isolation.settings.tab_accent.subtitle")
                .into_owned(),
            cfg.enable_tab_accent,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::SetTabAccent(!cfg.enable_tab_accent),
            ),
        ))
        .child(toggle_row(
            "env-iso-pane-badge",
            view.t("env_isolation.settings.pane_badge.title")
                .into_owned(),
            view.t("env_isolation.settings.pane_badge.subtitle")
                .into_owned(),
            cfg.enable_pane_badge,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::SetPaneBadge(!cfg.enable_pane_badge),
            ),
        ))
        .child(section_divider(theme))
        .child(rules_header)
        .child(rules_list)
        .into_any_element()
}

fn render_rule_card(
    rule: &EnvironmentRule,
    editor: Option<&RuleEditorState>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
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
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            div()
                .w(px(10.0))
                .h(px(10.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(accent_hsla),
        )
        .child(
            div()
                .min_w(px(0.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if rule.enabled {
                    theme.text
                } else {
                    theme.text_muted
                })
                .truncate()
                .child(rule.name.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_border)
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(badge_fg)
                .child(rule.style.label.clone()),
        );

    if rule.style.require_broadcast_confirm {
        title_cluster = title_cluster.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.14))
                .flex()
                .items_center()
                .gap(px(3.0))
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.danger)
                .child(
                    render_icon(IconName::ShieldAlert, ICON_SM - 3.0, theme.danger).flex_shrink_0(),
                )
                .child(
                    view.t("env_isolation.settings.rule.guard_badge")
                        .into_owned(),
                ),
        );
    }

    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(4.0))
        .child(quiet_chip(
            format!("env-rule-toggle-{}", rule.id),
            if rule.enabled {
                view.t("env_isolation.settings.rule.enabled").into_owned()
            } else {
                view.t("env_isolation.settings.rule.disabled").into_owned()
            },
            rule.enabled,
            false,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleRuleEnabled(rule.id.clone()),
            ),
        ))
        .child(quiet_chip(
            format!("env-rule-edit-{}", rule.id),
            if is_editing {
                view.t("env_isolation.settings.rule.done").into_owned()
            } else {
                view.t("env_isolation.settings.rule.edit").into_owned()
            },
            is_editing,
            false,
            theme,
            if is_editing {
                dispatch_msg(sink, EnvIsolationMessage::FinishEditRule)
            } else {
                dispatch_msg(sink, EnvIsolationMessage::StartEditRule(rule.id.clone()))
            },
        ));

    if !rule.builtin {
        actions = actions.child(quiet_chip(
            format!("env-rule-del-{}", rule.id),
            view.t("env_isolation.settings.rule.delete").into_owned(),
            false,
            false,
            theme,
            dispatch_msg(sink, EnvIsolationMessage::DeleteRule(rule.id.clone())),
        ));
    }

    let pattern_summary = if rule.host_patterns.is_empty() {
        view.t("env_isolation.settings.rule.patterns_empty")
            .into_owned()
    } else {
        rule.host_patterns.join(", ")
    };

    let mut card = div()
        .w_full()
        .p(px(9.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .bg(theme.control_bg)
        .border_1()
        .border_color(if is_editing {
            accent_hsla
        } else {
            theme.subtle_border
        })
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
                .text_color(theme.text_muted)
                .truncate()
                .child(pattern_summary),
        );

    if let Some(ed) = editor {
        card = card.child(render_inline_editor(rule, ed, view, theme, sink));
    }

    card.into_any_element()
}

fn render_inline_editor(
    rule: &EnvironmentRule,
    editor: &RuleEditorState,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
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
            div()
                .id(SharedString::from(format!(
                    "env-swatch-{}-{}",
                    rule.id, swatch.id
                )))
                .h(px(22.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(7.0))
                .rounded(px(6.0))
                .bg(if selected {
                    rgb_to_hsla(swatch.border_color, 0.20)
                } else {
                    theme.window_bg
                })
                .border_1()
                .border_color(if selected {
                    rgb_to_hsla(swatch.border_color, 0.90)
                } else {
                    theme.subtle_border
                })
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_size(px(10.5))
                .text_color(theme.text)
                .cursor_pointer()
                .on_click(move |_, window, cx| on_pick(window, cx))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb_to_hsla(swatch.border_color, 1.0)),
                )
                .child(swatch.label),
        );
    }

    div()
        .w_full()
        .pt(px(6.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(render_text_field(
            format!("env-edit-name-{}", rule.id),
            view.t("env_isolation.settings.rule.field_name")
                .into_owned(),
            &editor.name_buf,
            editor.focused_field == EditField::Name,
            EditField::Name,
            theme,
            sink,
        ))
        .child(render_text_field(
            format!("env-edit-badge-{}", rule.id),
            view.t("env_isolation.settings.rule.field_badge")
                .into_owned(),
            &editor.badge_buf,
            editor.focused_field == EditField::BadgeLabel,
            EditField::BadgeLabel,
            theme,
            sink,
        ))
        .child(render_text_field(
            format!("env-edit-tags-{}", rule.id),
            view.t("env_isolation.settings.rule.field_tags")
                .into_owned(),
            &editor.tags_buf,
            editor.focused_field == EditField::TagAliases,
            EditField::TagAliases,
            theme,
            sink,
        ))
        .child(render_text_field(
            format!("env-edit-patterns-{}", rule.id),
            view.t("env_isolation.settings.rule.field_patterns")
                .into_owned(),
            &editor.patterns_buf,
            editor.focused_field == EditField::HostPatterns,
            EditField::HostPatterns,
            theme,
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
                        .text_color(theme.text_muted)
                        .child(
                            view.t("env_isolation.settings.rule.field_color")
                                .into_owned(),
                        ),
                )
                .child(swatches_row),
        )
        .child(toggle_row(
            format!("env-edit-guard-{}", rule.id),
            view.t("env_isolation.settings.rule.guard_badge")
                .into_owned(),
            view.t("env_isolation.settings.rule.guard_toggle")
                .into_owned(),
            rule.style.require_broadcast_confirm,
            theme,
            dispatch_msg(
                sink,
                EnvIsolationMessage::ToggleRuleBroadcastGuard(rule.id.clone()),
            ),
        ))
        .into_any_element()
}

fn render_text_field(
    id: String,
    label: String,
    value: &str,
    focused: bool,
    field: EditField,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let on_focus = dispatch_msg(sink, EnvIsolationMessage::FocusEditField(field));
    let mut input = div()
        .id(SharedString::from(id))
        .w_full()
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .bg(theme.window_bg)
        .border_1()
        .border_color(if focused {
            theme.accent
        } else {
            theme.subtle_border
        })
        .flex()
        .items_center()
        .text_size(px(11.5))
        .text_color(theme.text)
        .cursor_text()
        .on_click(move |_, window, cx| on_focus(window, cx));

    if !value.is_empty() {
        input = input.child(
            div()
                .min_w(px(0.0))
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

    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(input)
        .into_any_element()
}
