//! Toggleable OS-native Acrylic, Vibrancy, and Surface Opacity plugin (`pawsh.window_effects`).
//!
//! Contributes:
//! - `SurfaceDecorator` (`decorate_surface` + `apply_window_surface`)
//! - `Acrylic` Preferences tab (backdrop mode, window/chrome opacity, padding, focus glow, dim unfocused)
//! - Status bar opacity readout pill (`82%` / `Glass 82%` / `Opaque`)
//! - Quick Acrylic floating Z4 popover
//! - `CycleBackdropMode` command (`Cmd+Alt+U` / `Ctrl+Alt+U`)
//! - `--backdrop` & `--opacity` startup CLI flags
//!
//! When disabled, Core automatically restores `WindowBackgroundAppearance::Opaque` (`1.0` opacity).

pub mod acrylic_tab;
pub mod i18n;
pub mod popover;
pub mod state;

pub use state::{
    WindowEffectsConfig, WindowEffectsMessage, WindowEffectsState, format_backdrop_badge,
    format_backdrop_badge_i18n, parse_backdrop_mode,
};

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, rgba,
};
use pawsh_core::{PluginId, SurfaceStyle};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, HostEvent, KeybindingSpec, OverlayId, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::TooltipView;
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, IconName, MotionPolicy, UiPlugin, WorkspaceRenderView,
    apply_opaque_surface, apply_surface_backdrop, render_icon,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Window Effects plugin.
pub const PLUGIN_ID: &str = "pawsh.window_effects";

/// Command ID cycling `Acrylic -> Transparent -> Opaque -> Acrylic`.
pub const CMD_CYCLE_BACKDROP: &str = "pawsh.window_effects.cycle_backdrop";

/// Command ID toggling the Quick Acrylic & Opacity popover.
pub const CMD_TOGGLE_ACRYLIC_POPOVER: &str = "pawsh.window_effects.toggle_popover";

/// Command ID opening Preferences directly on the `Acrylic` tab.
pub const CMD_OPEN_ACRYLIC_SETTINGS: &str = "pawsh.window_effects.open_settings";

/// Overlay ID for the Quick Acrylic & Opacity floating popover.
pub const OVERLAY_ACRYLIC_POPOVER: &str = "pawsh.window_effects.popover";

/// Settings tab slug contributed to Core's Preferences drawer.
pub const TAB_ACRYLIC: &str = "acrylic";

/// Resolves the effective [`MotionPolicy`] for a render frame, honoring `view.reduce_motion`.
#[inline]
pub(crate) fn effective_motion(view: &WorkspaceRenderView<'_>) -> MotionPolicy {
    view.effective_motion()
}

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::COMMANDS
        | PluginCapabilities::KEYBINDINGS
        | PluginCapabilities::STATUS_BAR_UI
        | PluginCapabilities::OVERLAY_UI
        | PluginCapabilities::SETTINGS_UI
        | PluginCapabilities::SURFACE_EFFECTS
        | PluginCapabilities::CONFIG_STORAGE
        | PluginCapabilities::CLI_FLAGS
}

