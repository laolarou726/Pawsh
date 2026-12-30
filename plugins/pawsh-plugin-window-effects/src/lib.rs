//! Toggleable OS-native Acrylic, Vibrancy, Surface Opacity, Custom Wallpaper, and Visual Shader
//! Presets plugin (`pawsh.window_effects`).
//!
//! Contributes:
//! - `SurfaceDecorator` (`decorate_surface` + `apply_window_surface`)
//! - Decoupled [`WindowEffectsDescriptorHandle`] runtime service for `pawsh-app` wallpaper & shader reads
//! - `Acrylic` Preferences tab (backdrop mode, window/chrome opacity, padding, focus glow, dim
//!   unfocused, custom background wallpaper, and visual shader presets)
//! - Status bar opacity readout pill (`82%` / `Glass 82%` / `Opaque`)
//! - Quick Acrylic floating Z4 popover
//! - `CycleBackdropMode` command (`Cmd+Alt+U` / `Ctrl+Alt+U`)
//! - `--backdrop` & `--opacity` startup CLI flags
//!
//! When disabled, Core automatically restores `WindowBackgroundAppearance::Opaque` (`1.0` opacity)
//! and purges the visual effects descriptor service.

use pawsh_ui::ui_rem;
pub mod acrylic_tab;
pub mod i18n;
pub mod popover;
pub mod state;

pub use state::{
    BackgroundFitMode, BackgroundImageDescriptor, DEFAULT_BACKGROUND_BLUR,
    DEFAULT_BACKGROUND_OPACITY, DEFAULT_BACKGROUND_TINT_OPACITY, DEFAULT_SHADER_INTENSITY,
    MAX_BACKGROUND_BLUR, MAX_BACKGROUND_OPACITY, MAX_SHADER_INTENSITY, MIN_BACKGROUND_BLUR,
    MIN_BACKGROUND_OPACITY, MIN_SHADER_INTENSITY, VisualShaderDescriptor, VisualShaderPreset,
    WindowEffectsConfig, WindowEffectsDescriptorHandle, WindowEffectsMessage, WindowEffectsState,
    WindowEffectsVisualDescriptor, format_backdrop_badge, format_backdrop_badge_i18n,
    format_backdrop_badge_shared, normalize_tint_hex, parse_backdrop_mode, sanitize_image_path,
};

use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, rgba,
};
use pawsh_core::{PluginId, SurfaceStyle};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::{TextEditOutcome, TextEditState, TooltipView};
use pawsh_ui::{
    BackdropQualityTier, HostActionSink, ICON_SM, IconName, UiPlugin, WorkspaceRenderView,
    apply_opaque_surface, apply_surface_backdrop, apply_surface_backdrop_with_tier, render_icon,
};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Window Effects plugin.
pub const PLUGIN_ID: &str = "pawsh.window_effects";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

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

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::COMMANDS
        | PluginCapabilities::KEYBINDINGS
        | PluginCapabilities::STATUS_BAR_UI
        | PluginCapabilities::OVERLAY_UI
        | PluginCapabilities::SETTINGS_UI
        | PluginCapabilities::SURFACE_EFFECTS
        | PluginCapabilities::SERVICES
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
        Box::new(WindowEffectsUiPlugin {
            shared,
            wallpaper_path_edit: TextEditState::new(String::new()),
            wallpaper_path_focused: false,
            wallpaper_tint_edit: TextEditState::new(String::new()),
            wallpaper_tint_focused: false,
            wallpaper_tint_invalid: false,
        }),
    )
}

/// Zero-UI lifecycle plugin registering CLI flags, commands, keybindings, descriptor service,
/// and config persistence.
pub struct WindowEffectsPlugin {
    shared: Arc<RwLock<WindowEffectsState>>,
}

