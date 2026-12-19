//! Unified 38px native frameless titlebar and seamless frosted glass tab strip.
//!
//! - Uses GPUI 0.3's verified drag/move contract: every non-interactive titlebar region
//!   combines `.window_control_area(WindowControlArea::Drag)` with
//!   `window_effects::handle_titlebar_drag_mouse_down`, while interactive tabs and buttons
//!   call `cx.stop_propagation()` on left mouse-down so dragging never hijacks clicks.
//! - Uses embedded Lucide-style vector SVGs (`crate::icons`) throughout (`16px` toolbar icons,
//!   `15px` tab icons, `14px` close icons) with quiet native hover fills and zero loud borders.

#[cfg(target_os = "macos")]
use crate::chrome::MACOS_TRAFFIC_LIGHT_SPACER;
#[cfg(not(target_os = "macos"))]
use crate::chrome::NON_MACOS_BRAND_SPACER;
use crate::chrome::{
    ChromeAction, ChromeActionHandler, GlassTokens, TITLEBAR_HEIGHT, resolve_color_tag,
    status_dot_color,
};
use crate::icons::{ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use crate::motion::animate_tab_enter;
use crate::state::{ActiveModal, PawshState};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use crate::window_effects::handle_titlebar_drag_mouse_down;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, WindowControlArea, div, px, rgba,
};
use pawsh_core::{ConnectionState, ConnectionTarget, SplitDirection, TabId};

/// View-model describing a single tab rendered in the titlebar glass tab strip.
#[derive(Clone, Debug)]
pub struct TabBarItem {
    pub id: TabId,
    pub title: String,
    pub is_ssh: bool,
    pub connection_state: ConnectionState,
    pub pane_count: usize,
    pub is_active: bool,
    pub color_tag: Option<String>,
}

/// Complete properties required to render [`render_workspace_titlebar`].
#[derive(Clone, Debug)]
pub struct TitlebarProps {
    pub tabs: Vec<TabBarItem>,
    pub sidebar_open: bool,
    pub settings_open: bool,
    pub window_focused: bool,
    /// Preserved for caller compatibility; toolbar now uses compact uniform icon buttons.
    pub compact_mode: bool,
    pub is_maximized: bool,
}

impl TitlebarProps {
    /// Derives titlebar view state directly from [`PawshState`].
    pub fn from_state(state: &PawshState) -> Self {
        let tabs = state
            .tabs
            .iter()
            .map(|tab| {
                let focused_session = tab
                    .layout
                    .session_for_pane(tab.focused_pane)
                    .and_then(|sid| state.sessions.get(&sid));
                let (is_ssh, connection_state, color_tag) = match focused_session {
                    Some(sess) => {
                        let color_tag = match &sess.target {
                            ConnectionTarget::Ssh(p) => p.color_tag.clone(),
                            ConnectionTarget::LocalShell(_) => None,
                        };
                        (
                            sess.target.is_ssh(),
                            sess.connection_state.clone(),
                            color_tag,
                        )
                    }
                    None => (
                        false,
                        ConnectionState::Disconnected { reason: None },
                        None,
                    ),
                };
                let title = focused_session
                    .map(|s| {
                        if !s.title.is_empty() {
                            s.title.clone()
                        } else {
                            tab.title.clone()
                        }
                    })
                    .unwrap_or_else(|| tab.title.clone());

                TabBarItem {
                    id: tab.id,
                    title,
                    is_ssh,
                    connection_state,
                    pane_count: tab.layout.pane_count(),
                    is_active: tab.id == state.active_tab,
                    color_tag,
                }
            })
            .collect();

        Self {
            tabs,
            sidebar_open: state.sidebar_open,
            settings_open: matches!(state.active_modal, ActiveModal::Settings),
            window_focused: true,
            compact_mode: false,
            is_maximized: false,
        }
    }
}

