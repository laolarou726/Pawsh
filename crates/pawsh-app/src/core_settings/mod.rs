//! Core floating responsive Preferences modal with a grouped scrollable Left Navigation
//! Rail (`General`, `Appearance`, `Terminal & Tools`, `Remote & Security`, `Extensions` +
//! pinned `Plugins` footer) and a wide scrollable right content pane.
//!
//! Designed to scale cleanly to 13–30+ plugin settings tabs in both English and `zh-CN`
//! with zero text overlap, zero horizontal clipping, and zero PTY resize storms.

pub mod plugins_tab;
pub mod terminal_tab;

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::{LogConfig, UiSettings};
use pawsh_plugin_api::{HostAction, PluginState, SettingsTabDescriptor};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, IconName, render_icon, render_icon_path};
use pawsh_ui::theme_runtime::GlassTokens;
use pawsh_ui::widgets::quiet_icon_button;
use pawsh_ui::{HostActionSink, UiExtensionRegistry, WorkspaceRenderView};
use std::path::Path;
pub use terminal_tab::{CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState};

/// Default logical width of Core's floating Preferences modal (for callers referencing it).
pub const SETTINGS_PANEL_WIDTH: f32 = 800.0;
const SETTINGS_MODAL_MIN_WIDTH: f32 = 640.0;
const SETTINGS_MODAL_MAX_WIDTH: f32 = 820.0;
const SETTINGS_MODAL_DEFAULT_HEIGHT: f32 = 620.0;
const SETTINGS_MODAL_MIN_HEIGHT: f32 = 400.0;
const SETTINGS_MODAL_MAX_HEIGHT: f32 = 680.0;
const SETTINGS_NAV_WIDTH: f32 = 204.0;
const SETTINGS_NAV_COMPACT_WIDTH: f32 = 184.0;
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 560.0;

/// Canonical slug for Core's built-in `Terminal` preferences tab.
pub const TAB_TERMINAL: &str = "terminal";
/// Canonical slug for Core's built-in `Plugins` manager tab.
pub const TAB_PLUGINS: &str = "plugins";

/// Logical section group in the Preferences left navigation rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsNavGroup {
    Appearance,
    Tools,
    Remote,
    Extensions,
}

impl SettingsNavGroup {
    const fn i18n_key(self) -> &'static str {
        match self {
            Self::Appearance => "core.prefs.group.appearance",
            Self::Tools => "core.prefs.group.tools",
            Self::Remote => "core.prefs.group.remote",
            Self::Extensions => "core.prefs.group.extensions",
        }
    }
}

/// Classifies a plugin-contributed [`SettingsTabDescriptor`] into a clean left-rail group.
#[must_use]
pub fn classify_settings_tab_group(tab: &SettingsTabDescriptor) -> SettingsNavGroup {
    match tab.id.as_str() {
        "themes" | "colors" | "acrylic" => SettingsNavGroup::Appearance,
        "highlighter" | "intellisense" | "command_blocks" | "telemetry" => SettingsNavGroup::Tools,
        "ssh" | "env_isolation" | "ssh_tunnels" | "scp" | "sftp" => SettingsNavGroup::Remote,
        _ => {
            if tab.priority < 40 {
                SettingsNavGroup::Appearance
            } else {
                SettingsNavGroup::Extensions
            }
        }
    }
}

/// Computes responsive `(modal_width, modal_height, nav_rail_width)` from window viewport size.
#[must_use]
pub fn compute_settings_modal_geometry(viewport_w: f32, viewport_h: f32) -> (f32, f32, f32) {
    let modal_w = if viewport_w.is_finite() && viewport_w > 1.0 {
        let max_fit = (viewport_w - 24.0).max(320.0);
        (viewport_w - 64.0)
            .clamp(SETTINGS_MODAL_MIN_WIDTH, SETTINGS_MODAL_MAX_WIDTH)
            .min(max_fit)
    } else {
        SETTINGS_PANEL_WIDTH
    };
    let modal_h = if viewport_h.is_finite() && viewport_h > 1.0 {
        let max_fit = (viewport_h - 24.0).max(280.0);
        (viewport_h - 72.0)
            .clamp(SETTINGS_MODAL_MIN_HEIGHT, SETTINGS_MODAL_MAX_HEIGHT)
            .min(max_fit)
    } else {
        SETTINGS_MODAL_DEFAULT_HEIGHT
    };
    let nav_w = if modal_w < 700.0 {
        SETTINGS_NAV_COMPACT_WIDTH
    } else {
        SETTINGS_NAV_WIDTH
    };
    (modal_w, modal_h, nav_w)
}