impl PawshPlugin for WindowEffectsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Window Effects & Acrylic",
            version: env!("CARGO_PKG_VERSION"),
            description: "OS-native acrylic vibrancy blur, translucent glass surfaces, custom wallpapers, visual shader presets, and pane focus effects.",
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
        ctx.register_service(Arc::new(WindowEffectsDescriptorHandle::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.register_command(
            CommandSpec::new(CMD_CYCLE_BACKDROP, PLUGIN_ID, "Cycle Backdrop Mode")
                .with_description("Cycle window surface between Acrylic, Transparent, and Opaque")
                .with_category("Appearance")
                .with_icon(IconName::Blend.asset_path())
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
            .with_icon(IconName::Blend.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_ACRYLIC_SETTINGS,
                PLUGIN_ID,
                "Open Acrylic & Surface Settings",
            )
            .with_description("Open Preferences to the Acrylic, Wallpaper & Visual Shaders tab")
            .with_category("Appearance")
            .with_icon(IconName::Blend.asset_path()),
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
            return vec![HostAction::NotifyAppearanceChanged];
        }
        Vec::new()
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.window_effects`.
pub struct WindowEffectsUiPlugin {
    shared: Arc<RwLock<WindowEffectsState>>,
    wallpaper_path_edit: TextEditState,
    wallpaper_path_focused: bool,
    wallpaper_tint_edit: TextEditState,
    wallpaper_tint_focused: bool,
    wallpaper_tint_invalid: bool,
}

impl WindowEffectsUiPlugin {
    /// Returns a decoupled visual effects descriptor (surface + wallpaper + visual shaders).
    pub fn visual_descriptor(&self) -> WindowEffectsVisualDescriptor {
        self.shared
            .read()
            .map_or_default(|guard| guard.visual_descriptor())
    }

    fn tab_is_interactive(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_ACRYLIC)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn sync_text_inputs_from_config(&mut self) {
        let Ok(guard) = self.shared.read() else {
            return;
        };
        let path_str = guard
            .config
            .background_image_path
            .as_ref()
            .map_or_default(|p| p.to_string_lossy().into_owned());
        if self.wallpaper_path_edit.text() != path_str {
            self.wallpaper_path_edit = TextEditState::new(path_str);
        }
        let tint_str = guard.config.background_tint.clone().unwrap_or_default();
        if self.wallpaper_tint_edit.text() != tint_str {
            self.wallpaper_tint_edit = TextEditState::new(tint_str);
        }
        self.wallpaper_tint_invalid = false;
    }

    fn commit_wallpaper_path_edit(&self) -> Vec<HostAction> {
        let trimmed = self.wallpaper_path_edit.text().trim();
        let next_path = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        if guard.config.background_image_path == next_path {
            return vec![HostAction::NotifyPluginUi];
        }
        guard.config.background_image_path = next_path;
        guard.config = guard.config.clamped();
        let save = ACTIONS.save_config(guard.config.to_toml());
        vec![
            save,
            HostAction::NotifyAppearanceChanged,
            HostAction::NotifyPluginUi,
        ]
    }

    fn commit_wallpaper_tint_edit(&mut self) -> Vec<HostAction> {
        let trimmed = self.wallpaper_tint_edit.text().trim();
        if trimmed.is_empty() {
            self.wallpaper_tint_invalid = false;
            let Ok(mut guard) = self.shared.write() else {
                return Vec::new();
            };
            guard.config.background_tint = None;
            let save = ACTIONS.save_config(guard.config.to_toml());
            return vec![
                save,
                HostAction::NotifyAppearanceChanged,
                HostAction::NotifyPluginUi,
            ];
        }
        if let Some(hex) = normalize_tint_hex(Some(trimmed)) {
            self.wallpaper_tint_invalid = false;
            let Ok(mut guard) = self.shared.write() else {
                return Vec::new();
            };
            guard.config.background_tint = Some(hex);
            let save = ACTIONS.save_config(guard.config.to_toml());
            vec![
                save,
                HostAction::NotifyAppearanceChanged,
                HostAction::NotifyPluginUi,
            ]
        } else {
            self.wallpaper_tint_invalid = true;
            vec![HostAction::NotifyPluginUi]
        }
    }

    fn wallpaper_input_is_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::tab_is_interactive(view)
            && (self.wallpaper_path_focused || self.wallpaper_tint_focused)
            && view
                .active_settings_sub_section
                .is_none_or(|sub| sub == acrylic_tab::SUB_WALLPAPER)
    }
}

impl UiPlugin for WindowEffectsUiPlugin {
    fn id(&self) -> PluginId {
        ACTIONS.id()
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn priority(&self) -> i32 {
        30
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_ACRYLIC_POPOVER);
        popover_open || self.wallpaper_input_is_active(view)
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
        self.sync_text_inputs_from_config();
        self.wallpaper_path_focused = false;
        self.wallpaper_tint_focused = false;
        vec![HostAction::NotifyAppearanceChanged]
    }

    fn on_deactivate(&mut self, window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wallpaper_path_focused = false;
        self.wallpaper_tint_focused = false;
        self.wallpaper_tint_invalid = false;
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        apply_opaque_surface(window);
        vec![
            HostAction::ClosePopover,
            HostAction::NotifyAppearanceChanged,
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

    fn apply_window_surface_with_tier(
        &self,
        window: &mut Window,
        is_light: bool,
        tier: BackdropQualityTier,
    ) {
        if let Ok(guard) = self.shared.read()
            && guard.active
        {
            let style = guard.config.to_surface_style();
            let _ = apply_surface_backdrop_with_tier(window, &style, is_light, tier);
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_ACRYLIC.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::WindowEffectsKey::TabAcrylic.key().to_string(),
            icon_path: Some(IconName::Blend.asset_path().to_string()),
            priority: 30,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_ACRYLIC).then(|| i18n::WindowEffectsKey::TabDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<pawsh_plugin_api::SettingsSubSectionDescriptor> {
        if tab_id != TAB_ACRYLIC {
            return Vec::new();
        }
        let Ok(guard) = self.shared.read() else {
            return Vec::new();
        };
        acrylic_tab::build_settings_sub_sections(&guard.config, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ACRYLIC {
            return None;
        }
        let config = self.shared.read().ok()?.config.clone();
        Some(acrylic_tab::render_settings_overview_header(&config, view))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_ACRYLIC {
            return None;
        }
        let config = self.shared.read().ok()?.config.clone();
        let inputs = acrylic_tab::AcrylicTabInputs {
            path: &self.wallpaper_path_edit,
            path_focused: self.wallpaper_path_focused,
            tint: &self.wallpaper_tint_edit,
            tint_focused: self.wallpaper_tint_focused,
            tint_invalid: self.wallpaper_tint_invalid,
        };
        acrylic_tab::render_acrylic_sub_section(sub_section_id, &config, &inputs, view, sink)
    }

    fn clear_settings_input_focus(&mut self) {
        self.wallpaper_path_focused = false;
        self.wallpaper_tint_focused = false;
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
        let inputs = acrylic_tab::AcrylicTabInputs {
            path: &self.wallpaper_path_edit,
            path_focused: self.wallpaper_path_focused,
            tint: &self.wallpaper_tint_edit,
            tint_focused: self.wallpaper_tint_focused,
            tint_invalid: self.wallpaper_tint_invalid,
        };
        Some(acrylic_tab::render_acrylic_tab_with_inputs(
            &config, &inputs, view, sink,
        ))
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use acrylic_tab::{SUB_BACKDROP, SUB_PANES, SUB_SHADERS, SUB_WALLPAPER};
        use i18n::WindowEffectsKey as K;
        let mut items = vec![
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionBackdrop.key())
                .with_anchor(SUB_BACKDROP)
                .with_keywords([
                    K::ModeAcrylic.key(),
                    K::ModeTransparent.key(),
                    K::ModeGlass.key(),
                    K::ModeOpaque.key(),
                    "vibrancy",
                    "mica",
                    "blur",
                ]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionWindowOpacity.key())
                .with_anchor(SUB_BACKDROP)
                .with_keywords([K::HintLowLegibility.key(), "transparency", "alpha"]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionChromeOpacity.key())
                .with_anchor(SUB_BACKDROP)
                .with_keywords(["titlebar", "opacity"]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionBlurRadius.key())
                .with_anchor(SUB_BACKDROP)
                .with_keywords(["blur", "gaussian", "backdrop"]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionTerminalPadding.key())
                .with_anchor(SUB_PANES)
                .with_keywords(["padding", "margin"]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::ToggleFocusGlowTitle.key())
                .with_anchor(SUB_PANES)
                .with_section(K::SectionPaneEffects.key()),
            SettingsSearchItem::new(TAB_ACRYLIC, K::ToggleDimUnfocusedTitle.key())
                .with_anchor(SUB_PANES)
                .with_section(K::SectionPaneEffects.key()),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionWallpaper.key())
                .with_anchor(SUB_WALLPAPER)
                .with_keywords([
                    K::WallpaperPathTitle.key(),
                    K::WallpaperPathPlaceholder.key(),
                    K::WallpaperFitTitle.key(),
                    K::WallpaperFitCover.key(),
                    K::WallpaperFitContain.key(),
                    K::WallpaperFitFill.key(),
                    K::WallpaperFitTile.key(),
                    K::WallpaperFitCenter.key(),
                    K::WallpaperOpacityTitle.key(),
                    K::WallpaperBlurTitle.key(),
                    K::WallpaperTintTitle.key(),
                    K::WallpaperTintOpacityTitle.key(),
                    "background image",
                    "png",
                    "jpg",
                    "webp",
                ]),
            SettingsSearchItem::new(TAB_ACRYLIC, K::SectionShaders.key())
                .with_anchor(SUB_SHADERS)
                .with_keywords([
                    K::ShaderPresetNone.key(),
                    K::ShaderPresetSubtleCrt.key(),
                    K::ShaderPresetSoftBloom.key(),
                    K::ShaderPresetCursorTrail.key(),
                    K::ShaderDescSubtleCrt.key(),
                    K::ShaderDescSoftBloom.key(),
                    K::ShaderDescCursorTrail.key(),
                    K::ShaderIntensityTitle.key(),
                    K::ShaderPreviewScanlines.key(),
                    K::ShaderPreviewBloom.key(),
                    K::ShaderPreviewTrail.key(),
                    "crt",
                    "scanline",
                    "bloom",
                    "shader",
                ]),
        ];
        if let Ok(guard) = self.shared.read()
            && let Some(ref path) = guard.config.background_image_path
        {
            items.push(
                SettingsSearchItem::new(TAB_ACRYLIC, K::WallpaperPathTitle.key())
                    .with_anchor(SUB_WALLPAPER)
                    .with_section(K::SectionWallpaper.key())
                    .with_keyword(path.display().to_string()),
            );
        }
        items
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
        let motion = view.effective_motion();
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_ACRYLIC_POPOVER);
        let badge = format_backdrop_badge_shared(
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
            theme.control_active_bg
        } else {
            theme.control_hover_bg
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
            theme.control_active_bg
        } else {
            rgba(0x00000000).into()
        };
        let segment_h = view.chrome_metrics().status_segment_h;
        let radius_xs = ct.radius_xs;
        let tip = view.msg(i18n::WindowEffectsKey::StatusbarTooltip);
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
                        .h(ui_rem(segment_h))
                        .px(ui_rem(6.0))
                        .rounded(ui_rem(radius_xs))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .bg(pawsh_ui::motion::lerp_hsla(rest_bg, hover_bg, hover_t))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .text_size(ui_rem(11.0))
                        .text_color(cur_fg)
                        .tooltip(TooltipView::for_shortcut(tip, shortcut, &comp_copy, motion))
                        .on_click(move |_ev, window, cx| {
                            sink_click(ACTIONS.toggle_popover(OVERLAY_ACRYLIC_POPOVER), window, cx);
                        })
                        .child(render_icon(IconName::Blend, ICON_SM, cur_fg))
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
            return vec![HostAction::NotifyAppearanceChanged];
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_CYCLE_BACKDROP => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                guard.cycle_backdrop_mode();
                let save = ACTIONS.save_config(guard.config.to_toml());
                drop(guard);
                vec![save, HostAction::NotifyAppearanceChanged]
            }
            CMD_TOGGLE_ACRYLIC_POPOVER => {
                vec![ACTIONS.toggle_popover(OVERLAY_ACRYLIC_POPOVER)]
            }
            CMD_OPEN_ACRYLIC_SETTINGS => {
                self.sync_text_inputs_from_config();
                vec![
                    HostAction::ClosePopover,
                    HostAction::open_settings_tab(TAB_ACRYLIC),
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
                self.sync_text_inputs_from_config();
                vec![
                    HostAction::ClosePopover,
                    HostAction::open_settings_tab(TAB_ACRYLIC),
                ]
            }
            WindowEffectsMessage::FocusWallpaperPath(focused) => {
                self.wallpaper_path_focused = focused;
                if focused {
                    self.wallpaper_tint_focused = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            WindowEffectsMessage::SetWallpaperPathSelection { anchor, cursor } => {
                self.wallpaper_path_focused = true;
                self.wallpaper_tint_focused = false;
                self.wallpaper_path_edit.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            WindowEffectsMessage::ClearWallpaperPath => {
                self.wallpaper_path_edit.set_text(String::new());
                self.wallpaper_path_focused = true;
                self.wallpaper_tint_focused = false;
                self.commit_wallpaper_path_edit()
            }
            WindowEffectsMessage::FocusWallpaperTint(focused) => {
                self.wallpaper_tint_focused = focused;
                if focused {
                    self.wallpaper_path_focused = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            WindowEffectsMessage::SetWallpaperTintSelection { anchor, cursor } => {
                self.wallpaper_tint_focused = true;
                self.wallpaper_path_focused = false;
                self.wallpaper_tint_edit.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            WindowEffectsMessage::ClearWallpaperTint => {
                self.wallpaper_tint_edit.set_text(String::new());
                self.wallpaper_tint_focused = true;
                self.wallpaper_path_focused = false;
                self.commit_wallpaper_tint_edit()
            }
            other => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let mut sync_inputs = false;
                match other {
                    WindowEffectsMessage::SetBackdropMode(mode) => {
                        if guard.config.backdrop_mode == mode {
                            return Vec::new();
                        }
                        guard.config.backdrop_mode = mode;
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
                    WindowEffectsMessage::SetBackgroundImagePath(path) => {
                        guard.config.background_image_path = sanitize_image_path(path.as_ref());
                        sync_inputs = true;
                    }
                    WindowEffectsMessage::SetBackgroundFit(fit) => {
                        guard.config.background_fit = fit;
                    }
                    WindowEffectsMessage::SetBackgroundOpacity(opacity) => {
                        let clamped = opacity.clamp(MIN_BACKGROUND_OPACITY, MAX_BACKGROUND_OPACITY);
                        if (guard.config.background_opacity - clamped).abs() < 1e-4 {
                            return Vec::new();
                        }
                        guard.config.background_opacity = clamped;
                    }
                    WindowEffectsMessage::SetBackgroundBlur(blur) => {
                        let clamped = blur.clamp(MIN_BACKGROUND_BLUR, MAX_BACKGROUND_BLUR);
                        if (guard.config.background_blur - clamped).abs() < 0.1 {
                            return Vec::new();
                        }
                        guard.config.background_blur = clamped;
                    }
                    WindowEffectsMessage::SetBackgroundTint(tint) => {
                        guard.config.background_tint = normalize_tint_hex(tint.as_deref());
                        sync_inputs = true;
                    }
                    WindowEffectsMessage::SetBackgroundTintOpacity(opacity) => {
                        let clamped = opacity.clamp(MIN_BACKGROUND_OPACITY, MAX_BACKGROUND_OPACITY);
                        if (guard.config.background_tint_opacity - clamped).abs() < 1e-4 {
                            return Vec::new();
                        }
                        guard.config.background_tint_opacity = clamped;
                    }
                    WindowEffectsMessage::SetShaderPreset(preset) => {
                        guard.config.shader_preset = preset;
                    }
                    WindowEffectsMessage::SetShaderIntensity(intensity) => {
                        let clamped = intensity.clamp(MIN_SHADER_INTENSITY, MAX_SHADER_INTENSITY);
                        if (guard.config.shader_intensity - clamped).abs() < 1e-4 {
                            return Vec::new();
                        }
                        guard.config.shader_intensity = clamped;
                    }
                    WindowEffectsMessage::OpenAcrylicSettings
                    | WindowEffectsMessage::FocusWallpaperPath(_)
                    | WindowEffectsMessage::SetWallpaperPathSelection { .. }
                    | WindowEffectsMessage::ClearWallpaperPath
                    | WindowEffectsMessage::FocusWallpaperTint(_)
                    | WindowEffectsMessage::SetWallpaperTintSelection { .. }
                    | WindowEffectsMessage::ClearWallpaperTint => unreachable!(),
                }
                guard.config = guard.config.clamped();
                let save = ACTIONS.save_config(guard.config.to_toml());
                drop(guard);

                if sync_inputs {
                    self.sync_text_inputs_from_config();
                }

                // `NotifyAppearanceChanged` already triggers `refresh_appearance()` ->
                // `apply_window_surface()` + `refresh_visual_effects()`, so never emit a
                // redundant second `RefreshWindowSurface`.
                vec![
                    save,
                    HostAction::NotifyAppearanceChanged,
                    HostAction::NotifyPluginUi,
                ]
            }
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_ACRYLIC_POPOVER);
        if popover_open && keystroke.key.as_str() == "escape" {
            return Some(vec![HostAction::ClosePopover]);
        }

        if !self.wallpaper_input_is_active(view) {
            if !Self::tab_is_interactive(view) {
                self.wallpaper_path_focused = false;
                self.wallpaper_tint_focused = false;
            }
            return None;
        }

        let has_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
        if self.wallpaper_path_focused {
            if !has_cmd
                && !keystroke.modifiers.alt
                && !keystroke.modifiers.function
                && matches!(keystroke.key.as_str(), "escape" | "enter")
            {
                self.wallpaper_path_focused = false;
                return Some(self.commit_wallpaper_path_edit());
            }
            return match self
                .wallpaper_path_edit
                .handle_keystroke(keystroke, cx, false)
            {
                TextEditOutcome::TextChanged => Some(self.commit_wallpaper_path_edit()),
                TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
                TextEditOutcome::Ignored => None,
            };
        }

        if self.wallpaper_tint_focused {
            if !has_cmd
                && !keystroke.modifiers.alt
                && !keystroke.modifiers.function
                && matches!(keystroke.key.as_str(), "escape" | "enter")
            {
                self.wallpaper_tint_focused = false;
                let actions = self.commit_wallpaper_tint_edit();
                if !self.wallpaper_tint_invalid {
                    self.sync_text_inputs_from_config();
                }
                return Some(actions);
            }
            return match self
                .wallpaper_tint_edit
                .handle_keystroke(keystroke, cx, false)
            {
                TextEditOutcome::TextChanged => Some(self.commit_wallpaper_tint_edit()),
                TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
                TextEditOutcome::Ignored => None,
            };
        }

        None
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.wallpaper_input_is_active(view) {
            return None;
        }
        if self.wallpaper_path_focused {
            return Some(
                self.wallpaper_path_edit
                    .copy_text(false)
                    .unwrap_or_default(),
            );
        }
        if self.wallpaper_tint_focused {
            return Some(
                self.wallpaper_tint_edit
                    .copy_text(false)
                    .unwrap_or_default(),
            );
        }
        None
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.wallpaper_input_is_active(view) {
            return None;
        }
        let clean = text.replace(['\r', '\n'], "").trim().to_string();
        if self.wallpaper_path_focused {
            if self.wallpaper_path_edit.insert_str(&clean) {
                return Some(self.commit_wallpaper_path_edit());
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if self.wallpaper_tint_focused {
            if self.wallpaper_tint_edit.insert_str(&clean) {
                return Some(self.commit_wallpaper_tint_edit());
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        None
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.wallpaper_input_is_active(view) {
            return None;
        }
        if self.wallpaper_path_focused {
            if self.wallpaper_path_edit.insert_str(text) {
                return Some(self.commit_wallpaper_path_edit());
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if self.wallpaper_tint_focused {
            if self.wallpaper_tint_edit.insert_str(text) {
                return Some(self.commit_wallpaper_tint_edit());
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use pawsh_core::{BackdropMode, RgbColor};
    use pawsh_plugin_api::PluginHost;
    use pawsh_ui::MotionPolicy;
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
        assert_eq!(cfg.background_image_path, None);
        assert_eq!(cfg.background_fit, BackgroundFitMode::Cover);
        assert!((cfg.background_opacity - DEFAULT_BACKGROUND_OPACITY).abs() < 1e-5);
        assert_eq!(cfg.shader_preset, VisualShaderPreset::None);
        assert!((cfg.shader_intensity - DEFAULT_SHADER_INTENSITY).abs() < 1e-5);
    }

    #[test]
    fn wallpaper_and_shader_serde_roundtrip_clamping_and_descriptors() {
        let cfg = WindowEffectsConfig {
            backdrop_mode: BackdropMode::Acrylic,
            window_opacity: 0.80,
            chrome_opacity: 0.76,
            terminal_padding: 14.0,
            focus_glow: true,
            dim_unfocused_panes: false,
            blur_radius: 20.0,
            background_image_path: Some(PathBuf::from("/wallpapers/nebula.png")),
            background_fit: BackgroundFitMode::Tile,
            background_opacity: 0.62,
            background_blur: 12.0,
            background_tint: Some("#0f172a".to_string()),
            background_tint_opacity: 0.40,
            shader_preset: VisualShaderPreset::SubtleCrt,
            shader_intensity: 0.55,
        };

        let encoded = cfg.to_toml();
        let decoded = WindowEffectsConfig::from_toml(Some(&encoded));
        assert_eq!(
            decoded.background_image_path,
            Some(PathBuf::from("/wallpapers/nebula.png"))
        );
        assert_eq!(decoded.background_fit, BackgroundFitMode::Tile);
        assert!((decoded.background_opacity - 0.62).abs() < 1e-5);
        assert!((decoded.background_blur - 12.0).abs() < 1e-5);
        assert_eq!(decoded.background_tint.as_deref(), Some("#0F172A"));
        assert!((decoded.background_tint_opacity - 0.40).abs() < 1e-5);
        assert_eq!(decoded.shader_preset, VisualShaderPreset::SubtleCrt);
        assert!((decoded.shader_intensity - 0.55).abs() < 1e-5);

        // TOML roundtrip for all enum variants
        for fit in BackgroundFitMode::ALL {
            let v = toml::Value::try_from(fit).unwrap();
            let back: BackgroundFitMode = v.try_into().unwrap();
            assert_eq!(back, fit);
        }
        for preset in VisualShaderPreset::ALL {
            let v = toml::Value::try_from(preset).unwrap();
            let back: VisualShaderPreset = v.try_into().unwrap();
            assert_eq!(back, preset);
        }

        // Clamping out-of-range values & invalid hex tint
        let wild = WindowEffectsConfig {
            background_image_path: Some(PathBuf::from("   ")),
            background_opacity: 2.5,
            background_blur: -10.0,
            background_tint: Some("not-a-color".to_string()),
            background_tint_opacity: f32::NAN,
            shader_intensity: 4.0,
            ..WindowEffectsConfig::default()
        }
        .clamped();
        assert_eq!(wild.background_image_path, None);
        assert_eq!(wild.background_opacity, MAX_BACKGROUND_OPACITY);
        assert_eq!(wild.background_blur, MIN_BACKGROUND_BLUR);
        assert_eq!(wild.background_tint, None);
        assert!((wild.background_tint_opacity - DEFAULT_BACKGROUND_TINT_OPACITY).abs() < 1e-5);
        assert_eq!(wild.shader_intensity, MAX_SHADER_INTENSITY);

        // Descriptors produce scaled effect metrics when active and zeroed when inactive
        let active_desc = decoded.visual_descriptor(true);
        assert!(active_desc.active);
        assert!(active_desc.background.enabled);
        assert_eq!(
            active_desc.background.tint_rgb,
            Some(RgbColor::from_u32(0x0F172A))
        );
        assert!(active_desc.shader.enabled);
        assert!(active_desc.shader.scanline_opacity > 0.0);
        assert!(active_desc.shader.vignette_strength > 0.0);

        let bloom_cfg = WindowEffectsConfig {
            shader_preset: VisualShaderPreset::SoftBloom,
            shader_intensity: 0.5,
            ..decoded.clone()
        };
        let bloom_desc = bloom_cfg.shader_descriptor(true);
        assert!(bloom_desc.enabled);
        assert!(bloom_desc.bloom_radius_px > 5.0);
        assert!(bloom_desc.bloom_strength > 0.1);

        let trail_cfg = WindowEffectsConfig {
            shader_preset: VisualShaderPreset::CursorTrail,
            shader_intensity: 0.8,
            ..decoded.clone()
        };
        let trail_desc = trail_cfg.shader_descriptor(true);
        assert!(trail_desc.enabled);
        assert!(trail_desc.cursor_trail_decay_ms >= 150);
        assert!(trail_desc.cursor_trail_opacity > 0.3);

        let inactive_desc = decoded.visual_descriptor(false);
        assert!(!inactive_desc.active);
        assert!(!inactive_desc.background.enabled);
        assert!(!inactive_desc.shader.enabled);
        assert_eq!(inactive_desc.surface, SurfaceStyle::core_opaque());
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
    fn lifecycle_registers_cli_flags_commands_descriptor_service_and_purges_on_deactivate() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        // CLI flags declared in init().
        let flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        assert!(flags.contains(&"--backdrop"));
        assert!(flags.contains(&"--opacity"));

        // Before activation, decorate_surface is a no-op and descriptor service is absent.
        let mut style = SurfaceStyle::core_opaque();
        ui.decorate_surface(&mut style);
        assert_eq!(style, SurfaceStyle::core_opaque());
        assert!(
            host.services()
                .get::<WindowEffectsDescriptorHandle>()
                .is_none()
        );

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
        let handle = host
            .services()
            .get::<WindowEffectsDescriptorHandle>()
            .expect("descriptor service registered on activate");
        assert!(handle.snapshot().active);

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
                shader_preset: VisualShaderPreset::SoftBloom,
                shader_intensity: 0.60,
                ..WindowEffectsConfig::default()
            }
            .to_toml(),
        );

        ui.decorate_surface(&mut style);
        assert_eq!(style.backdrop_mode, BackdropMode::Acrylic);
        assert!((style.window_opacity - 0.79).abs() < 1e-5);
        assert_eq!(style.terminal_padding, 16.0);
        assert!(!style.focus_glow);
        assert_eq!(
            handle.snapshot().shader.preset,
            VisualShaderPreset::SoftBloom
        );

        // Settings tab metadata.
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_ACRYLIC);

        // Deactivate purges commands, service, and stops decorating surface.
        host.deactivate_plugin(&id).unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_BACKDROP))
                .is_none()
        );
        assert!(
            host.services()
                .get::<WindowEffectsDescriptorHandle>()
                .is_none()
        );
        let mut opaque_again = SurfaceStyle::core_opaque();
        ui.decorate_surface(&mut opaque_again);
        assert_eq!(opaque_again, SurfaceStyle::core_opaque());
    }

    #[test]
    fn i18n_bundles_register_and_have_en_zh_parity() {
        let en_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let zh_keys: std::collections::BTreeSet<String> = i18n::BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(en_keys, zh_keys);

        let cmd_en: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_EN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let cmd_zh: std::collections::BTreeSet<String> = i18n::CMD_BUNDLE_ZH_CN
            .collect_entries()
            .into_iter()
            .map(|(k, _)| k)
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

    impl gpui_kit::Render for WindowEffectsRenderHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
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
                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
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
                viewport_size: gpui_kit::size(px(1024.0), px(720.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_ACRYLIC),
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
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

    #[gpui_kit::test]
    fn migrated_window_effects_popover_and_tab_render_cleanly_across_modes_and_policies(
        cx: &mut gpui_kit::TestAppContext,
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
            let window = cx.open_window(gpui_kit::size(px(1024.0), px(720.0)), move |_, _| {
                WindowEffectsRenderHarness {
                    config: WindowEffectsConfig {
                        backdrop_mode: BackdropMode::Acrylic,
                        window_opacity: 0.50, // triggers low-legibility warning banner
                        chrome_opacity: 0.72,
                        terminal_padding: 16.0,
                        focus_glow: true,
                        dim_unfocused_panes: true,
                        blur_radius: 24.0,
                        background_image_path: Some(PathBuf::from("/tmp/bg.png")),
                        background_fit: BackgroundFitMode::Cover,
                        background_opacity: 0.45,
                        background_blur: 8.0,
                        background_tint: Some("#0B0E14".to_string()),
                        background_tint_opacity: 0.30,
                        shader_preset: VisualShaderPreset::SubtleCrt,
                        shader_intensity: 0.40,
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
                    v.config.shader_preset = VisualShaderPreset::SoftBloom;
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
                    v.config.shader_preset = VisualShaderPreset::None;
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

    #[gpui_kit::test]
    fn set_backdrop_mode_does_not_emit_redundant_refresh_window_surface(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;

        struct DummyWin;
        impl gpui_kit::Render for DummyWin {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                div()
            }
        }

        let (_, mut ui) = create_plugin();
        let win = cx.open_window(gpui_kit::size(px(320.0), px(200.0)), |_, _| DummyWin);
        cx.update_window(win.into(), |_, window, cx| {
            let act_actions = ui.on_activate(None, Path::new("/tmp"), window, cx);
            assert!(
                act_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
            );
            assert!(
                !act_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::RefreshWindowSurface)),
                "on_activate must not emit redundant RefreshWindowSurface alongside NotifyAppearanceChanged"
            );

            let msg_actions = ui.handle_message(
                Box::new(WindowEffectsMessage::SetBackdropMode(
                    BackdropMode::Transparent,
                )),
                window,
                cx,
            );
            assert!(
                msg_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
            );
            assert!(
                !msg_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::RefreshWindowSurface)),
                "SetBackdropMode must not emit redundant RefreshWindowSurface"
            );

            // Setting the same backdrop mode again is a no-op.
            let noop = ui.handle_message(
                Box::new(WindowEffectsMessage::SetBackdropMode(
                    BackdropMode::Transparent,
                )),
                window,
                cx,
            );
            assert_eq!(noop.len(), 0);
        })
        .unwrap();
    }

    #[test]
    fn window_effects_sub_menus_overview_search_anchors_and_focus_gating() {
        let mut ui = WindowEffectsUiPlugin {
            shared: Arc::new(RwLock::new(WindowEffectsState::default())),
            wallpaper_path_edit: TextEditState::default(),
            wallpaper_path_focused: false,
            wallpaper_tint_edit: TextEditState::default(),
            wallpaper_tint_focused: false,
            wallpaper_tint_invalid: false,
        };

        let theme = Arc::new(pawsh_ui::ResolvedTheme::core_default());
        let motion = MotionPolicy::instant();
        let i18n = pawsh_core::I18nRegistry::new().snapshot();
        let term_cfg = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let mut view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(px(1024.0), px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_ACRYLIC),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(ui.settings_tab_description(TAB_ACRYLIC, &view).is_some());
        let subs = ui.settings_sub_sections(TAB_ACRYLIC, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["backdrop", "panes", "wallpaper", "shaders"]);

        assert!(
            ui.render_settings_overview_header(TAB_ACRYLIC, &view, &sink)
                .is_some()
        );
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_ACRYLIC, id, &view, &sink)
                    .is_some()
            );
        }
        assert!(
            ui.render_settings_sub_section(TAB_ACRYLIC, "unknown", &view, &sink)
                .is_none()
        );
        assert!(ui.render_settings_tab(TAB_ACRYLIC, &view, &sink).is_some());

        for item in ui.settings_search_items(&view) {
            let anchor = item
                .anchor_id
                .as_deref()
                .expect("window effects search item must specify anchor");
            assert!(ids.contains(&anchor), "unknown anchor `{anchor}`");
        }

        ui.wallpaper_path_focused = true;
        view.active_settings_sub_section = Some("wallpaper");
        assert!(ui.wants_input(&view));
        view.active_settings_sub_section = Some("backdrop");
        assert!(!ui.wants_input(&view));

        ui.clear_settings_input_focus();
        assert!(!ui.wallpaper_path_focused);
        assert!(!ui.wallpaper_tint_focused);
        view.active_settings_sub_section = None;
        assert!(!ui.wants_input(&view));
    }
}