/// Renders the unified 38px native frameless titlebar with seamless glass tab pills,
/// full cross-platform window drag/double-click regions, and quiet uniform SVG toolbar controls.
pub fn render_workspace_titlebar(
    props: &TitlebarProps,
    theme: &ResolvedTheme,
    on_action: &ChromeActionHandler,
) -> impl IntoElement {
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

    // 1. Platform-specific left spacer (macOS 78px traffic lights vs Win/Linux 36px brand mark)
    bar = bar.child(render_left_platform_inset(theme));

    // 2. Quiet Sidebar toggle button + subtle 1px hairline divider
    let sidebar_action = on_action.clone();
    let sidebar_bg = if props.sidebar_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let sidebar_fg = if props.sidebar_open {
        theme.text
    } else {
        glass.tab_inactive_text
    };
    let hover_bg = glass.control_hover_bg;

    bar = bar
        .child(
            div()
                .id("titlebar-toggle-sidebar")
                .w(px(28.0))
                .h(px(26.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(sidebar_bg)
                .hover(move |s| s.bg(hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_ev, window, cx| {
                    sidebar_action(ChromeAction::ToggleSidebar, window, cx);
                })
                .child(render_icon(IconName::Sidebar, ICON_TOOLBAR, sidebar_fg)),
        )
        .child(
            div()
                .w(px(1.0))
                .h(px(14.0))
                .mx(px(6.0))
                .flex_shrink_0()
                .bg(glass.divider),
        );

    // 3. Seamless Glass Tab Strip + New Tab `+` button
    let mut tab_strip = div()
        .id("pawsh-tab-strip")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.0))
        .h_full()
        .py(px(5.0))
        .overflow_x_scroll();

    for tab in &props.tabs {
        tab_strip = tab_strip.child(render_tab_pill(
            tab,
            props.window_focused,
            theme,
            &glass,
            on_action,
        ));
    }

    // Quiet `+` New Tab icon button
    let new_tab_action = on_action.clone();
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
                new_tab_action(ChromeAction::NewLocalTab, window, cx);
            })
            .child(render_icon(
                IconName::Plus,
                ICON_TOOLBAR,
                glass.tab_inactive_text,
            )),
    );

    bar = bar.child(tab_strip);

    // 4. Flexible Window Drag Spacer (`min-width: 32px`, drag + double-click zoom/maximize)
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

    // 5. Clean Right Utility Toolbar (uniform 16px SVG icon buttons, zero loud borders)
    bar = bar.child(render_right_toolbar(props, theme, &glass, on_action));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    bar = bar.child(render_right_platform_controls(
        props, theme, &glass, on_action,
    ));

    bar
}

fn render_left_platform_inset(theme: &ResolvedTheme) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = theme;
        div()
            .id("titlebar-macos-spacer")
            .w(px(MACOS_TRAFFIC_LIGHT_SPACER))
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
            .w(px(NON_MACOS_BRAND_SPACER))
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
            .child(render_icon(IconName::Terminal, ICON_TOOLBAR, theme.accent))
            .into_any_element()
    }
}

