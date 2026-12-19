pub mod chrome;
pub mod settings;
pub mod ssh_ui;
pub mod state;
pub mod terminal_canvas;
pub mod theme_runtime;
pub mod window_effects;

use crate::state::{ActiveModal, PawshState};
use crate::theme_runtime::ResolvedTheme;
use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, QuitMode, Render, Styled, TitlebarOptions, Window, WindowBounds,
    WindowDecorations, WindowOptions, actions, div, point, px, size,
};

actions!(
    pawsh,
    [
        Quit,
        ToggleSettings,
        ToggleQuickConnect,
        ToggleSidebar,
        DismissOverlay,
    ]
);

/// Root GPUI view owning [`PawshState`] and coordinating chrome, terminal panes, and overlays.
pub struct PawshApp {
    pub state: PawshState,
    pub focus_handle: FocusHandle,
}

impl PawshApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = PawshState::bootstrap();
        window_effects::apply_window_effects(window, &state.config.acrylic);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            state,
            focus_handle,
        }
    }

    fn resolved_theme(&self) -> ResolvedTheme {
        let theme = self.state.themes.get_or_default(&self.state.config.active_theme);
        ResolvedTheme::resolve(&theme, &self.state.config.acrylic)
    }

    fn on_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.active_modal = match self.state.active_modal {
            ActiveModal::Settings => ActiveModal::None,
            _ => ActiveModal::Settings,
        };
        cx.notify();
    }

    fn on_toggle_quick_connect(
        &mut self,
        _: &ToggleQuickConnect,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.active_modal = match self.state.active_modal {
            ActiveModal::QuickConnect => ActiveModal::None,
            _ => ActiveModal::QuickConnect,
        };
        cx.notify();
    }

    fn on_toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.sidebar_open = !self.state.sidebar_open;
        cx.notify();
    }

    fn on_dismiss_overlay(
        &mut self,
        _: &DismissOverlay,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_modal != ActiveModal::None {
            self.state.active_modal = ActiveModal::None;
            cx.notify();
        }
    }

    fn on_quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }
}

impl Focusable for PawshApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PawshApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = self.resolved_theme();
        let tab_title = self
            .state
            .active_tab_ref()
            .map(|t| t.title.as_str())
            .unwrap_or("Pawsh");
        let snapshot = self
            .state
            .active_session()
            .map(|s| s.snapshot.clone())
            .unwrap_or_else(|| pawsh_core::TerminalSnapshot::blank(Default::default()));

        let mut root = div()
            .id("pawsh-root")
            .key_context("PawshWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_toggle_settings))
            .on_action(cx.listener(Self::on_toggle_quick_connect))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_dismiss_overlay))
            .on_action(cx.listener(Self::on_quit))
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .bg(resolved.window_bg)
            .text_color(resolved.text)
            .child(chrome::render_titlebar(tab_title, &resolved))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .child(terminal_canvas::render_terminal_placeholder(
                        &snapshot, &resolved,
                    )),
            );

        if self.state.config.acrylic.show_status_bar {
            root = root.child(chrome::render_status_bar(
                &resolved.theme.name,
                resolved.acrylic.window_opacity,
                &resolved,
            ));
        }

        match &self.state.active_modal {
            ActiveModal::Settings => {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(38.0))
                        .right(px(0.0))
                        .bottom(px(26.0))
                        .w(px(420.0))
                        .child(settings::render_settings_stub(&resolved)),
                );
            }
            ActiveModal::QuickConnect => {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(72.0))
                        .left(px(0.0))
                        .right(px(0.0))
                        .flex()
                        .justify_center()
                        .child(ssh_ui::render_quick_connect_stub(&resolved)),
                );
            }
            _ => {}
        }

        root
    }
}

fn bind_default_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", ToggleSettings, None),
        KeyBinding::new("cmd-k", ToggleQuickConnect, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("escape", DismissOverlay, None),
    ]);

    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-q", Quit, None),
        KeyBinding::new("ctrl-,", ToggleSettings, None),
        KeyBinding::new("ctrl-shift-k", ToggleQuickConnect, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        KeyBinding::new("escape", DismissOverlay, None),
    ]);
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            bind_default_keys(cx);

            let initial_config = pawsh_config::ConfigStore::default_location()
                .load_config()
                .unwrap_or_default();
            let window_background =
                window_effects::gpui_background_appearance(initial_config.acrylic.backdrop_mode);
            let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Pawsh".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.0), px(12.0))),
                }),
                window_background,
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(720.0), px(480.0))),
                app_owns_titlebar_drag: true,
                focus: true,
                show: true,
                ..Default::default()
            };

            let opening = cx.open_window(options, |window, cx| {
                cx.new(|cx| PawshApp::new(window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(err) = opening.await {
                    tracing::error!(?err, "failed to open Pawsh main window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });
}
