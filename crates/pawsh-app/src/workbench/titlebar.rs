//! Minimal 38px Core frameless titlebar with plugin anchor slots (`TitlebarSlot::Left` /
//! `TitlebarSlot::Right`), zero-alloc tuple `ElementId` tab pills, and preserved
//! cross-platform window controls and brand emblem (`IconName::Pawsh`).

use gpui::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, WindowControlArea, div, px, rgba,
};
use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID};
use pawsh_plugin_api::{HostAction, TitlebarSlot};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon, render_icon_path};
use pawsh_ui::theme_runtime::{
    GlassTokens, ResolvedTheme, resolve_color_tag, rgb_to_hsla, status_dot_color,
};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{TITLEBAR_HEIGHT, handle_titlebar_drag_mouse_down};
use pawsh_ui::{HostActionSink, TabSummary, UiExtensionRegistry, WorkspaceRenderView};

/// Renders Core's minimal 38px titlebar.
///
/// When all plugins are disabled, ONLY platform insets, the Core tab strip, `+` New Local
/// Tab, drag spacer, Core `⚙` Preferences button, and native platform window controls appear.
pub fn render_core_titlebar(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);

    let mut bar = div()
        .id("pawsh-titlebar")
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .bg(glass.titlebar_bg)
        .border_b_1()
        .border_color(glass.divider)
        .relative()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        });

    // 1. Platform-specific left inset (macOS 78px traffic lights vs Win/Linux 36px Pawsh brand mark)
    bar = bar.child(render_left_platform_inset(theme));

    // 2. Left plugin slot (e.g. Sidebar toggle from `pawsh.ssh`) — omitted completely when empty!
    let left_items = ui_extensions.render_titlebar_slot(TitlebarSlot::Left, view, sink);
    if !left_items.is_empty() {
        let mut left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0();
        for item in left_items {
            left_group = left_group.child(item);
        }
        bar = bar.child(left_group).child(
            div()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(6.0))
                .flex_shrink_0()
                .bg(glass.divider),
        );
    }

    // 3. Core Tab Strip + New Local Tab `+` button
    let mut tab_strip = div()
        .id("pawsh-tab-strip")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .h_full()
        .py(px(5.0))
        .overflow_x_scroll();

    for tab in view.tabs {
        tab_strip = tab_strip.child(render_tab_pill(tab, view, &glass, ui_extensions, sink));
    }

    let new_tab_sink = sink.clone();
    let plus_hover_bg = glass.control_hover_bg;
    tab_strip = tab_strip.child(
        div()
            .id("titlebar-new-tab")
            .w(px(28.0))
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(move |s| s.bg(plus_hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_ev, window, cx| {
                new_tab_sink(HostAction::OpenLocalTab, window, cx);
            })
            .child(render_icon(
                IconName::Plus,
                ICON_TOOLBAR,
                glass.tab_inactive_text,
            )),
    );

    bar = bar.child(tab_strip);

    // 4. Flexible Window Drag Spacer (`min-width: 32px`)
    bar = bar.child(
        div()
            .id("titlebar-drag-spacer")
            .flex_1()
            .min_w(px(32.0))
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                cx.stop_propagation();
                handle_titlebar_drag_mouse_down(ev, window);
            }),
    );

    // 5. Right utility toolbar: active plugin right controls + Core Preferences button
    let right_items = ui_extensions.render_titlebar_slot(TitlebarSlot::Right, view, sink);
    bar = bar.child(render_right_toolbar(right_items, view, &glass, sink));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    bar = bar.child(render_right_platform_controls(theme, &glass, sink));

    bar.into_any_element()
}

fn render_left_platform_inset(theme: &ResolvedTheme) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = theme;
        div()
            .id("titlebar-macos-spacer")
            .w(px(MACOS_TRAFFIC_LIGHT_INSET))
            .h_full()
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                cx.stop_propagation();
                handle_titlebar_drag_mouse_down(ev, window);
            })
            .into_any_element()
    }

    #[cfg(not(target_os = "macos"))]
    {
        div()
            .id("titlebar-brand-spacer")
            .w(px(NON_MACOS_LEFT_BRAND_INSET))
            .h_full()
            .flex_shrink_0()
            .pl(px(10.0))
            .pr(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |ev, window, cx| {
                cx.stop_propagation();
                handle_titlebar_drag_mouse_down(ev, window);
            })
            .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent))
            .into_any_element()
    }
}