fn render_tab_pill(
    tab: &TabBarItem,
    window_focused: bool,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
) -> AnyElement {
    let tab_id = tab.id;
    let group_name = SharedString::from(format!("tab-group-{tab_id}"));
    let el_id = SharedString::from(format!("tab-pill-{tab_id}"));
    let enter_id = SharedString::from(format!("tab-enter-{tab_id}"));
    let close_id = SharedString::from(format!("tab-close-{tab_id}"));

    let dot_color = status_dot_color(&tab.connection_state, theme);
    let icon_color = if tab.is_ssh {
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
    let label_color = if !window_focused {
        glass.tab_inactive_text
    } else if tab.is_active {
        theme.text
    } else {
        glass.tab_inactive_text
    };

    let inactive_hover_bg = glass.control_hover_bg;
    let hover_text = theme.text;
    let close_hover_bg = glass.control_active_bg;

    let select_action = on_action.clone();
    let mid_close_action = on_action.clone();
    let close_action = on_action.clone();

    let mut pill = div()
        .id(el_id)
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
            select_action(ChromeAction::SelectTab(tab_id), window, cx);
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_action(ChromeAction::CloseTab(tab_id), window, cx);
        });

    if tab.is_active {
        pill = pill.shadow(glass.tab_shadow());
    } else {
        pill = pill.hover(move |s| s.bg(inactive_hover_bg).text_color(hover_text));
    }

    // Subtle specular top highlight on active tab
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

    // Crisp 15px vector SVG protocol icon (`Terminal` vs `Server`)
    pill = pill.child(render_icon(
        if tab.is_ssh {
            IconName::Server
        } else {
            IconName::Terminal
        },
        ICON_INLINE,
        icon_color,
    ));

    // Compact 5.5px live status dot (shown for SSH or non-connected local states)
    if tab.is_ssh || !matches!(tab.connection_state, ConnectionState::Connected) {
        pill = pill.child(
            div()
                .w(px(5.5))
                .h(px(5.5))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot_color),
        );
    }

    // Tab title with single-line ellipsis truncation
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

    // Quiet split count indicator (>1 pane)
    if tab.pane_count > 1 {
        pill = pill.child(
            div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.pill_bg)
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(format!("{}", tab.pane_count)),
        );
    }

    // Clean 14px SVG Close micro-button
    let mut close_btn = div()
        .id(close_id)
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
            close_action(ChromeAction::CloseTab(tab_id), window, cx);
        })
        .child(render_icon(IconName::Close, ICON_SM, theme.text_muted));

    if !tab.is_active {
        close_btn = close_btn
            .opacity(0.0)
            .group_hover(group_name, |s| s.opacity(1.0));
    }

    pill = pill.child(close_btn);

    // Refined 1.5px bottom accent indicator on active tab
    if tab.is_active {
        let accent_bar_color = if window_focused {
            theme.accent
        } else {
            rgb_to_hsla(theme.theme.colors.accent, 0.40)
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

    animate_tab_enter(enter_id, pill).into_any_element()
}

fn render_right_toolbar(
    props: &TitlebarProps,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
) -> AnyElement {
    let hover_bg = glass.control_hover_bg;
    let icon_fg = glass.tab_inactive_text;

    let qc_action = on_action.clone();
    let split_right_action = on_action.clone();
    let split_down_action = on_action.clone();
    let settings_action = on_action.clone();

    let settings_bg = if props.settings_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let settings_fg = if props.settings_open {
        theme.accent
    } else {
        icon_fg
    };

    #[cfg(target_os = "macos")]
    let trailing_pad = px(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = px(6.0);

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(trailing_pad)
        .flex_shrink_0()
        .child(toolbar_svg_button(
            "titlebar-quick-connect",
            IconName::Search,
            icon_fg,
            rgba(0x00000000).into(),
            hover_bg,
            move |window, cx| {
                qc_action(ChromeAction::OpenQuickConnect, window, cx);
            },
        ))
        .child(toolbar_svg_button(
            "titlebar-split-right",
            IconName::SplitHorizontal,
            icon_fg,
            rgba(0x00000000).into(),
            hover_bg,
            move |window, cx| {
                split_right_action(
                    ChromeAction::SplitActive(SplitDirection::Horizontal),
                    window,
                    cx,
                );
            },
        ))
        .child(toolbar_svg_button(
            "titlebar-split-down",
            IconName::SplitVertical,
            icon_fg,
            rgba(0x00000000).into(),
            hover_bg,
            move |window, cx| {
                split_down_action(
                    ChromeAction::SplitActive(SplitDirection::Vertical),
                    window,
                    cx,
                );
            },
        ))
        .child(toolbar_svg_button(
            "titlebar-settings",
            IconName::Settings,
            settings_fg,
            settings_bg,
            hover_bg,
            move |window, cx| {
                settings_action(ChromeAction::ToggleSettings, window, cx);
            },
        ))
        .into_any_element()
}

fn toolbar_svg_button(
    id: &'static str,
    icon: IconName,
    fg: gpui::Hsla,
    bg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .w(px(28.0))
        .h(px(26.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(bg)
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| on_click(window, cx))
        .child(render_icon(icon, ICON_TOOLBAR, fg))
        .into_any_element()
}

fn render_right_platform_controls(
    props: &TitlebarProps,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = (props, theme, glass, on_action);
        div().into_any_element()
    }

    #[cfg(target_os = "windows")]
    {
        let _ = props;
        let min_action = on_action.clone();
        let max_action = on_action.clone();
        let close_action = on_action.clone();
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
                        min_action(ChromeAction::WindowMinimize, window, cx);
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
                        max_action(ChromeAction::WindowMaximize, window, cx);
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
                        close_action(ChromeAction::WindowClose, window, cx);
                    })
                    .child(render_icon(IconName::Close, ICON_SM, icon_fg)),
            )
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = props;
        let min_action = on_action.clone();
        let max_action = on_action.clone();
        let close_action = on_action.clone();
        let hover_bg = glass.control_hover_bg;
        let close_hover_bg = rgb_to_hsla(theme.theme.colors.danger, 0.88);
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
                        min_action(ChromeAction::WindowMinimize, window, cx);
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
                        max_action(ChromeAction::WindowMaximize, window, cx);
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
                        close_action(ChromeAction::WindowClose, window, cx);
                    })
                    .child(render_icon(IconName::Close, ICON_SM, icon_fg)),
            )
            .into_any_element()
    }
}
