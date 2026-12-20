//! Core right-docked `420px` Preferences slide-over drawer hosting built-in
//! `Terminal` and `Plugins` tabs plus any dynamic tabs contributed by active plugins.

pub mod plugins_tab;
pub mod terminal_tab;

use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::{HostAction, PluginState};
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, IconName, render_icon, render_icon_path};
use pawsh_ui::widgets::{overlay_shadow, quiet_icon_button};
use pawsh_ui::{HostActionSink, UiExtensionRegistry, WorkspaceRenderView};
pub use terminal_tab::{CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState};

/// Width of Core's right-docked Preferences slide-over drawer (logical pixels).
pub const SETTINGS_PANEL_WIDTH: f32 = 420.0;

/// Canonical slug for Core's built-in `Terminal` preferences tab.
pub const TAB_TERMINAL: &str = "terminal";
/// Canonical slug for Core's built-in `Plugins` manager tab.
pub const TAB_PLUGINS: &str = "plugins";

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

/// Renders the right-docked `420px` Preferences drawer.
pub fn render_core_settings_drawer(
    active_tab: &str,
    terminal_ui: &CoreTerminalUiState,
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
    on_terminal_action: &CoreTerminalCallback,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let effective_tab = resolve_active_settings_tab(active_tab, ui_extensions);

    let active_plugins = view
        .plugin_descriptors
        .iter()
        .filter(|d| d.state == PluginState::Active)
        .count();
    let subtitle = if active_plugins == 0 {
        format!("{} · Core Mode", theme.palette.name)
    } else if active_plugins == 1 {
        format!("{} · 1 plugin active", theme.palette.name)
    } else {
        format!("{} · {active_plugins} plugins active", theme.palette.name)
    };

    let close_sink = sink.clone();
    let header = div()
        .w_full()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(10.0))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child("Preferences"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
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

    // Segmented tab navigation: active plugin tabs (priority sorted) + Core [Terminal | Plugins].
    let mut tab_track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.0));

    for ptab in ui_extensions.settings_tabs() {
        let is_selected = effective_tab == ptab.id;
        tab_track = tab_track.child(render_tab_button(
            &ptab.id,
            &ptab.label,
            ptab.icon_path.as_deref(),
            None,
            is_selected,
            theme,
            sink,
        ));
    }

    tab_track = tab_track
        .child(render_tab_button(
            TAB_TERMINAL,
            "Terminal",
            None,
            Some(IconName::Type),
            effective_tab == TAB_TERMINAL,
            theme,
            sink,
        ))
        .child(render_tab_button(
            TAB_PLUGINS,
            "Plugins",
            None,
            Some(IconName::Sliders),
            effective_tab == TAB_PLUGINS,
            theme,
            sink,
        ));

    let tab_bar = div()
        .w_full()
        .px(px(16.0))
        .pb(px(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .child(tab_track);

    let tab_body = match effective_tab {
        TAB_TERMINAL => terminal_tab::render_terminal_tab(
            terminal_ui,
            view.terminal_settings,
            theme,
            on_terminal_action,
        ),
        TAB_PLUGINS => plugins_tab::render_plugins_tab(view.plugin_descriptors, theme, sink),
        other => ui_extensions
            .render_settings_tab(other, view, sink)
            .unwrap_or_else(|| {
                terminal_tab::render_terminal_tab(
                    terminal_ui,
                    view.terminal_settings,
                    theme,
                    on_terminal_action,
                )
            }),
    };

    let body_wrapped = view.motion.wrap_fade_in(
        format!("settings-body-{effective_tab}"),
        view.motion.fast_duration,
        view.reduce_motion,
        div().w_full().child(tab_body),
    );

    let scroll_body = div()
        .id("settings-panel-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(px(16.0))
        .py(px(14.0))
        .child(body_wrapped);

    div()
        .id("pawsh-settings-panel")
        .w(px(SETTINGS_PANEL_WIDTH))
        .h_full()
        .bg(theme.popover_bg)
        .border_l_1()
        .border_color(theme.divider_hairline)
        .shadow(overlay_shadow(theme))
        .flex()
        .flex_col()
        .text_color(theme.text)
        .child(header)
        .child(tab_bar)
        .child(scroll_body)
        .into_any_element()
}

fn render_tab_button(
    tab_id: &str,
    label: &str,
    icon_path: Option<&str>,
    builtin_icon: Option<IconName>,
    active: bool,
    theme: &pawsh_ui::ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let fg = if active {
        theme.text
    } else {
        theme.text_muted
    };
    let icon_fg = if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let hover_bg = theme.control_hover_bg;
    let target_tab = tab_id.to_string();
    let click_sink = sink.clone();

    let mut btn = div()
        .id(format!("settings-tab-{tab_id}"))
        .flex_1()
        .min_w(px(70.0))
        .h(px(26.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .bg(if active {
            theme.control_active_bg
        } else {
            pawsh_ui::rgb_to_hsla(theme.palette.colors.surface, 0.0)
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| if active { s } else { s.bg(hover_bg) })
        .on_click(move |_, window, cx| {
            click_sink(HostAction::OpenSettingsTab(target_tab.clone()), window, cx);
        });

    if let Some(path) = icon_path {
        btn = btn.child(render_icon_path(path.to_string(), ICON_SM, icon_fg));
    } else if let Some(ic) = builtin_icon {
        btn = btn.child(render_icon(ic, ICON_SM, icon_fg));
    }

    btn.child(label.to_string()).into_any_element()
}