/// Creates a paired `(Box<dyn PawshPlugin>, Box<dyn UiPlugin>)` for `pawsh.window_effects`
/// backed by shared thread-safe state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(WindowEffectsState::default()));
    (
        Box::new(WindowEffectsPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(WindowEffectsUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin registering CLI flags, commands, keybindings, and config persistence.
pub struct WindowEffectsPlugin {
    shared: Arc<RwLock<WindowEffectsState>>,
}

impl PawshPlugin for WindowEffectsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Window Effects & Acrylic",
            version: env!("CARGO_PKG_VERSION"),
            description: "OS-native acrylic vibrancy blur, translucent glass surfaces, opacity, padding, and pane focus effects.",
            author: "Pawsh",
            category: PluginCategory::Appearance,
            capabilities: plugin_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_cli_flag(
            "--backdrop",
            true,
            "Override backdrop mode (acrylic | transparent | opaque)",
        )?;
        ctx.register_cli_flag("--opacity", true, "Override window opacity (0.45..=1.0)")?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(ctx.raw_config());
        }
        ctx.register_command(
            CommandSpec::new(CMD_CYCLE_BACKDROP, PLUGIN_ID, "Cycle Backdrop Mode")
                .with_description("Cycle window surface between Acrylic, Transparent, and Opaque")
                .with_category("Appearance")
                .with_icon(IconName::Layers.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-u", "ctrl-alt-u"))
                .with_shortcut_hints("⌘⌥U", "Ctrl+Alt+U"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_ACRYLIC_POPOVER,
                PLUGIN_ID,
                "Toggle Backdrop & Opacity Popover",
            )
            .with_description("Open quick backdrop mode and window opacity controls")
            .with_category("Appearance")
            .with_icon(IconName::Layers.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_ACRYLIC_SETTINGS,
                PLUGIN_ID,
                "Open Acrylic & Surface Settings",
            )
            .with_description("Open Preferences to the Acrylic & Window Effects tab")
            .with_category("Appearance")
            .with_icon(IconName::Layers.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        if let Ok(mut guard) = self.shared.write() {
            guard.config = WindowEffectsConfig::from_toml(Some(config));
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        if let HostEvent::CliFlag { flag, value } = event
            && let Ok(mut guard) = self.shared.write()
            && guard.apply_cli_flag(flag, value.as_deref())
        {
            return vec![
                HostAction::NotifyAppearanceChanged,
                HostAction::RefreshWindowSurface,
            ];
        }
        Vec::new()
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.window_effects`.
pub struct WindowEffectsUiPlugin {
    shared: Arc<RwLock<WindowEffectsState>>,
}

impl WindowEffectsUiPlugin {
    fn save_config_action(config: &WindowEffectsConfig) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: config.to_toml(),
        }
    }
}

impl UiPlugin for WindowEffectsUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn priority(&self) -> i32 {
        30
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write()
            && !guard.active
        {
            guard.activate_with(config);
        }
        vec![
            HostAction::NotifyAppearanceChanged,
            HostAction::RefreshWindowSurface,
        ]
    }

    fn on_deactivate(&mut self, window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        apply_opaque_surface(window);
        vec![
            HostAction::ClosePopover,
            HostAction::NotifyAppearanceChanged,
            HostAction::RefreshWindowSurface,
        ]
    }

    fn decorate_surface(&self, style: &mut SurfaceStyle) {
        if let Ok(guard) = self.shared.read() {
            guard.decorate_surface(style);
        }
    }

    fn apply_window_surface(&self, window: &mut Window, is_light: bool) {
        if let Ok(guard) = self.shared.read()
            && guard.active
        {
            let style = guard.config.to_surface_style();
            apply_surface_backdrop(window, &style, is_light);
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_ACRYLIC.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: pawsh_core::t("window_effects.tab.acrylic").into_owned(),
            icon_path: Some(IconName::Layers.asset_path().to_string()),
            priority: 30,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ACRYLIC {
            return None;
        }
        let config = self.shared.read().ok()?.config.clone();
        Some(acrylic_tab::render_acrylic_tab(&config, view, sink))
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right {
            return Vec::new();
        }
        let Ok(guard) = self.shared.read() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }

        let theme = view.theme.as_ref();
        let ct = &theme.components;
        let glass = GlassTokens::from_theme(theme);
        let motion = effective_motion(view);
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_ACRYLIC_POPOVER);
        let badge = format_backdrop_badge_i18n(
            guard.config.backdrop_mode,
            guard.config.window_opacity,
            view.i18n.as_ref(),
        );
        let fg = if popover_open {
            theme.accent
        } else {
            theme.text_muted
        };
        let hover_bg = if popover_open {
            glass.control_active_bg
        } else {
            glass.control_hover_bg
        };
        let hover_fg = if popover_open {
            theme.accent
        } else {
            theme.text
        };
        let shortcut = if cfg!(target_os = "macos") {
            "⌘⌥U"
        } else {
            "Ctrl+Alt+U"
        };
        let sink_click = Rc::clone(sink);

        let rest_bg = if popover_open {
            glass.control_active_bg
        } else {
            rgba(0x00000000).into()
        };
        let radius_xs = ct.radius_xs;
        let tip = view.t("window_effects.statusbar.tooltip").into_owned();
        let comp_copy = *ct;

        vec![
            pawsh_ui::motion::with_hover_motion(
                "statusbar-acrylic-hover",
                true,
                &motion,
                move |hover_t| {
                    let cur_fg = pawsh_ui::motion::lerp_hsla(fg, hover_fg, hover_t);
                    div()
                        .id("statusbar-acrylic-popover")
                        .h(px(20.0))
                        .px(px(6.0))
                        .rounded(px(radius_xs))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .bg(pawsh_ui::motion::lerp_hsla(rest_bg, hover_bg, hover_t))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(11.0))
                        .text_color(cur_fg)
                        .tooltip(TooltipView::for_shortcut(tip, shortcut, &comp_copy, motion))
                        .on_click(move |_ev, window, cx| {
                            sink_click(
                                HostAction::TogglePopover(OverlayId::from(OVERLAY_ACRYLIC_POPOVER)),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(IconName::Layers, ICON_SM, cur_fg))
                        .child(div().whitespace_nowrap().child(badge))
                },
            )
            .into_any_element(),
        ]
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_ACRYLIC_POPOVER {
            return None;
        }
        let config = self.shared.read().ok()?.config.clone();
        Some(popover::render_acrylic_popover(&config, view, sink))
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let HostEvent::CliFlag { flag, value } = event
            && let Ok(mut guard) = self.shared.write()
            && guard.apply_cli_flag(flag, value.as_deref())
        {
            return vec![
                HostAction::NotifyAppearanceChanged,
                HostAction::RefreshWindowSurface,
            ];
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_CYCLE_BACKDROP => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                guard.cycle_backdrop_mode();
                let style = guard.config.to_surface_style();
                let save = Self::save_config_action(&guard.config);
                drop(guard);
                apply_surface_backdrop(window, &style, view.theme.palette.is_light);
                vec![
                    save,
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                ]
            }
            CMD_TOGGLE_ACRYLIC_POPOVER => {
                vec![HostAction::TogglePopover(OverlayId::from(
                    OVERLAY_ACRYLIC_POPOVER,
                ))]
            }
            CMD_OPEN_ACRYLIC_SETTINGS => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_ACRYLIC.to_string()),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<WindowEffectsMessage>() else {
            return Vec::new();
        };
        match *action {
            WindowEffectsMessage::OpenAcrylicSettings => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_ACRYLIC.to_string()),
                ]
            }
            other => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let mut refresh_surface = false;
                match other {
                    WindowEffectsMessage::SetBackdropMode(mode) => {
                        guard.config.backdrop_mode = mode;
                        refresh_surface = true;
                    }
                    WindowEffectsMessage::SetWindowOpacity(opacity) => {
                        let clamped = opacity
                            .clamp(SurfaceStyle::MIN_WINDOW_OPACITY, SurfaceStyle::MAX_OPACITY);
                        if (guard.config.window_opacity - clamped).abs() < 1e-4 {
                            return Vec::new();
                        }
                        guard.config.window_opacity = clamped;
                    }
                    WindowEffectsMessage::SetChromeOpacity(opacity) => {
                        let clamped = opacity
                            .clamp(SurfaceStyle::MIN_CHROME_OPACITY, SurfaceStyle::MAX_OPACITY);
                        if (guard.config.chrome_opacity - clamped).abs() < 1e-4 {
                            return Vec::new();
                        }
                        guard.config.chrome_opacity = clamped;
                    }
                    WindowEffectsMessage::SetBlurRadius(radius) => {
                        let clamped = radius
                            .clamp(SurfaceStyle::MIN_BLUR_RADIUS, SurfaceStyle::MAX_BLUR_RADIUS);
                        if (guard.config.blur_radius - clamped).abs() < 0.1 {
                            return Vec::new();
                        }
                        guard.config.blur_radius = clamped;
                    }
                    WindowEffectsMessage::SetTerminalPadding(pad) => {
                        guard.config.terminal_padding = pad.clamp(
                            SurfaceStyle::MIN_TERMINAL_PADDING,
                            SurfaceStyle::MAX_TERMINAL_PADDING,
                        );
                    }
                    WindowEffectsMessage::SetFocusGlow(enabled) => {
                        guard.config.focus_glow = enabled;
                    }
                    WindowEffectsMessage::SetDimUnfocusedPanes(enabled) => {
                        guard.config.dim_unfocused_panes = enabled;
                    }
                    WindowEffectsMessage::OpenAcrylicSettings => unreachable!(),
                }
                guard.config = guard.config.clamped();
                let save = Self::save_config_action(&guard.config);
                drop(guard);

                let mut actions = vec![save, HostAction::NotifyAppearanceChanged];
                if refresh_surface {
                    actions.push(HostAction::RefreshWindowSurface);
                }
                actions
            }
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_ACRYLIC_POPOVER);
        if popover_open && keystroke.key.as_str() == "escape" {
            return Some(vec![HostAction::ClosePopover]);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::BackdropMode;
    use pawsh_plugin_api::PluginHost;
    use std::path::PathBuf;

    #[test]
    fn backdrop_badge_and_cli_parsing() {
        assert_eq!(format_backdrop_badge(BackdropMode::Acrylic, 0.82), "82%");
        assert_eq!(
            format_backdrop_badge(BackdropMode::Transparent, 0.75),
            "Glass 75%"
        );
        assert_eq!(format_backdrop_badge(BackdropMode::Opaque, 0.50), "Opaque");

        assert_eq!(parse_backdrop_mode("acrylic"), Some(BackdropMode::Acrylic));
        assert_eq!(parse_backdrop_mode("BLUR"), Some(BackdropMode::Acrylic));
        assert_eq!(
            parse_backdrop_mode("glass"),
            Some(BackdropMode::Transparent)
        );
        assert_eq!(parse_backdrop_mode("solid"), Some(BackdropMode::Opaque));
        assert_eq!(parse_backdrop_mode("unknown"), None);
    }

    #[test]
    fn partial_toml_config_inherits_acrylic_defaults_and_clamps() {
        let partial: toml::Value = toml::from_str(
            r#"
backdrop_mode = "transparent"
window_opacity = 0.10
terminal_padding = 99.0
"#,
        )
        .unwrap();
        let cfg = WindowEffectsConfig::from_toml(Some(&partial));
        assert_eq!(cfg.backdrop_mode, BackdropMode::Transparent);
        assert_eq!(cfg.window_opacity, SurfaceStyle::MIN_WINDOW_OPACITY);
        assert_eq!(
            cfg.chrome_opacity,
            SurfaceStyle::acrylic_default().chrome_opacity
        );
        assert_eq!(cfg.terminal_padding, SurfaceStyle::MAX_TERMINAL_PADDING);
        assert!(cfg.focus_glow);
        assert!(cfg.dim_unfocused_panes);
    }

    #[test]
    fn state_cycle_cli_flags_and_surface_decoration() {
        let mut state = WindowEffectsState::default();
        // Inactive state leaves Core's opaque surface untouched.
        let mut style = SurfaceStyle::core_opaque();
        state.decorate_surface(&mut style);
        assert_eq!(style, SurfaceStyle::core_opaque());

        // Apply CLI overrides before activation.
        assert!(state.apply_cli_flag("--backdrop", Some("transparent")));
        assert!(state.apply_cli_flag("--opacity", Some("0.74")));
        assert!(!state.apply_cli_flag("--opacity", Some("not-a-float")));

        state.activate_with(None);
        state.decorate_surface(&mut style);
        assert_eq!(style.backdrop_mode, BackdropMode::Transparent);
        assert!((style.window_opacity - 0.74).abs() < 1e-5);
        assert_eq!(style.effective_chrome_opacity(), 0.78);

        // Cycle mode: Transparent -> Opaque -> Acrylic -> Transparent.
        assert_eq!(state.cycle_backdrop_mode(), BackdropMode::Opaque);
        state.decorate_surface(&mut style);
        assert_eq!(style.effective_window_opacity(), 1.0);
        assert_eq!(state.cycle_backdrop_mode(), BackdropMode::Acrylic);
        assert_eq!(state.cycle_backdrop_mode(), BackdropMode::Transparent);

        // Deactivate stops decorating Core's opaque default.
        state.deactivate();
        let mut reset_style = SurfaceStyle::core_opaque();
        state.decorate_surface(&mut reset_style);
        assert_eq!(reset_style, SurfaceStyle::core_opaque());
    }

    #[test]
    fn lifecycle_registers_cli_flags_commands_and_purges_on_deactivate() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        // CLI flags declared in init().
        let flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        assert!(flags.contains(&"--backdrop"));
        assert!(flags.contains(&"--opacity"));

        // Before activation, decorate_surface is a no-op.
        let mut style = SurfaceStyle::core_opaque();
        ui.decorate_surface(&mut style);
        assert_eq!(style, SurfaceStyle::core_opaque());

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_BACKDROP))
                .is_some()
        );

        host.notify_config_changed(
            &id,
            &WindowEffectsConfig {
                backdrop_mode: BackdropMode::Acrylic,
                window_opacity: 0.79,
                chrome_opacity: 0.76,
                terminal_padding: 16.0,
                focus_glow: false,
                dim_unfocused_panes: true,
                blur_radius: 24.0,
            }
            .to_toml(),
        );

        ui.decorate_surface(&mut style);
        assert_eq!(style.backdrop_mode, BackdropMode::Acrylic);
        assert!((style.window_opacity - 0.79).abs() < 1e-5);
        assert_eq!(style.terminal_padding, 16.0);
        assert!(!style.focus_glow);

        // Settings tab metadata.
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_ACRYLIC);

        // Deactivate purges commands and stops decorating surface.
        host.deactivate_plugin(&id).unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_BACKDROP))
                .is_none()
        );
        let mut opaque_again = SurfaceStyle::core_opaque();
        ui.decorate_surface(&mut opaque_again);
        assert_eq!(opaque_again, SurfaceStyle::core_opaque());
    }

    #[test]
    fn i18n_bundles_register_and_have_en_zh_parity() {
        let en_keys: std::collections::BTreeSet<&str> =
            i18n::BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let zh_keys: std::collections::BTreeSet<&str> =
            i18n::BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<&str> = i18n::CMD_BUNDLE_EN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<&str> = i18n::CMD_BUNDLE_ZH_CN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(cmd_en, cmd_zh);

        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        let en_snap = host.i18n().snapshot();
        assert_eq!(
            format_backdrop_badge_i18n(BackdropMode::Opaque, 1.0, &en_snap),
            "Opaque"
        );
        host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        let zh_snap = host.i18n().snapshot();
        assert_eq!(
            format_backdrop_badge_i18n(BackdropMode::Opaque, 1.0, &zh_snap),
            "纯色"
        );
    }

    struct WindowEffectsRenderHarness {
        config: WindowEffectsConfig,
        theme: Arc<pawsh_ui::ResolvedTheme>,
        motion: MotionPolicy,
        reduce_motion: bool,
        i18n: Arc<pawsh_core::I18nSnapshot>,
        terminal_settings: pawsh_config::TerminalSettings,
        commands: pawsh_plugin_api::CommandRegistry,
        services: pawsh_plugin_api::ServiceRegistry,
        window_id: pawsh_core::WindowId,
        tab_id: pawsh_core::TabId,
    }

    impl gpui::Render for WindowEffectsRenderHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let sink = pawsh_ui::host_action_sink(|_, _, _| {});
            let view = WorkspaceRenderView {
                window_id: self.window_id,
                theme: &self.theme,
                motion: &self.motion,
                i18n: &self.i18n,
                system_tone: pawsh_core::ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &self.terminal_settings,
                tabs: &[],
                active_tab: self.tab_id,
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: gpui::size(px(1024.0), px(720.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_ACRYLIC),
                reduce_motion: self.reduce_motion,
                commands: &self.commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &self.services,
            };

            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(acrylic_tab::render_acrylic_tab(&self.config, &view, &sink))
                .child(popover::render_acrylic_popover(&self.config, &view, &sink))
        }
    }

    #[gpui::test]
    fn migrated_window_effects_popover_and_tab_render_cleanly_across_modes_and_policies(
        cx: &mut gpui::TestAppContext,
    ) {
        let (domain, _) = create_plugin();
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        let i18n = host.i18n().snapshot();

        for (policy, reduce_motion) in [
            (MotionPolicy::ultra(), false),
            (MotionPolicy::low_end(), false),
            (MotionPolicy::instant(), false),
            (MotionPolicy::ultra(), true),
        ] {
            let i18n_clone = Arc::clone(&i18n);
            let window = cx.open_window(gpui::size(px(1024.0), px(720.0)), move |_, _| {
                WindowEffectsRenderHarness {
                    config: WindowEffectsConfig {
                        backdrop_mode: BackdropMode::Acrylic,
                        window_opacity: 0.50, // triggers low-legibility warning banner
                        chrome_opacity: 0.72,
                        terminal_padding: 16.0,
                        focus_glow: true,
                        dim_unfocused_panes: true,
                        blur_radius: 24.0,
                    },
                    theme: pawsh_ui::ResolvedTheme::core_default(),
                    motion: policy,
                    reduce_motion,
                    i18n: i18n_clone,
                    terminal_settings: pawsh_config::TerminalSettings::default(),
                    commands: pawsh_plugin_api::CommandRegistry::new(),
                    services: pawsh_plugin_api::ServiceRegistry::new(),
                    window_id: pawsh_core::WindowId::new(),
                    tab_id: pawsh_core::TabId::new(),
                }
            });
            cx.run_until_parked();

            // Switch to Transparent (disables blur radius with acrylic-only caption) and then
            // Opaque (triggers opaque disabled banner + disables opacity controls).
            window
                .update(cx, |v, _, cx| {
                    v.config.backdrop_mode = BackdropMode::Transparent;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();

            window
                .update(cx, |v, _, cx| {
                    v.config.backdrop_mode = BackdropMode::Opaque;
                    v.config.terminal_padding = SurfaceStyle::MIN_TERMINAL_PADDING;
                    v.config.focus_glow = false;
                    v.config.dim_unfocused_panes = false;
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();

            if !policy.enabled || reduce_motion {
                let raf = window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap();
                assert_eq!(
                    raf, 0,
                    "Off/reduce_motion must schedule zero animation frames in pawsh-plugin-window-effects"
                );
            }
        }
    }
}
