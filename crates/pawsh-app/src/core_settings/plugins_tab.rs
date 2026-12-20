//! Core built-in `Plugins` Manager preferences tab.
//!
//! Always available even when 100% of plugins are disabled so users can inspect every
//! registered plugin, see capability and fault status, toggle individual plugins live
//! without restarting, or switch between Full and Core-Only modes with one click.

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::RgbColor;
use pawsh_plugin_api::{HostAction, PluginCapabilities, PluginDescriptor, PluginState};
use pawsh_ui::HostActionSink;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::widgets::{icon_action_button, section_divider, section_header, thumb_shadow};

/// Renders Core's built-in `Plugins` manager tab inside the Preferences drawer.
pub fn render_plugins_tab(
    descriptors: &[PluginDescriptor],
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let total = descriptors.len();
    let active_count = descriptors
        .iter()
        .filter(|d| d.state == PluginState::Active)
        .count();

    if total == 0 {
        return div()
            .w_full()
            .p(px(14.0))
            .rounded(px(8.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child("Pure Core Mode"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child("No optional plugins are compiled into this build. Only core local PTY terminal, tabs, rendering, and preferences are active."),
            )
            .into_any_element();
    }

    let summary_text = if active_count == 0 {
        format!("Core-only mode · 0 of {total} active")
    } else {
        format!("{active_count} of {total} active")
    };

    let all_ids_enable: Vec<_> = descriptors.iter().map(|d| d.manifest.id.clone()).collect();
    let all_ids_disable = all_ids_enable.clone();
    let sink_enable_all = sink.clone();
    let sink_disable_all = sink.clone();

    let quick_actions = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(icon_action_button(
            "plugins-enable-all",
            IconName::Check,
            "Enable All",
            active_count < total,
            theme,
            move |window, cx| {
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
            },
        ))
        .child(icon_action_button(
            "plugins-disable-all",
            IconName::Close,
            "Disable All (Core Only)",
            false,
            theme,
            move |window, cx| {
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
            },
        ));

    let mut list = div().w_full().flex().flex_col().gap(px(8.0));
    for (idx, desc) in descriptors.iter().enumerate() {
        list = list.child(render_plugin_card(idx, desc, theme, sink));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(section_header("INSTALLED PLUGINS", Some(summary_text.into()), theme))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child("Toggle any plugin live. Disabled plugins unload immediately with zero runtime overhead."),
        )
        .child(quick_actions)
        .child(section_divider(theme))
        .child(list)
        .into_any_element()
}

fn render_plugin_card(
    idx: usize,
    desc: &PluginDescriptor,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let manifest = &desc.manifest;
    let is_active = desc.state == PluginState::Active;
    let is_faulted = desc.state == PluginState::Faulted;

    let (status_label, status_bg, status_fg) = if is_faulted {
        (
            "Faulted",
            rgb_to_hsla(theme.palette.colors.danger, 0.16),
            theme.danger,
        )
    } else if is_active {
        (
            "Active",
            rgb_to_hsla(theme.palette.colors.success, 0.14),
            theme.success,
        )
    } else {
        ("Disabled", theme.pill_bg, theme.text_muted)
    };

    let plugin_id = manifest.id.clone();
    let target_enabled = !desc.enabled;
    let sink_toggle = sink.clone();

    let track_bg = if desc.enabled {
        theme.accent
    } else {
        theme.control_active_bg
    };

    let toggle = div()
        .id(("plugin-toggle", idx))
        .w(px(34.0))
        .h(px(19.0))
        .p(px(2.0))
        .rounded_full()
        .bg(track_bg)
        .flex()
        .items_center()
        .flex_shrink_0()
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            sink_toggle(
                HostAction::SetPluginEnabled {
                    plugin_id: plugin_id.clone(),
                    enabled: target_enabled,
                },
                window,
                cx,
            );
        })
        .child(
            div()
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .bg(rgb_to_hsla(RgbColor::WHITE, 0.96))
                .shadow(thumb_shadow(theme))
                .ml(if desc.enabled { px(15.0) } else { px(0.0) }),
        );

    let mut caps_row = div().w_full().flex().flex_wrap().gap(px(4.0));
    caps_row = caps_row.child(meta_pill(manifest.category.label(), theme));
    for cap_label in capability_labels(manifest.capabilities) {
        caps_row = caps_row.child(meta_pill(cap_label, theme));
    }

    let mut card = div()
        .id(("plugin-card", idx))
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(if is_faulted {
            rgb_to_hsla(theme.palette.colors.danger, 0.45)
        } else {
            theme.subtle_border
        })
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(manifest.name),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(format!("v{}", manifest.version)),
                        )
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(status_bg)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(status_fg)
                                .child(status_label),
                        ),
                )
                .child(toggle),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(manifest.description),
        )
        .child(caps_row);

    if let Some(reason) = &desc.fault_reason {
        card = card.child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.12))
                .text_size(px(10.5))
                .text_color(theme.danger)
                .child(format!("Error: {reason}")),
        );
    }

    card.into_any_element()
}

fn meta_pill(label: &'static str, theme: &ResolvedTheme) -> AnyElement {
    div()
        .px(px(5.0))
        .py(px(1.5))
        .rounded(px(4.0))
        .bg(theme.pill_bg)
        .text_size(px(9.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .child(label)
        .into_any_element()
}

fn capability_labels(caps: PluginCapabilities) -> Vec<&'static str> {
    let mut labels = Vec::new();
    if caps.contains(PluginCapabilities::TRANSPORT) {
        labels.push("Transport");
    }
    if caps.contains(PluginCapabilities::WORKSPACE_LAYOUT) {
        labels.push("Layout");
    }
    if caps.contains(PluginCapabilities::SIDEBAR_UI) {
        labels.push("Sidebar");
    }
    if caps.contains(PluginCapabilities::STATUS_BAR_UI) {
        labels.push("Status Bar");
    }
    if caps.contains(PluginCapabilities::OVERLAY_UI) {
        labels.push("Overlay");
    }
    if caps.contains(PluginCapabilities::THEME_PROVIDER) {
        labels.push("Themes");
    }
    if caps.contains(PluginCapabilities::SURFACE_EFFECTS) {
        labels.push("Window FX");
    }
    if caps.contains(PluginCapabilities::MOTION_EFFECTS) {
        labels.push("Motion");
    }
    if caps.contains(PluginCapabilities::SETTINGS_UI) {
        labels.push("Settings");
    }
    labels
}
