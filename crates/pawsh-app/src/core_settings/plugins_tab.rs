//! Core built-in `Plugins` Manager preferences tab.
//!
//! Always available even when 100% of plugins are disabled so users can inspect every
//! registered plugin, see capability and fault status, toggle individual plugins live
//! without restarting, or switch between Full and Core-Only modes with one click.

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{I18nSnapshot, RgbColor};
use pawsh_plugin_api::{
    HostAction, PluginCapabilities, PluginCategory, PluginDescriptor, PluginState,
};
use pawsh_ui::HostActionSink;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::widgets::{
    WhenExt, icon_action_button, section_divider, section_header, thumb_shadow,
};

/// Renders Core's built-in `Plugins` manager tab inside the Preferences drawer.
pub fn render_plugins_tab(
    descriptors: &[PluginDescriptor],
    i18n: &I18nSnapshot,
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
                    .child(i18n.t("core.plugins.pure_core.title").into_owned()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(i18n.t("core.plugins.pure_core.desc").into_owned()),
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
        .child(icon_action_button(
            "plugins-enable-all",
            IconName::Check,
            i18n.t("core.plugins.enable_all").into_owned(),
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
            i18n.t("core.plugins.disable_all").into_owned(),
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
        list = list.child(render_plugin_card(idx, desc, i18n, theme, sink));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(section_header(
            i18n.t("core.plugins.section").into_owned(),
            Some(summary_text.into()),
            theme,
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("core.plugins.caption").into_owned()),
        )
        .child(quick_actions)
        .child(section_divider(theme))
        .child(list)
        .into_any_element()
}

fn render_plugin_card(
    idx: usize,
    desc: &PluginDescriptor,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let manifest = &desc.manifest;
    let is_active = desc.state == PluginState::Active;
    let is_faulted = desc.state == PluginState::Faulted;

    let (status_label, status_bg, status_fg) = if is_faulted {
        (
            i18n.t("core.plugins.faulted").into_owned(),
            rgb_to_hsla(
                theme.palette.colors.danger,
                if theme.palette.is_light { 0.13 } else { 0.16 },
            ),
            theme.danger,
        )
    } else if is_active {
        (
            i18n.t("core.plugins.active").into_owned(),
            rgb_to_hsla(
                theme.palette.colors.success,
                if theme.palette.is_light { 0.12 } else { 0.15 },
            ),
            theme.success,
        )
    } else {
        (
            i18n.t("core.plugins.disabled").into_owned(),
            theme.pill_bg,
            theme.text_muted,
        )
    };

    let plugin_id = manifest.id.clone();
    let target_enabled = !desc.enabled;
    let sink_toggle = sink.clone();

    let track_bg = if desc.enabled {
        theme.accent
    } else if theme.palette.is_light {
        rgb_to_hsla(RgbColor::new(24, 28, 42), 0.22)
    } else {
        theme.control_active_bg
    };
    let track_border = if desc.enabled {
        rgb_to_hsla(theme.palette.colors.accent, 0.0)
    } else {
        theme.subtle_border
    };

    let toggle = div()
        .id(("plugin-toggle", idx))
        .w(px(34.0))
        .h(px(19.0))
        .p(px(1.5))
        .rounded_full()
        .bg(track_bg)
        .border_1()
        .border_color(track_border)
        .flex()
        .items_center()
        .when(desc.enabled, Styled::justify_end)
        .when(!desc.enabled, Styled::justify_start)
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
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .bg(rgb_to_hsla(RgbColor::WHITE, 0.98))
                .shadow(thumb_shadow(theme)),
        );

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

    let mut caps_row = div().w_full().flex().flex_wrap().gap(px(4.0));
    let category_label = i18n.t(category_label_key(manifest.category)).into_owned();
    let mut seen_pills: Vec<String> = Vec::with_capacity(8);
    seen_pills.push(category_label.clone());
    caps_row = caps_row.child(meta_pill(category_label, theme));
    for cap_key in capability_label_keys(manifest.capabilities) {
        let label = i18n.t(cap_key).into_owned();
        if !seen_pills
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&label))
        {
            seen_pills.push(label.clone());
            caps_row = caps_row.child(meta_pill(label, theme));
        }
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
                                .min_w(px(0.0))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(localized_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .child(format!("v{}", manifest.version)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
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
                .w_full()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(localized_desc),
        )
        .child(caps_row);

    if let Some(reason) = &desc.fault_reason {
        card = card.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(rgb_to_hsla(theme.palette.colors.danger, 0.12))
                .text_size(px(10.5))
                .text_color(theme.danger)
                .child(i18n.t_args("core.plugins.error_prefix", &[("reason", reason)])),
        );
    }

    card.into_any_element()
}

fn meta_pill(label: String, theme: &ResolvedTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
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
