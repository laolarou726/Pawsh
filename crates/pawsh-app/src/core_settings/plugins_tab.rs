//! Core built-in `Plugins` Manager preferences tab.
//!
//! Always available even when 100% of plugins are disabled so users can inspect every
//! registered plugin, see capability and fault status, toggle individual plugins live
//! without restarting, or switch between Full and Core-Only modes with one click.

use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, EmptyState, SectionHeader,
    Switch, Tone,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{
    HostAction, PluginCapabilities, PluginCategory, PluginDescriptor, PluginState,
};
use pawsh_ui::HostActionSink;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;

/// Renders Core's built-in `Plugins` manager tab inside the Preferences drawer.
pub fn render_plugins_tab(
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let total = descriptors.len();
    let active_count = descriptors
        .iter()
        .filter(|d| d.state == PluginState::Active)
        .count();

    if total == 0 {
        return Card::new(comp)
            .padding(14.0)
            .motion(*motion)
            .child(
                EmptyState::new(i18n.t("core.plugins.pure_core.title").into_owned(), comp)
                    .description(i18n.t("core.plugins.pure_core.desc").into_owned())
                    .icon(IconName::Sliders)
                    .motion(*motion),
            )
            .into_any_element();
    }

    let total_str = total.to_string();
    let active_str = active_count.to_string();
    let summary_text = if active_count == 0 {
        i18n.t_args("core.plugins.summary.core_only", &[("total", &total_str)])
    } else {
        i18n.t_args(
            "core.plugins.summary.active",
            &[("active", &active_str), ("total", &total_str)],
        )
    };

    let all_ids_enable: Vec<_> = descriptors.iter().map(|d| d.manifest.id.clone()).collect();
    let all_ids_disable = all_ids_enable.clone();
    let sink_enable_all = sink.clone();
    let sink_disable_all = sink.clone();

    let quick_actions = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(
                "plugins-enable-all",
                i18n.t("core.plugins.enable_all").into_owned(),
                comp,
            )
            .variant(if active_count < total {
                ButtonVariant::Subtle
            } else {
                ButtonVariant::Secondary
            })
            .size(ControlSize::Sm)
            .icon(IconName::Check)
            .disabled(active_count == total)
            .motion(*motion)
            .on_click(move |window, cx| {
                for id in &all_ids_enable {
                    sink_enable_all(
                        HostAction::SetPluginEnabled {
                            plugin_id: id.clone(),
                            enabled: true,
                        },
                        window,
                        cx,
                    );
                }
            }),
        )
        .child(
            Button::new(
                "plugins-disable-all",
                i18n.t("core.plugins.disable_all").into_owned(),
                comp,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .disabled(active_count == 0)
            .motion(*motion)
            .on_click(move |window, cx| {
                for id in &all_ids_disable {
                    sink_disable_all(
                        HostAction::SetPluginEnabled {
                            plugin_id: id.clone(),
                            enabled: false,
                        },
                        window,
                        cx,
                    );
                }
            }),
        );

    let mut list = div().w_full().flex().flex_col().gap(px(8.0));
    for (idx, desc) in descriptors.iter().enumerate() {
        list = list.child(render_plugin_card(idx, desc, i18n, theme, motion, sink));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            SectionHeader::new(i18n.t("core.plugins.section").into_owned(), comp)
                .trailing(summary_text),
        )
        .child(quick_actions)
        .child(Divider::horizontal(comp))
        .child(list)
        .into_any_element()
}

