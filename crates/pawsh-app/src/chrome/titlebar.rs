//! Unified 38px custom frameless titlebar and frosted glass tab bar.
//!
//! Enforces exact cross-platform chrome geometry (`docs/design-spec.md` §1.4 &
//! `docs/architecture.md` §5):
//! - **macOS:** `78px` left spacer for native traffic lights (`WindowControlArea::Drag`),
//!   no right window buttons.
//! - **Windows:** `36px` left brand badge + `138px` right Fluent Min/Max/Close controls.
//! - **Linux:** `36px` left brand badge + `100px` right CSD window controls.

use crate::chrome::{
    ChromeAction, ChromeActionHandler, GlassTokens, TITLEBAR_HEIGHT, resolve_color_tag,
    status_dot_color,
};
#[cfg(target_os = "macos")]
use crate::chrome::MACOS_TRAFFIC_LIGHT_SPACER;
#[cfg(not(target_os = "macos"))]
use crate::chrome::NON_MACOS_BRAND_SPACER;
use crate::state::{ActiveModal, PawshState};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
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
    /// When `true` (e.g. viewport width < 960px), the Quick Connect pill collapses to an icon button.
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

/// Renders the full 38px unified custom frameless titlebar with glass tab pills,
/// drag regions, and right-aligned utility toolbar.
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
        .bg(glass.z2_chrome)
        .border_b_1()
        .border_color(glass.hairline)
        .relative();

    // 1. Platform-specific left spacer (macOS traffic lights vs Win/Linux brand mark)
    bar = bar.child(render_left_platform_inset(theme, &glass));

    // 2. Sidebar toggle button + vertical hairline divider
    let sidebar_action = on_action.clone();
    let sidebar_btn_bg = if props.sidebar_open {
        glass.z3_elevated
    } else {
        rgba(0x00000000).into()
    };
    let sidebar_btn_fg = if props.sidebar_open {
        theme.accent
    } else {
        theme.text_muted
    };
    let sidebar_hover_bg = glass.z3_hover;
    let sidebar_text_hover = theme.text;

    bar = bar
        .child(
            div()
                .id("titlebar-toggle-sidebar")
                .w(px(26.0))
                .h(px(26.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(sidebar_btn_bg)
                .border_1()
                .border_color(if props.sidebar_open {
                    glass.elevated_border
                } else {
                    rgba(0x00000000).into()
                })
                .text_xs()
                .text_color(sidebar_btn_fg)
                .hover(move |s| s.bg(sidebar_hover_bg).text_color(sidebar_text_hover))
                .on_click(move |_ev, window, cx| {
                    sidebar_action(ChromeAction::ToggleSidebar, window, cx);
                })
                .child("◧"),
        )
        .child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .mx(px(6.0))
                .flex_shrink_0()
                .bg(glass.hairline),
        );

    // 3. Glass Tab Strip + New Tab `+` button
    let mut tab_strip = div()
        .id("pawsh-tab-strip")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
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

    // New Local Tab `+` button immediately after tabs
    let new_tab_action = on_action.clone();
    let plus_hover_bg = glass.z3_hover;
    let plus_hover_fg = theme.text;
    tab_strip = tab_strip.child(
        div()
            .id("titlebar-new-tab")
            .w(px(26.0))
            .h(px(26.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_muted)
            .hover(move |s| s.bg(plus_hover_bg).text_color(plus_hover_fg))
            .on_click(move |_ev, window, cx| {
                new_tab_action(ChromeAction::NewLocalTab, window, cx);
            })
            .child("+"),
    );

    bar = bar.child(tab_strip);

    // 4. Flexible Window Drag Spacer (`min-width: 32px`, double-click maximizes/zooms)
    let drag_max_action = on_action.clone();
    bar = bar.child(
        div()
            .id("titlebar-drag-spacer")
            .flex_1()
            .min_w(px(32.0))
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                if ev.click_count >= 2 {
                    drag_max_action(ChromeAction::WindowMaximize, window, cx);
                }
            }),
    );

    // 5. Right Utility Toolbar (Quick Connect, Split Right, Split Down, Settings)
    bar = bar.child(render_right_toolbar(props, theme, &glass, on_action));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    bar = bar.child(render_right_platform_controls(props, theme, &glass, on_action));

    bar
}