/// Resolves the effective active tab slug, falling back cleanly to `TAB_TERMINAL`
/// if a previously selected plugin tab was just deactivated.
pub fn resolve_active_settings_tab<'a>(
    requested: &'a str,
    ui_extensions: &UiExtensionRegistry,
) -> &'a str {
    if requested == TAB_TERMINAL || requested == TAB_PLUGINS {
        return requested;
    }
    if ui_extensions
        .settings_tabs()
        .iter()
        .any(|t| t.id == requested)
    {
        return requested;
    }
    TAB_TERMINAL
}

/// Renders Core's floating centered Preferences modal with a grouped scrollable left
/// navigation rail and a spacious scrollable right content pane.
#[allow(clippy::too_many_arguments)]
pub fn render_core_settings_modal(
    active_tab: &str,
    terminal_ui: &CoreTerminalUiState,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    local_profiles: &LocalProfileCatalog,
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
    on_terminal_action: &CoreTerminalCallback,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let i18n = view.i18n.as_ref();
    let effective_tab = resolve_active_settings_tab(active_tab, ui_extensions);

    let (modal_w, modal_h, nav_w) = compute_settings_modal_geometry(
        f32::from(view.viewport_size.width),
        f32::from(view.viewport_size.height),
    );

    let active_plugins = view
        .plugin_descriptors
        .iter()
        .filter(|d| d.state == PluginState::Active)
        .count();
    let count_str = active_plugins.to_string();
    let subtitle = if active_plugins == 0 {
        i18n.t_args("core.subtitle.core_mode", &[("theme", &theme.palette.name)])
    } else if active_plugins == 1 {
        i18n.t_args(
            "core.subtitle.one_plugin",
            &[("theme", &theme.palette.name)],
        )
    } else {
        i18n.t_args(
            "core.subtitle.many_plugins",
            &[("theme", &theme.palette.name), ("count", &count_str)],
        )
    };

    let close_sink = sink.clone();
    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(px(18.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("core.preferences").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(quiet_icon_button(
            "settings-panel-close",
            IconName::Close,
            ICON_TOOLBAR,
            28.0,
            false,
            theme,
            move |window, cx| close_sink(HostAction::CloseSettings, window, cx),
        ));

    // Grouped Left Navigation Rail (never wraps or collides even with 25+ plugins in EN/zh-CN).
    let mut appearance_tabs = Vec::new();
    let mut tools_tabs = Vec::new();
    let mut remote_tabs = Vec::new();
    let mut extension_tabs = Vec::new();
    for ptab in ui_extensions.settings_tabs() {
        match classify_settings_tab_group(ptab) {
            SettingsNavGroup::Appearance => appearance_tabs.push(ptab),
            SettingsNavGroup::Tools => tools_tabs.push(ptab),
            SettingsNavGroup::Remote => remote_tabs.push(ptab),
            SettingsNavGroup::Extensions => extension_tabs.push(ptab),
        }
    }

    let mut nav_scroll = div()
        .id("settings-nav-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(px(10.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(12.0));

    // General group (Core built-in Terminal tab)
    let term_label = i18n.t("core.tab.terminal");
    nav_scroll = nav_scroll.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(render_nav_group_header(
                i18n.t("core.prefs.group.general").into_owned(),
                theme,
            ))
            .child(render_nav_item(
                TAB_TERMINAL,
                &term_label,
                None,
                Some(IconName::Type),
                None,
                effective_tab == TAB_TERMINAL,
                theme,
                sink,
            )),
    );

    for (group, items) in [
        (SettingsNavGroup::Appearance, appearance_tabs),
        (SettingsNavGroup::Tools, tools_tabs),
        (SettingsNavGroup::Remote, remote_tabs),
        (SettingsNavGroup::Extensions, extension_tabs),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut section =
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(render_nav_group_header(
                    i18n.t(group.i18n_key()).into_owned(),
                    theme,
                ));
        for ptab in items {
            section = section.child(render_nav_item(
                &ptab.id,
                &ptab.label,
                ptab.icon_path.as_deref(),
                None,
                None,
                effective_tab == ptab.id,
                theme,
                sink,
            ));
        }
        nav_scroll = nav_scroll.child(section);
    }

    // Pinned Plugins footer item so plugin management is always 1 click away.
    let plugins_label = i18n.t("core.tab.plugins");
    let plugin_badge = (!view.plugin_descriptors.is_empty()).then(|| count_str.clone());
    let nav_footer = div()
        .w_full()
        .flex_shrink_0()
        .p(px(10.0))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .child(render_nav_item(
            TAB_PLUGINS,
            &plugins_label,
            None,
            Some(IconName::Sliders),
            plugin_badge.as_deref(),
            effective_tab == TAB_PLUGINS,
            theme,
            sink,
        ));

    let left_rail = div()
        .w(px(nav_w))
        .h_full()
        .flex_shrink_0()
        .bg(theme.control_bg)
        .border_r_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(nav_scroll)
        .child(nav_footer);

    let tab_body = match effective_tab {
        TAB_TERMINAL => terminal_tab::render_terminal_tab(
            terminal_ui,
            local_profiles,
            view.terminal_settings,
            ui_settings,
            log_config,
            log_dir,
            i18n,
            theme,
            on_terminal_action,
        ),
        TAB_PLUGINS => plugins_tab::render_plugins_tab(view.plugin_descriptors, i18n, theme, sink),
        other => ui_extensions
            .render_settings_tab(other, view, sink)
            .unwrap_or_else(|| {
                terminal_tab::render_terminal_tab(
                    terminal_ui,
                    local_profiles,
                    view.terminal_settings,
                    ui_settings,
                    log_config,
                    log_dir,
                    i18n,
                    theme,
                    on_terminal_action,
                )
            }),
    };

    let body_wrapped = view.motion.wrap_fade_in(
        format!("settings-body-{effective_tab}"),
        view.motion.fast_duration,
        view.reduce_motion,
        div()
            .w_full()
            .min_w(px(0.0))
            .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
            .child(tab_body),
    );

    let scroll_body = div()
        .id("settings-panel-scroll")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(px(22.0))
        .py(px(18.0))
        .child(body_wrapped);

    let content_pane = div()
        .flex_1()
        .min_w(px(0.0))
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(scroll_body);

    let modal_card = div()
        .id("pawsh-settings-panel")
        .w(px(modal_w))
        .h(px(modal_h))
        .rounded(px(12.0))
        .bg(theme.modal_bg)
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(glass.z5_shadow())
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_color(theme.text)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(header)
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .flex_row()
                .overflow_hidden()
                .child(left_rail)
                .child(content_pane),
        );

    let animated_card =
        view.motion
            .wrap_modal_enter("pawsh-settings-modal-enter", view.reduce_motion, modal_card);

    let scrim_left_sink = sink.clone();
    let scrim_right_sink = sink.clone();
    div()
        .id("pawsh-settings-scrim")
        .absolute()
        .inset_0()
        .bg(theme.modal_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            scrim_left_sink(HostAction::CloseSettings, window, cx);
        })
        .on_mouse_down(MouseButton::Right, move |_, window, cx| {
            cx.stop_propagation();
            scrim_right_sink(HostAction::CloseSettings, window, cx);
        })
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(animated_card)
        .into_any_element()
}