fn render_tab_pill(
    tab: &TabSummary,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;

    let group_name = SharedString::from(format!("tab-grp-{tab_num}"));
    let dot_color = status_dot_color(&tab.connection_state, theme);
    let icon_color = if is_remote {
        resolve_color_tag(tab.color_tag.as_deref(), theme).unwrap_or(theme.accent)
    } else if tab.is_active {
        theme.text_muted
    } else {
        glass.tab_inactive_text
    };

    let bg = if tab.is_active {
        glass.tab_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let border = if tab.is_active {
        glass.subtle_border
    } else {
        rgba(0x00000000).into()
    };
    let label_color = if !view.window_focused {
        glass.tab_inactive_text
    } else if tab.is_active {
        theme.text
    } else {
        glass.tab_inactive_text
    };

    let inactive_hover_bg = glass.control_hover_bg;
    let hover_text = theme.text;
    let close_hover_bg = glass.control_active_bg;

    let select_sink = sink.clone();
    let mid_close_sink = sink.clone();
    let close_sink = sink.clone();

    let mut pill = div()
        .id(ElementId::from(("tab-pill", tab_num)))
        .group(group_name.clone())
        .relative()
        .h(px(28.0))
        .min_w(px(116.0))
        .max_w(px(210.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            select_sink(HostAction::SelectTab(tab_id), window, cx);
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
        });

    if tab.is_active {
        pill = pill.shadow(glass.tab_shadow());
    } else {
        pill = pill.hover(move |s| s.bg(inactive_hover_bg).text_color(hover_text));
    }

    if tab.is_active {
        pill = pill.child(
            div()
                .absolute()
                .top_0()
                .left(px(8.0))
                .right(px(8.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        );
    }

    // Leading protocol icon (plugin-provided path or Core terminal icon)
    let leading_icon = match &tab.icon_path {
        Some(path) => render_icon_path(path.clone(), ICON_INLINE, icon_color),
        None => render_icon(IconName::Terminal, ICON_INLINE, icon_color),
    };
    pill = pill.child(leading_icon);

    // Compact live status dot (shown for remote transports or non-connected local states)
    if is_remote || !matches!(tab.connection_state, ConnectionState::Connected) {
        pill = pill.child(
            div()
                .w(px(5.5))
                .h(px(5.5))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        );
    }

    // Tab title
    pill = pill.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(px(12.0))
            .font_weight(if tab.is_active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(label_color)
            .truncate()
            .child(tab.title.clone()),
    );

    // Optional plugin tab badges (e.g. split pane count from `pawsh.split_panes`)
    for badge in ui_extensions.render_tab_badges(tab, view) {
        pill = pill.child(badge);
    }

    // Close tab micro-button
    let mut close_btn = div()
        .id(ElementId::from(("tab-close", tab_num)))
        .w(px(18.0))
        .h(px(18.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(close_hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            close_sink(HostAction::CloseTab(tab_id), window, cx);
        })
        .child(render_icon(IconName::Close, ICON_SM, theme.text_muted));

    if !tab.is_active {
        close_btn = close_btn
            .opacity(0.0)
            .group_hover(group_name, |s| s.opacity(1.0));
    }

    pill = pill.child(close_btn);

    if tab.is_active {
        let accent_bar_color = if view.window_focused {
            theme.accent
        } else {
            rgb_to_hsla(theme.palette.colors.accent, 0.40)
        };
        pill = pill.child(
            div()
                .absolute()
                .bottom_0()
                .left(px(10.0))
                .right(px(10.0))
                .h(px(1.5))
                .rounded_full()
                .bg(accent_bar_color),
        );
    }

    view.motion.wrap_fade_in(
        ElementId::from(("tab-enter", tab_num)),
        view.motion.fast_duration,
        view.reduce_motion,
        pill,
    )
}

fn render_right_toolbar(
    plugin_items: Vec<AnyElement>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let hover_bg = glass.control_hover_bg;
    let icon_fg = glass.tab_inactive_text;

    let settings_bg = if view.settings_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let settings_fg = if view.settings_open {
        theme.accent
    } else {
        icon_fg
    };
    let settings_sink = sink.clone();

    #[cfg(target_os = "macos")]
    let trailing_pad = px(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = px(6.0);

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(trailing_pad)
        .flex_shrink_0();

    for item in plugin_items {
        row = row.child(item);
    }

    // Core Preferences button — ALWAYS visible even in pure Core-only mode.
    row.child(
        div()
            .id("titlebar-settings")
            .w(px(28.0))
            .h(px(26.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(settings_bg)
            .hover(move |s| s.bg(hover_bg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_ev, window, cx| {
                settings_sink(HostAction::ToggleSettings, window, cx);
            })
            .child(render_icon(IconName::Settings, ICON_TOOLBAR, settings_fg)),
    )
    .into_any_element()
}

fn render_right_platform_controls(
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = (theme, glass, sink);
        div().into_any_element()
    }

    #[cfg(target_os = "windows")]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg: gpui::Hsla = rgba(0xE81123FF).into();
        let icon_fg = theme.text_muted;

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(4.0))
                    .bg(glass.divider),
            )
            .child(
                div()
                    .id("win-ctrl-min")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Min)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        min_sink(HostAction::WindowMinimize, window, cx);
                    })
                    .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("win-ctrl-max")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Max)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        max_sink(HostAction::WindowMaximize, window, cx);
                    })
                    .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("win-ctrl-close")
                    .w(px(46.0))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Close)
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        close_sink(HostAction::WindowClose, window, cx);
                    })
                    .child(render_icon(IconName::Close, ICON_SM, icon_fg)),
            )
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let icon_fg = theme.text_muted;

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pr(px(8.0))
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(4.0))
                    .bg(glass.divider),
            )
            .child(
                div()
                    .id("linux-ctrl-min")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Min)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        min_sink(HostAction::WindowMinimize, window, cx);
                    })
                    .child(render_icon(IconName::Minimize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("linux-ctrl-max")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Max)
                    .hover(move |s| s.bg(hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        max_sink(HostAction::WindowMaximize, window, cx);
                    })
                    .child(render_icon(IconName::Maximize, ICON_SM, icon_fg)),
            )
            .child(
                div()
                    .id("linux-ctrl-close")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Close)
                    .hover(move |s| s.bg(close_hover_bg))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_ev, window, cx| {
                        close_sink(HostAction::WindowClose, window, cx);
                    })
                    .child(render_icon(IconName::Close, ICON_SM, icon_fg)),
            )
            .into_any_element()
    }
}
