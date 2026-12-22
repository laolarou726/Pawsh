//! Core built-in `Plugins` Manager preferences tab.
//!
//! Always available even when 100% of plugins are disabled so users can inspect every
//! registered plugin, see capability and fault status, toggle individual plugins live
//! without restarting, or switch between Full and Core-Only modes with one click.

use crate::i18n::{AppSettingsKey, localized_plugin_desc, localized_plugin_name};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, EmptyState, SectionHeader,
    Switch, Tone,
};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{
    HostAction, PluginCapabilities, PluginCategory, PluginDescriptor, PluginState,
};
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{HostActionSink, I18nUiExt, LocalizedTextExt};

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
                EmptyState::new(i18n.msg_shared(AppSettingsKey::PluginsPureCoreTitle), comp)
                    .description(i18n.msg_shared(AppSettingsKey::PluginsPureCoreDesc))
                    .icon(IconName::Puzzle)
                    .motion(*motion),
            )
            .into_any_element();
    }

    let summary_text = if active_count == 0 {
        i18n.fmt_shared(AppSettingsKey::plugins_summary_core_only(total))
    } else {
        i18n.fmt_shared(AppSettingsKey::plugins_summary_active(active_count, total))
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
                i18n.msg_shared(CoreKey::PluginsEnableAll),
                comp,
            )
            .variant(if active_count < total {
                ButtonVariant::Subtle
            } else {
                ButtonVariant::Secondary
            })
            .size(ControlSize::Sm)
            .icon(IconName::CheckSquare)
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
                i18n.msg_shared(CoreKey::PluginsDisableAll),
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
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::PluginsSection), comp)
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
    let status_label = is_faulted.then(|| i18n.msg_shared(CoreKey::PluginsFaulted));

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

    let localized_name = localized_plugin_name(manifest.id.as_str(), manifest.name, i18n);
    let localized_desc = localized_plugin_desc(manifest.id.as_str(), manifest.description, i18n);

    let category_text = i18n.msg(category_label_key(manifest.category));
    let category_str = category_text.as_str();
    let mut cap_labels: Vec<pawsh_core::LocalizedText> = Vec::with_capacity(6);
    for cap_key in capability_label_keys(manifest.capabilities) {
        let label = i18n.msg(cap_key);
        let label_str = label.as_str();
        if !label_str.eq_ignore_ascii_case(category_str)
            && !cap_labels
                .iter()
                .any(|existing| existing.as_str().eq_ignore_ascii_case(label_str))
        {
            cap_labels.push(label);
        }
    }
    let meta_line = if cap_labels.is_empty() {
        category_text.into_shared()
    } else {
        let mut line = String::from(category_str);
        for cap in cap_labels.iter().take(3) {
            line.push_str(" · ");
            line.push_str(cap.as_str());
        }
        let extra = cap_labels.len().saturating_sub(3);
        if extra > 0 {
            use std::fmt::Write as _;
            let _ = write!(line, " +{extra}");
        }
        gpui_kit::SharedString::from(line)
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

    let plugin_icon = IconName::for_plugin(manifest.id.as_str()).unwrap_or(IconName::Puzzle);
    let (icon_bg, icon_fg, icon_border) = if is_faulted {
        comp.tone_colors(Tone::Danger)
    } else if is_active {
        comp.tone_colors(Tone::Accent)
    } else {
        (
            theme.control_bg,
            theme.text_muted.alpha(0.75),
            theme.divider_hairline,
        )
    };
    let icon_badge = div()
        .w(px(26.0))
        .h(px(26.0))
        .mt(px(1.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .bg(icon_bg)
        .border_1()
        .border_color(icon_border)
        .flex()
        .items_center()
        .justify_center()
        .child(render_icon(plugin_icon, ICON_INLINE, icon_fg));

    let mut card_body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(icon_badge)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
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
                                .text_size(px(10.0))
                                .text_color(theme.text_muted.alpha(0.72))
                                .whitespace_nowrap()
                                .truncate()
                                .child(meta_line),
                        ),
                ),
        );

    if let Some(reason) = &desc.fault_reason {
        card_body = card_body.child(
            Banner::new(
                ("plugin-fault", idx),
                i18n.fmt_shared(AppSettingsKey::plugins_error_prefix(reason)),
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

const fn category_label_key(category: PluginCategory) -> AppSettingsKey {
    match category {
        PluginCategory::Transport => AppSettingsKey::PluginsCatTransport,
        PluginCategory::Layout => AppSettingsKey::PluginsCatLayout,
        PluginCategory::Appearance => AppSettingsKey::PluginsCatAppearance,
        PluginCategory::Chrome => AppSettingsKey::PluginsCatChrome,
        PluginCategory::Navigation => AppSettingsKey::PluginsCatNavigation,
        PluginCategory::Utility => AppSettingsKey::PluginsCatUtility,
    }
}

fn capability_label_keys(caps: PluginCapabilities) -> Vec<AppSettingsKey> {
    let mut keys = Vec::new();
    if caps.contains(PluginCapabilities::TRANSPORT) {
        keys.push(AppSettingsKey::PluginsCapTransport);
    }
    if caps.contains(PluginCapabilities::WORKSPACE_LAYOUT) {
        keys.push(AppSettingsKey::PluginsCapLayout);
    }
    if caps.contains(PluginCapabilities::SIDEBAR_UI) {
        keys.push(AppSettingsKey::PluginsCapSidebar);
    }
    if caps.contains(PluginCapabilities::STATUS_BAR_UI) {
        keys.push(AppSettingsKey::PluginsCapStatusBar);
    }
    if caps.contains(PluginCapabilities::OVERLAY_UI) {
        keys.push(AppSettingsKey::PluginsCapOverlay);
    }
    if caps.contains(PluginCapabilities::THEME_PROVIDER) {
        keys.push(AppSettingsKey::PluginsCapThemes);
    }
    if caps.contains(PluginCapabilities::SURFACE_EFFECTS) {
        keys.push(AppSettingsKey::PluginsCapWindowFx);
    }
    if caps.contains(PluginCapabilities::MOTION_EFFECTS) {
        keys.push(AppSettingsKey::PluginsCapMotion);
    }
    if caps.contains(PluginCapabilities::SETTINGS_UI) {
        keys.push(AppSettingsKey::PluginsCapSettings);
    }
    if caps.contains(PluginCapabilities::TERMINAL_BAR_UI) {
        keys.push(AppSettingsKey::PluginsCapTerminalBar);
    }
    if caps.contains(PluginCapabilities::PANE_OVERLAY_UI) {
        keys.push(AppSettingsKey::PluginsCapPaneOverlay);
    }
    if caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
        keys.push(AppSettingsKey::PluginsCapWorkspaceView);
    }
    if caps.contains(PluginCapabilities::ROW_HIGHLIGHTER) {
        keys.push(AppSettingsKey::PluginsCapHighlighter);
    }
    if caps.contains(PluginCapabilities::ENV_ISOLATION) {
        keys.push(AppSettingsKey::PluginsCapEnvIsolation);
    }
    if caps.contains(PluginCapabilities::FILE_DROP) {
        keys.push(AppSettingsKey::PluginsCapFileDrop);
    }
    if caps.contains(PluginCapabilities::SERVICES) {
        keys.push(AppSettingsKey::PluginsCapServices);
    }
    keys
}