fn render_plugin_card(
    idx: usize,
    desc: &PluginDescriptor,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let manifest = &desc.manifest;
    let is_active = desc.state == PluginState::Active;
    let is_faulted = desc.state == PluginState::Faulted;

    let status_dot_color = if is_faulted {
        comp.danger
    } else if is_active {
        comp.success
    } else {
        theme.text_muted.alpha(0.45)
    };
    let status_label = if is_faulted {
        Some(i18n.t("core.plugins.faulted").into_owned())
    } else {
        None
    };

    let plugin_id = manifest.id.clone();
    let target_enabled = !desc.enabled;
    let sink_toggle = sink.clone();

    let toggle = Switch::new(("plugin-toggle", idx), desc.enabled, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_toggle(move |window, cx| {
            sink_toggle(
                HostAction::SetPluginEnabled {
                    plugin_id: plugin_id.clone(),
                    enabled: target_enabled,
                },
                window,
                cx,
            );
        });

    let localized_name = {
        let key = format!("core.plugins.meta.{}.name", manifest.id.as_str());
        let val = i18n.t(&key);
        if val.as_ref() == key {
            manifest.name.to_string()
        } else {
            val.into_owned()
        }
    };
    let localized_desc = {
        let key = format!("core.plugins.meta.{}.desc", manifest.id.as_str());
        let val = i18n.t(&key);
        if val.as_ref() == key {
            manifest.description.to_string()
        } else {
            val.into_owned()
        }
    };

    let category_label = i18n.t(category_label_key(manifest.category)).into_owned();
    let mut cap_labels: Vec<String> = Vec::with_capacity(6);
    for cap_key in capability_label_keys(manifest.capabilities) {
        let label = i18n.t(cap_key).into_owned();
        if !label.eq_ignore_ascii_case(&category_label)
            && !cap_labels
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&label))
        {
            cap_labels.push(label);
        }
    }
    let meta_line = if cap_labels.is_empty() {
        category_label
    } else {
        let shown: Vec<&str> = cap_labels.iter().take(3).map(String::as_str).collect();
        let extra = cap_labels.len().saturating_sub(shown.len());
        if extra > 0 {
            format!("{} · {} +{extra}", category_label, shown.join(" · "))
        } else {
            format!("{} · {}", category_label, shown.join(" · "))
        }
    };

    let mut title_row = div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(status_dot_color),
        )
        .child(
            div()
                .min_w(px(0.0))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if desc.enabled || is_faulted {
                    theme.text
                } else {
                    theme.text_muted
                })
                .whitespace_nowrap()
                .truncate()
                .child(localized_name),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .text_color(theme.text_muted.alpha(0.75))
                .child(format!("v{}", manifest.version)),
        );
    if let Some(label) = status_label {
        title_row = title_row.child(
            div().flex_shrink_0().child(
                Badge::new(label, comp)
                    .tone(Tone::Danger)
                    .size(ControlSize::Xs),
            ),
        );
    }

    let mut card_body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(title_row)
                .child(div().flex_shrink_0().child(toggle)),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .pl(px(12.0))
                .text_size(px(11.0))
                .text_color(if desc.enabled || is_faulted {
                    theme.text_muted
                } else {
                    theme.text_muted.alpha(0.78)
                })
                .child(localized_desc),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .pl(px(12.0))
                .text_size(px(10.0))
                .text_color(theme.text_muted.alpha(0.72))
                .whitespace_nowrap()
                .truncate()
                .child(meta_line),
        );

    if let Some(reason) = &desc.fault_reason {
        card_body = card_body.child(
            Banner::new(
                ("plugin-fault", idx),
                i18n.t_args("core.plugins.error_prefix", &[("reason", reason)]),
                comp,
            )
            .tone(Tone::Danger)
            .motion(*motion),
        );
    }

    Card::new(comp)
        .padding(12.0)
        .tone(if is_faulted {
            Tone::Danger
        } else {
            Tone::Neutral
        })
        .motion(*motion)
        .child(card_body)
        .into_any_element()
}

const fn category_label_key(category: PluginCategory) -> &'static str {
    match category {
        PluginCategory::Transport => "core.plugins.cat.transport",
        PluginCategory::Layout => "core.plugins.cat.layout",
        PluginCategory::Appearance => "core.plugins.cat.appearance",
        PluginCategory::Chrome => "core.plugins.cat.chrome",
        PluginCategory::Navigation => "core.plugins.cat.navigation",
        PluginCategory::Utility => "core.plugins.cat.utility",
    }
}

fn capability_label_keys(caps: PluginCapabilities) -> Vec<&'static str> {
    let mut keys = Vec::new();
    if caps.contains(PluginCapabilities::TRANSPORT) {
        keys.push("core.plugins.cap.transport");
    }
    if caps.contains(PluginCapabilities::WORKSPACE_LAYOUT) {
        keys.push("core.plugins.cap.layout");
    }
    if caps.contains(PluginCapabilities::SIDEBAR_UI) {
        keys.push("core.plugins.cap.sidebar");
    }
    if caps.contains(PluginCapabilities::STATUS_BAR_UI) {
        keys.push("core.plugins.cap.status_bar");
    }
    if caps.contains(PluginCapabilities::OVERLAY_UI) {
        keys.push("core.plugins.cap.overlay");
    }
    if caps.contains(PluginCapabilities::THEME_PROVIDER) {
        keys.push("core.plugins.cap.themes");
    }
    if caps.contains(PluginCapabilities::SURFACE_EFFECTS) {
        keys.push("core.plugins.cap.window_fx");
    }
    if caps.contains(PluginCapabilities::MOTION_EFFECTS) {
        keys.push("core.plugins.cap.motion");
    }
    if caps.contains(PluginCapabilities::SETTINGS_UI) {
        keys.push("core.plugins.cap.settings");
    }
    if caps.contains(PluginCapabilities::TERMINAL_BAR_UI) {
        keys.push("core.plugins.cap.terminal_bar");
    }
    if caps.contains(PluginCapabilities::PANE_OVERLAY_UI) {
        keys.push("core.plugins.cap.pane_overlay");
    }
    if caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
        keys.push("core.plugins.cap.workspace_view");
    }
    if caps.contains(PluginCapabilities::ROW_HIGHLIGHTER) {
        keys.push("core.plugins.cap.highlighter");
    }
    if caps.contains(PluginCapabilities::ENV_ISOLATION) {
        keys.push("core.plugins.cap.env_isolation");
    }
    if caps.contains(PluginCapabilities::FILE_DROP) {
        keys.push("core.plugins.cap.file_drop");
    }
    if caps.contains(PluginCapabilities::SERVICES) {
        keys.push("core.plugins.cap.services");
    }
    keys
}