/// Backward-compatible alias for [`render_core_settings_modal`].
#[allow(clippy::too_many_arguments)]
pub fn render_core_settings_drawer(
    active_tab: &str,
    terminal_ui: &CoreTerminalUiState,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    local_profiles: &LocalProfileCatalog,
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
    on_terminal_action: &CoreTerminalCallback,
) -> AnyElement {
    render_core_settings_modal(
        active_tab,
        terminal_ui,
        ui_settings,
        log_config,
        log_dir,
        local_profiles,
        view,
        ui_extensions,
        sink,
        on_terminal_action,
    )
}

fn render_nav_group_header(label: String, theme: &pawsh_ui::ResolvedTheme) -> AnyElement {
    div()
        .w_full()
        .px(px(10.0))
        .pb(px(3.0))
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_muted)
        .whitespace_nowrap()
        .truncate()
        .child(label)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_nav_item(
    tab_id: &str,
    label: &str,
    icon_path: Option<&str>,
    builtin_icon: Option<IconName>,
    trailing_badge: Option<&str>,
    active: bool,
    theme: &pawsh_ui::ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let fg = if active { theme.text } else { theme.text_muted };
    let icon_fg = if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let bg = if active {
        theme.accent_subtle_bg
    } else {
        pawsh_ui::rgb_to_hsla(theme.palette.colors.surface, 0.0)
    };
    let hover_bg = theme.control_hover_bg;
    let hover_fg = theme.text;
    let target_tab = tab_id.to_string();
    let click_sink = sink.clone();

    let mut btn = div()
        .id(format!("settings-tab-{tab_id}"))
        .w_full()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .flex_shrink_0()
        .overflow_hidden()
        .bg(bg)
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(12.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(hover_bg).text_color(hover_fg)
            }
        })
        .on_click(move |_, window, cx| {
            click_sink(HostAction::OpenSettingsTab(target_tab.clone()), window, cx);
        });

    if let Some(path) = icon_path {
        btn = btn.child(render_icon_path(path.to_string(), ICON_SM, icon_fg));
    } else if let Some(ic) = builtin_icon {
        btn = btn.child(render_icon(ic, ICON_SM, icon_fg));
    }

    btn = btn.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .whitespace_nowrap()
            .truncate()
            .child(label.to_string()),
    );

    if let Some(badge) = trailing_badge {
        btn = btn.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(5.5))
                .py(px(1.0))
                .rounded_full()
                .bg(if active {
                    pawsh_ui::rgb_to_hsla(theme.palette.colors.accent, 0.20)
                } else {
                    theme.pill_bg
                })
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(badge.to_string()),
        );
    }

    btn.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::PluginId;

    fn sample_tab(id: &str, priority: i32) -> SettingsTabDescriptor {
        SettingsTabDescriptor {
            id: id.to_string(),
            owner: PluginId::from("pawsh.test"),
            label: id.to_string(),
            icon_path: None,
            priority,
        }
    }

    #[test]
    fn modal_geometry_adapts_cleanly_from_min_window_to_desktop() {
        let (w_min, h_min, nav_min) = compute_settings_modal_geometry(720.0, 480.0);
        assert_eq!(w_min, 656.0);
        assert_eq!(h_min, 408.0);
        assert_eq!(nav_min, SETTINGS_NAV_COMPACT_WIDTH);

        let (w_desk, h_desk, nav_desk) = compute_settings_modal_geometry(1280.0, 820.0);
        assert_eq!(w_desk, SETTINGS_MODAL_MAX_WIDTH);
        assert_eq!(h_desk, SETTINGS_MODAL_MAX_HEIGHT);
        assert_eq!(nav_desk, SETTINGS_NAV_WIDTH);

        // Zero viewport falls back cleanly to defaults.
        let (w_def, h_def, nav_def) = compute_settings_modal_geometry(0.0, 0.0);
        assert_eq!(w_def, SETTINGS_PANEL_WIDTH);
        assert_eq!(h_def, SETTINGS_MODAL_DEFAULT_HEIGHT);
        assert_eq!(nav_def, SETTINGS_NAV_WIDTH);
    }

    #[test]
    fn plugin_tabs_classify_into_expected_nav_groups() {
        assert_eq!(
            classify_settings_tab_group(&sample_tab("themes", 10)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("acrylic", 30)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("intellisense", 45)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("env_isolation", 45)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("third_party_tool", 80)),
            SettingsNavGroup::Extensions
        );
    }
}