fn render_left_platform_inset(theme: &ResolvedTheme, glass: &GlassTokens) -> AnyElement {
    #[cfg(target_os = "macos")]
    {
        let _ = (theme, glass);
        div()
            .w(px(MACOS_TRAFFIC_LIGHT_SPACER))
            .h_full()
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .into_any_element()
    }

    #[cfg(not(target_os = "macos"))]
    {
        div()
            .w(px(NON_MACOS_BRAND_SPACER))
            .h_full()
            .flex_shrink_0()
            .pl(px(10.0))
            .pr(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(5.0))
                    .bg(glass.accent_tint)
                    .border_1()
                    .border_color(glass.accent_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.accent)
                    .child(">_"),
            )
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
    let group_name = SharedString::from(format!("tab-group-{}", tab_id));
    let el_id = SharedString::from(format!("tab-pill-{}", tab_id));
    let close_id = SharedString::from(format!("tab-close-{}", tab_id));

    let dot_color = status_dot_color(&tab.connection_state, theme);
    let badge_color = if tab.is_ssh {
        resolve_color_tag(tab.color_tag.as_deref(), theme).unwrap_or(theme.accent)
    } else if tab.is_active {
        theme.text_muted
    } else {
        rgb_to_hsla(theme.theme.colors.text_muted, 0.72)
    };

    let bg = if tab.is_active {
        glass.z3_elevated
    } else {
        rgba(0x00000000).into()
    };
    let border = if tab.is_active {
        glass.elevated_border
    } else {
        rgba(0x00000000).into()
    };
    let label_color = if !window_focused {
        theme.text_muted
    } else if tab.is_active {
        theme.text
    } else {
        theme.text_muted
    };

    let inactive_hover_bg = glass.z3_hover;
    let hover_text = theme.text;
    let close_hover_bg = glass.danger_tint;
    let close_hover_fg = theme.danger;

    let select_action = on_action.clone();
    let mid_close_action = on_action.clone();
    let close_action = on_action.clone();

    let mut pill = div()
        .id(el_id)
        .group(group_name.clone())
        .relative()
        .h(px(28.0))
        .min_w(px(112.0))
        .max_w(px(210.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .cursor_pointer()
        .bg(bg)
        .border_1()
        .border_color(border)
        .on_click(move |_ev, window, cx| {
            select_action(ChromeAction::SelectTab(tab_id), window, cx);
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_action(ChromeAction::CloseTab(tab_id), window, cx);
        });

    if tab.is_active {
        pill = pill.shadow(glass.z3_shadow());
    } else {
        pill = pill.hover(move |s| s.bg(inactive_hover_bg).text_color(hover_text));
    }

    // Subtle specular top edge sheen on active tab
    if tab.is_active {
        pill = pill.child(
            div()
                .absolute()
                .top_0()
                .left(px(6.0))
                .right(px(6.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        );
    }

    // Protocol badge (`>_` local vs `◈` SSH)
    pill = pill.child(
        div()
            .flex_shrink_0()
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(badge_color)
            .child(if tab.is_ssh { "◈" } else { ">_" }),
    );

    // Live 6px status indicator dot
    pill = pill.child(
        div()
            .w(px(6.0))
            .h(px(6.0))
            .flex_shrink_0()
            .rounded_full()
            .bg(dot_color),
    );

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

    // Optional split pane count pill (>1 pane)
    if tab.pane_count > 1 {
        pill = pill.child(
            div()
                .flex_shrink_0()
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(glass.z2_chrome)
                .border_1()
                .border_color(glass.hairline)
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(format!("{}", tab.pane_count)),
        );
    }

    // Close `×` micro-button (always crisp on active tab, fades in on group hover for inactive tabs)
    let mut close_btn = div()
        .id(close_id)
        .w(px(16.0))
        .h(px(16.0))
        .flex_shrink_0()
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .hover(move |s| s.bg(close_hover_bg).text_color(close_hover_fg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            close_action(ChromeAction::CloseTab(tab_id), window, cx);
        })
        .child("×");

    if !tab.is_active {
        close_btn = close_btn
            .opacity(0.0)
            .group_hover(group_name, |s| s.opacity(1.0));
    }

    pill = pill.child(close_btn);

    // Crisp 2px bottom accent indicator bar on active tab
    if tab.is_active {
        let accent_bar_color = if window_focused {
            theme.accent
        } else {
            rgb_to_hsla(theme.theme.colors.accent, 0.45)
        };
        pill = pill.child(
            div()
                .absolute()
                .bottom_0()
                .left(px(8.0))
                .right(px(8.0))
                .h(px(2.0))
                .rounded_full()
                .bg(accent_bar_color),
        );
    }

    pill.into_any_element()
}

fn render_right_toolbar(
    props: &TitlebarProps,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &ChromeActionHandler,
) -> AnyElement {
    let hover_bg = glass.z3_hover;
    let hover_text = theme.text;

    #[cfg(target_os = "macos")]
    let quick_keycap = "⌘K";
    #[cfg(not(target_os = "macos"))]
    let quick_keycap = "^⇧K";

    let qc_action = on_action.clone();
    let quick_connect_btn = if props.compact_mode {
        div()
            .id("titlebar-quick-connect")
            .w(px(26.0))
            .h(px(26.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(glass.z3_elevated)
            .border_1()
            .border_color(glass.elevated_border)
            .text_xs()
            .text_color(theme.accent)
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                qc_action(ChromeAction::OpenQuickConnect, window, cx);
            })
            .child("⚡")
            .into_any_element()
    } else {
        let qc_hover_border = glass.accent_border;
        div()
            .id("titlebar-quick-connect")
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .bg(glass.z3_elevated)
            .border_1()
            .border_color(glass.elevated_border)
            .hover(move |s| s.border_color(qc_hover_border).bg(hover_bg))
            .on_click(move |_ev, window, cx| {
                qc_action(ChromeAction::OpenQuickConnect, window, cx);
            })
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.accent)
                    .child("⚡"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child("Quick Connect"),
            )
            .child(
                div()
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(glass.z2_chrome)
                    .border_1()
                    .border_color(glass.hairline)
                    .text_size(px(10.0))
                    .text_color(theme.text_muted)
                    .child(quick_keycap),
            )
            .into_any_element()
    };

    let split_right_action = on_action.clone();
    let split_down_action = on_action.clone();
    let settings_action = on_action.clone();

    let settings_bg = if props.settings_open {
        glass.z3_elevated
    } else {
        rgba(0x00000000).into()
    };
    let settings_fg = if props.settings_open {
        theme.accent
    } else {
        theme.text_muted
    };
    let settings_border = if props.settings_open {
        glass.accent_border
    } else {
        rgba(0x00000000).into()
    };

    #[cfg(target_os = "macos")]
    let trailing_pad = px(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = px(4.0);

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .pr(trailing_pad)
        .flex_shrink_0()
        .child(quick_connect_btn)
        .child(toolbar_icon_button(
            "titlebar-split-right",
            "◫",
            theme.text_muted,
            hover_bg,
            hover_text,
            move |window, cx| {
                split_right_action(
                    ChromeAction::SplitActive(SplitDirection::Horizontal),
                    window,
                    cx,
                );
            },
        ))
        .child(toolbar_icon_button(
            "titlebar-split-down",
            "⬓",
            theme.text_muted,
            hover_bg,
            hover_text,
            move |window, cx| {
                split_down_action(
                    ChromeAction::SplitActive(SplitDirection::Vertical),
                    window,
                    cx,
                );
            },
        ))
        .child(
            div()
                .id("titlebar-settings")
                .w(px(26.0))
                .h(px(26.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(settings_bg)
                .border_1()
                .border_color(settings_border)
                .text_size(px(13.0))
                .text_color(settings_fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_text))
                .on_click(move |_ev, window, cx| {
                    settings_action(ChromeAction::ToggleSettings, window, cx);
                })
                .child("⚙"),
        )
        .into_any_element()
}

fn toolbar_icon_button(
    id: &'static str,
    glyph: &'static str,
    fg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    hover_fg: gpui::Hsla,
    on_click: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(13.0))
        .text_color(fg)
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_click(move |_ev, window, cx| on_click(window, cx))
        .child(glyph)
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
        let min_action = on_action.clone();
        let max_action = on_action.clone();
        let close_action = on_action.clone();
        let hover_bg = glass.z3_elevated;
        let text_color = theme.text;
        let close_hover_bg: gpui::Hsla = rgba(0xE81123FF).into();
        let white: gpui::Hsla = rgba(0xFFFFFFFF).into();

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .w(px(1.0))
                    .h(px(16.0))
                    .mx(px(4.0))
                    .bg(glass.hairline),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(hover_bg).text_color(text_color))
                    .on_click(move |_ev, window, cx| {
                        min_action(ChromeAction::WindowMinimize, window, cx);
                    })
                    .child("─"),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(hover_bg).text_color(text_color))
                    .on_click(move |_ev, window, cx| {
                        max_action(ChromeAction::WindowMaximize, window, cx);
                    })
                    .child(if props.is_maximized { "❐" } else { "□" }),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(close_hover_bg).text_color(white))
                    .on_click(move |_ev, window, cx| {
                        close_action(ChromeAction::WindowClose, window, cx);
                    })
                    .child("✕"),
            )
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let min_action = on_action.clone();
        let max_action = on_action.clone();
        let close_action = on_action.clone();
        let hover_bg = glass.z3_elevated;
        let text_color = theme.text;
        let close_hover_bg = rgb_to_hsla(theme.theme.colors.danger, 0.90);
        let white: gpui::Hsla = rgba(0xFFFFFFFF).into();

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
                    .h(px(16.0))
                    .mx(px(4.0))
                    .bg(glass.hairline),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(hover_bg).text_color(text_color))
                    .on_click(move |_ev, window, cx| {
                        min_action(ChromeAction::WindowMinimize, window, cx);
                    })
                    .child("─"),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(hover_bg).text_color(text_color))
                    .on_click(move |_ev, window, cx| {
                        max_action(ChromeAction::WindowMaximize, window, cx);
                    })
                    .child(if props.is_maximized { "❐" } else { "□" }),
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
                    .text_xs()
                    .text_color(theme.text_muted)
                    .hover(move |s| s.bg(close_hover_bg).text_color(white))
                    .on_click(move |_ev, window, cx| {
                        close_action(ChromeAction::WindowClose, window, cx);
                    })
                    .child("✕"),
            )
            .into_any_element()
    }
}
