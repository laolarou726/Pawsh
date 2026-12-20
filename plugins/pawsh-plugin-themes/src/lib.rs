//! Toggleable Curated Themes Catalog, Custom `themes/*.toml` Persistence, and Live Theme &
//! Color Studio plugin (`pawsh.themes`).
//!
//! Contributes:
//! - All 8 curated built-in themes (`Pawsh Obsidian`, `Tokyo Night`, `Catppuccin Mocha`,
//!   `Catppuccin Latte`, `Dracula`, `Nord`, `Rosé Pine`, `Gruvbox Dark`)
//! - Lazy `themes/*.toml` custom theme persistence (loaded ONLY on `activate()`, cleared on `deactivate()`)
//! - `Themes` & `Colors` Preferences tabs (2-col preset grid, filter, duplicate/reset, TOML/JSON
//!   clipboard export & import, 32-slot Hex/RGB/HSL live editor, harmony swatches, WCAG AA/AAA pills)
//! - Quick Theme Switcher Z4 popover (`Cmd+Alt+T` / `Ctrl+Alt+T`) & status bar active theme pill
//! - `--theme <id>` startup CLI flag
//! - `provide_theme_palette()` (falls back to `ThemePalette::core_default()` when disabled)

pub mod builtins;
pub mod color_math;
pub mod colors_tab;
pub mod popover;
pub mod registry;
pub mod state;
pub mod themes_tab;

pub use builtins::{
    BUILTIN_THEME_IDS, all_builtins, builtin_theme, catppuccin_latte, catppuccin_mocha, dracula,
    gruvbox_dark, is_builtin_id, nord, pawsh_obsidian, rose_pine, tokyo_night,
};
pub use color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb,
    parse_hex_lenient, rgb_to_hsl, wcag_grade,
};
pub use registry::{ThemeError, ThemeRegistry};
pub use state::{
    ColorSliderMode, ColorSlotId, DEFAULT_THEME_ID, HexInputOutcome, ThemeFilter, ThemesConfig,
    ThemesMessage, ThemesSharedState, ThemesUiState,
};

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, rgba,
};
use pawsh_core::{PluginId, RgbColor, ThemePalette};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, HostEvent, KeybindingSpec, OverlayId, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::{GlassTokens, HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Themes plugin.
pub const PLUGIN_ID: &str = "pawsh.themes";

/// Command ID toggling the Quick Theme Switcher popover (`Cmd+Alt+T` / `Ctrl+Alt+T`).
pub const CMD_TOGGLE_THEME_SWITCHER: &str = "pawsh.themes.toggle_switcher";

/// Command ID cycling to the next theme in the catalog.
pub const CMD_CYCLE_NEXT_THEME: &str = "pawsh.themes.next_theme";

/// Command ID opening Preferences directly on the `Themes` tab.
pub const CMD_OPEN_THEMES_SETTINGS: &str = "pawsh.themes.open_settings";

/// Command ID opening Preferences directly on the `Colors` tab.
pub const CMD_OPEN_COLORS_SETTINGS: &str = "pawsh.themes.open_colors";

/// Overlay ID for the Quick Theme Switcher floating popover.
pub const OVERLAY_THEME_POPOVER: &str = "pawsh.themes.popover";

/// Settings tab slug for the `Themes` catalog tab.
pub const TAB_THEMES: &str = "themes";

/// Settings tab slug for the 32-slot `Colors` live editor tab.
pub const TAB_COLORS: &str = "colors";

/// Convenience helper resolving `<config_root>/themes`.
pub fn default_themes_dir(config_root: &Path) -> PathBuf {
    config_root.join("themes")
}

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::COMMANDS
        | PluginCapabilities::KEYBINDINGS
        | PluginCapabilities::STATUS_BAR_UI
        | PluginCapabilities::OVERLAY_UI
        | PluginCapabilities::SETTINGS_UI
        | PluginCapabilities::THEME_PROVIDER
        | PluginCapabilities::CONFIG_STORAGE
        | PluginCapabilities::CLI_FLAGS
        | PluginCapabilities::FILESYSTEM_READ
}

/// Creates a paired `(Box<dyn PawshPlugin>, Box<dyn UiPlugin>)` for `pawsh.themes`
/// backed by shared `Arc<RwLock<ThemesSharedState>>`.
///
/// Disk themes under `themes_dir` are loaded lazily ONLY on `activate()` and cleared on `deactivate()`.
pub fn create_plugin(themes_dir: PathBuf) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(ThemesSharedState::new(themes_dir)));
    (
        Box::new(ThemesPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(ThemesUiPlugin {
            shared,
            ui: ThemesUiState::default(),
        }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, CLI flags, commands, and lazy theme catalog loading.
pub struct ThemesPlugin {
    shared: Arc<RwLock<ThemesSharedState>>,
}

impl PawshPlugin for ThemesPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Themes & Color Studio",
            version: env!("CARGO_PKG_VERSION"),
            description: "8 curated built-in themes, custom themes/*.toml persistence, Quick Theme Switcher, and 32-slot live color editor.",
            author: "Pawsh",
            category: PluginCategory::Appearance,
            capabilities: plugin_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_cli_flag(
            "--theme",
            true,
            "Override active theme (e.g. pawsh-obsidian, tokyo-night, catppuccin-latte, dracula, nord)",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(ctx.raw_config(), Some(ctx.config_root()));
        }
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_THEME_SWITCHER,
                PLUGIN_ID,
                "Toggle Theme Switcher",
            )
            .with_description("Open the Quick Theme Switcher popover")
            .with_category("Appearance")
            .with_icon(IconName::Palette.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-t", "ctrl-alt-t"))
            .with_shortcut_hints("⌘⌥T", "Ctrl+Alt+T"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_CYCLE_NEXT_THEME, PLUGIN_ID, "Cycle Next Theme")
                .with_description("Switch to the next theme in your catalog")
                .with_category("Appearance")
                .with_icon(IconName::Palette.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_THEMES_SETTINGS, PLUGIN_ID, "Open Themes Settings")
                .with_description("Open Preferences to the curated Themes catalog")
                .with_category("Appearance")
                .with_icon(IconName::Palette.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_COLORS_SETTINGS,
                PLUGIN_ID,
                "Customize Theme Colors",
            )
            .with_description("Open the 32-slot Hex/RGB/HSL Live Color Studio")
            .with_category("Appearance")
            .with_icon(IconName::Sliders.asset_path()),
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
        let cfg = ThemesConfig::from_toml(Some(config));
        if let Ok(mut guard) = self.shared.write()
            && guard.active
            && let Some(found) = guard.registry.find_flexible(&cfg.active_theme)
        {
            guard.active_theme_id = found.id.clone();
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

/// GPUI 0.3 UI companion plugin for `pawsh.themes`.
pub struct ThemesUiPlugin {
    shared: Arc<RwLock<ThemesSharedState>>,
    ui: ThemesUiState,
}

impl ThemesUiPlugin {
    fn save_config_action(config: toml::Value) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config,
        }
    }

    fn apply_live_color(&mut self, slot: ColorSlotId, color: RgbColor) -> Vec<HostAction> {
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }
        let active_id = guard.active_theme_id.clone();
        let Some(mut updated) = guard.registry.get(&active_id).cloned() else {
            return Vec::new();
        };
        slot.apply_to(&mut updated, color);
        guard.registry.upsert_custom(updated);
        guard.persist_registry();
        let cfg = guard.config_toml();
        drop(guard);

        self.ui.record_color_applied(slot, color);
        vec![
            Self::save_config_action(cfg),
            HostAction::NotifyAppearanceChanged,
            HostAction::NotifyPluginUi,
        ]
    }

    fn import_theme_text(&mut self, raw: &str) -> Vec<HostAction> {
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }
        match guard.registry.import_theme_str(raw) {
            Ok(imported) => {
                guard.active_theme_id = imported.id.clone();
                guard.persist_registry();
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.sync_selected_slot(&imported, true);
                self.ui
                    .set_toast(format!("Imported theme '{}'", imported.name), false);
                vec![
                    Self::save_config_action(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            Err(err) => {
                drop(guard);
                self.ui.set_toast(format!("Import failed: {err}"), true);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn sync_ui_from_active(&mut self, reset_original: bool) {
        if let Ok(guard) = self.shared.read()
            && let Some(palette) = guard.active_palette()
        {
            self.ui.sync_selected_slot(&palette, reset_original);
        }
    }
}

impl UiPlugin for ThemesUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn priority(&self) -> i32 {
        40
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write()
            && !guard.active
        {
            guard.activate_with(config, Some(config_root));
        }
        self.sync_ui_from_active(true);
        vec![
            HostAction::NotifyAppearanceChanged,
            HostAction::RefreshWindowSurface,
        ]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui.hex_focused = false;
        self.ui.clear_toast();
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        vec![
            HostAction::ClosePopover,
            HostAction::NotifyAppearanceChanged,
            HostAction::RefreshWindowSurface,
        ]
    }

    fn provide_theme_palette(&self) -> Option<ThemePalette> {
        self.shared.read().ok().and_then(|g| g.active_palette())
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![
            SettingsTabDescriptor {
                id: TAB_THEMES.to_string(),
                owner: PluginId::from(PLUGIN_ID),
                label: "Themes".to_string(),
                icon_path: Some(IconName::Palette.asset_path().to_string()),
                priority: 10,
            },
            SettingsTabDescriptor {
                id: TAB_COLORS.to_string(),
                owner: PluginId::from(PLUGIN_ID),
                label: "Colors".to_string(),
                icon_path: Some(IconName::Sliders.asset_path().to_string()),
                priority: 20,
            },
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        match tab_id {
            TAB_THEMES => {
                let guard = self.shared.read().ok()?;
                if !guard.active {
                    return None;
                }
                Some(themes_tab::render_themes_tab(
                    &self.ui,
                    &guard.registry,
                    &guard.active_theme_id,
                    view.theme.as_ref(),
                    sink,
                ))
            }
            TAB_COLORS => {
                let guard = self.shared.read().ok()?;
                if !guard.active {
                    return None;
                }
                drop(guard);
                Some(colors_tab::render_colors_tab(&self.ui, view, sink))
            }
            _ => None,
        }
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
        let Some(palette) = guard.active_palette() else {
            return Vec::new();
        };
        let theme_name = palette.name;
        drop(guard);

        let theme = view.theme.as_ref();
        let glass = GlassTokens::from_theme(theme);
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_THEME_POPOVER);
        let hover_bg = glass.control_hover_bg;
        let hover_fg = theme.text;
        let sink_click = Rc::clone(sink);

        vec![
            div()
                .id("statusbar-theme-popover")
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(if popover_open {
                    glass.control_active_bg
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(11.0))
                .text_color(if popover_open {
                    theme.text
                } else {
                    theme.text_muted
                })
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .on_click(move |_ev, window, cx| {
                    sink_click(
                        HostAction::TogglePopover(OverlayId::from(OVERLAY_THEME_POPOVER)),
                        window,
                        cx,
                    );
                })
                .child(div().w(px(6.5)).h(px(6.5)).rounded_full().bg(theme.accent))
                .child(theme_name)
                .into_any_element(),
        ]
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_THEME_POPOVER {
            return None;
        }
        let guard = self.shared.read().ok()?;
        if !guard.active {
            return None;
        }
        Some(popover::render_theme_popover(
            &guard.registry,
            &guard.active_theme_id,
            view,
            sink,
        ))
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let HostEvent::CliFlag { flag, value } = event {
            let applied = self
                .shared
                .write()
                .ok()
                .is_some_and(|mut g| g.apply_cli_flag(flag, value.as_deref()));
            if applied {
                self.sync_ui_from_active(true);
                return vec![
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                ];
            }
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
            CMD_TOGGLE_THEME_SWITCHER => {
                vec![HostAction::TogglePopover(OverlayId::from(
                    OVERLAY_THEME_POPOVER,
                ))]
            }
            CMD_CYCLE_NEXT_THEME => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let Some(next) = guard.step_theme(1) else {
                    return Vec::new();
                };
                let cfg = guard.config_toml();
                drop(guard);
                self.ui.sync_selected_slot(&next, true);
                vec![
                    Self::save_config_action(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                ]
            }
            CMD_OPEN_THEMES_SETTINGS => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_THEMES.to_string()),
                ]
            }
            CMD_OPEN_COLORS_SETTINGS => {
                self.sync_ui_from_active(true);
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_COLORS.to_string()),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<ThemesMessage>() else {
            return Vec::new();
        };
        match *action {
            ThemesMessage::SetThemeFilter(filter) => {
                self.ui.theme_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::ClearToast => {
                self.ui.clear_toast();
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::OpenColorsTab => {
                self.ui.hex_focused = false;
                self.sync_ui_from_active(true);
                vec![
                    HostAction::ClosePopover,
                    HostAction::OpenSettingsTab(TAB_COLORS.to_string()),
                ]
            }
            ThemesMessage::SelectColorSlot(slot) => {
                self.ui.selected_slot = slot;
                self.ui.hex_focused = false;
                self.sync_ui_from_active(true);
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetColorSliderMode(mode) => {
                self.ui.slider_mode = mode;
                self.sync_ui_from_active(false);
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetHexFocus(focused) => {
                self.ui.hex_focused = focused;
                if !focused {
                    self.sync_ui_from_active(false);
                }
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetThemeColor { slot, color } => self.apply_live_color(slot, color),
            ThemesMessage::SelectTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let Some(selected) = guard.select_theme(&theme_id) else {
                    return Vec::new();
                };
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                self.ui.sync_selected_slot(&selected, true);
                self.ui.clear_toast();
                vec![
                    HostAction::ClosePopover,
                    Self::save_config_action(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::DuplicateTheme(source_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let Some(cloned) = guard.registry.duplicate_theme(&source_id, "") else {
                    return Vec::new();
                };
                guard.active_theme_id = cloned.id.clone();
                guard.persist_registry();
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                self.ui.sync_selected_slot(&cloned, true);
                self.ui
                    .set_toast(format!("Created custom theme '{}'", cloned.name), false);
                vec![
                    Self::save_config_action(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::OpenSettingsTab(TAB_COLORS.to_string()),
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::ResetTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                if let Some(restored) = guard.registry.reset_to_builtin(&theme_id) {
                    guard.persist_registry();
                    let cfg = guard.config_toml();
                    drop(guard);

                    self.ui.hex_focused = false;
                    self.ui.sync_selected_slot(&restored, true);
                    self.ui.set_toast(
                        format!("Reset '{}' to built-in defaults", restored.name),
                        false,
                    );
                    vec![
                        Self::save_config_action(cfg),
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                        HostAction::NotifyPluginUi,
                    ]
                } else if guard.registry.delete_custom(&theme_id) {
                    guard.active_theme_id = DEFAULT_THEME_ID.to_string();
                    guard.persist_registry();
                    let fallback = guard.registry.get_or_default(DEFAULT_THEME_ID);
                    let cfg = guard.config_toml();
                    drop(guard);

                    self.ui.hex_focused = false;
                    self.ui.sync_selected_slot(&fallback, true);
                    self.ui.set_toast("Deleted custom theme", false);
                    vec![
                        Self::save_config_action(cfg),
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    Vec::new()
                }
            }
            ThemesMessage::ExportActiveThemeToml => {
                let Ok(guard) = self.shared.read() else {
                    return Vec::new();
                };
                let name = guard.registry.get_or_default(&guard.active_theme_id).name;
                match guard.registry.export_theme_toml(&guard.active_theme_id) {
                    Ok(toml_str) => {
                        drop(guard);
                        self.ui.set_toast(format!("Copied '{name}' TOML"), false);
                        vec![
                            HostAction::WriteClipboard(toml_str),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        drop(guard);
                        self.ui.set_toast(format!("Export failed: {err}"), true);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            ThemesMessage::ExportActiveThemeJson => {
                let Ok(guard) = self.shared.read() else {
                    return Vec::new();
                };
                let name = guard.registry.get_or_default(&guard.active_theme_id).name;
                match guard.registry.export_theme_json(&guard.active_theme_id) {
                    Ok(json_str) => {
                        drop(guard);
                        self.ui.set_toast(format!("Copied '{name}' JSON"), false);
                        vec![
                            HostAction::WriteClipboard(json_str),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        drop(guard);
                        self.ui.set_toast(format!("Export failed: {err}"), true);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            ThemesMessage::ImportThemeFromClipboard => {
                let maybe_text = cx.read_from_clipboard().and_then(|item| item.text());
                match maybe_text {
                    Some(raw) if !raw.trim().is_empty() => self.import_theme_text(&raw),
                    _ => {
                        self.ui.set_toast(
                            "Clipboard is empty — copy TOML or JSON theme first",
                            true,
                        );
                        vec![HostAction::NotifyPluginUi]
                    }
                }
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
        // 1. Quick Theme Switcher popover navigation (`Up`/`Down`, `Enter`/`Escape`)
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_THEME_POPOVER);
        if popover_open {
            match keystroke.key.as_str() {
                "escape" | "enter" => return Some(vec![HostAction::ClosePopover]),
                "down" | "up" => {
                    let delta = if keystroke.key.as_str() == "down" {
                        1
                    } else {
                        -1
                    };
                    let Ok(mut guard) = self.shared.write() else {
                        return Some(Vec::new());
                    };
                    let Some(next) = guard.step_theme(delta) else {
                        return Some(Vec::new());
                    };
                    let cfg = guard.config_toml();
                    drop(guard);
                    self.ui.sync_selected_slot(&next, true);
                    return Some(vec![
                        Self::save_config_action(cfg),
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                    ]);
                }
                _ => {}
            }
        }

        // 2. Inline Hex color input while Settings -> Colors tab is open and focused
        if view.settings_open && view.active_settings_tab == Some(TAB_COLORS) && self.ui.hex_focused
        {
            return match self.ui.handle_hex_key(keystroke) {
                HexInputOutcome::Ignored => None,
                HexInputOutcome::UpdatedUi => Some(vec![HostAction::NotifyPluginUi]),
                HexInputOutcome::ApplyColor { slot, color } => {
                    Some(self.apply_live_color(slot, color))
                }
            };
        }

        None
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !view.settings_open {
            return None;
        }
        match view.active_settings_tab {
            Some(TAB_COLORS) if self.ui.hex_focused => match self.ui.handle_hex_paste(text) {
                HexInputOutcome::Ignored => None,
                HexInputOutcome::UpdatedUi => Some(vec![HostAction::NotifyPluginUi]),
                HexInputOutcome::ApplyColor { slot, color } => {
                    Some(self.apply_live_color(slot, color))
                }
            },
            Some(TAB_THEMES) => {
                // Only intercept clipboard paste on Themes tab when text parses as a valid theme.
                if ThemeRegistry::parse_theme_str(text).is_ok() {
                    Some(self.import_theme_text(text))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::PluginsConfig;
    use pawsh_core::ThemeColorSlot;
    use pawsh_plugin_api::PluginHost;
    use tempfile::TempDir;

    #[test]
    fn lazy_disk_load_only_on_activate_and_cleared_on_deactivate() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");

        // Pre-populate a custom theme file on disk before plugin creation.
        let mut seed_reg = ThemeRegistry::with_builtins();
        let custom = seed_reg
            .duplicate_theme("nord", "Polar Aurora")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x00F5D4));
        ThemeRegistry::save_custom_theme(&themes_dir, &custom).unwrap();

        let (domain, ui) = create_plugin(themes_dir.clone());
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        // CLI flag `--theme` registered during init().
        assert!(host.cli_flags().iter().any(|f| f.flag == "--theme"));

        // Before activate(): NO themes loaded from disk and provide_theme_palette() is None!
        assert!(ui.provide_theme_palette().is_none());

        // Activate with persisted `active_theme = "polar-aurora"`.
        let mut cfg = PluginsConfig::default();
        cfg.set_raw(
            PLUGIN_ID,
            ThemesConfig {
                active_theme: "polar-aurora".to_string(),
            }
            .to_toml(),
        );
        host.activate_configured(&cfg, dir.path());
        assert!(host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_THEME_SWITCHER))
                .is_some()
        );

        let provided = ui
            .provide_theme_palette()
            .expect("active theme palette should be provided");
        assert_eq!(provided.id, "polar-aurora");
        assert_eq!(provided.colors.accent, RgbColor::from_u32(0x00F5D4));

        // Settings tabs metadata (`themes` and `colors`).
        let tab_ids: Vec<String> = ui.settings_tabs().into_iter().map(|t| t.id).collect();
        assert_eq!(tab_ids, vec![TAB_THEMES, TAB_COLORS]);

        // Deactivate purges commands and clears loaded themes from memory.
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_THEME_SWITCHER))
                .is_none()
        );
        assert!(ui.provide_theme_palette().is_none());
    }

    #[test]
    fn cli_theme_override_and_step_theme_work() {
        let dir = TempDir::new().unwrap();
        let mut shared = ThemesSharedState::new(dir.path().join("themes"));

        assert!(shared.apply_cli_flag("--theme", Some("Catppuccin Latte")));
        shared.activate_with(None, Some(dir.path()));
        let active = shared.active_palette().unwrap();
        assert_eq!(active.id, "catppuccin-latte");
        assert!(active.is_light);

        // Stepping forward wraps cleanly across the 8 curated built-ins.
        let next = shared.step_theme(1).unwrap();
        assert_eq!(next.id, "dracula");
        let prev = shared.step_theme(-1).unwrap();
        assert_eq!(prev.id, "catppuccin-latte");

        shared.deactivate();
        assert!(shared.registry.is_empty());
        assert!(shared.active_palette().is_none());
    }

    #[test]
    fn live_color_edit_persists_modified_builtin_and_reloads() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");
        let shared = Arc::new(RwLock::new(ThemesSharedState::new(themes_dir.clone())));
        shared.write().unwrap().activate_with(None, Some(dir.path()));

        let mut ui = ThemesUiPlugin {
            shared: Arc::clone(&shared),
            ui: ThemesUiState::default(),
        };

        let neon = RgbColor::from_u32(0xFF00AA);
        let actions = ui.apply_live_color(ColorSlotId::Accent, neon);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(themes_dir.join("pawsh-obsidian.toml").exists());

        // Reloading from disk into a fresh state preserves the live color edit.
        let mut reloaded = ThemesSharedState::new(themes_dir);
        reloaded.activate_with(None, Some(dir.path()));
        assert_eq!(reloaded.active_palette().unwrap().colors.accent, neon);
    }

    #[test]
    fn paste_import_and_export_roundtrip() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");
        let shared = Arc::new(RwLock::new(ThemesSharedState::new(themes_dir.clone())));
        shared.write().unwrap().activate_with(None, Some(dir.path()));

        let json_payload = {
            let mut reg = ThemeRegistry::with_builtins();
            let custom = reg
                .duplicate_theme("tokyo-night", "Cyber Mint")
                .unwrap()
                .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x00FFAA));
            reg.upsert_custom(custom.clone());
            reg.export_theme_json(&custom.id).unwrap()
        };

        let mut ui = ThemesUiPlugin {
            shared: Arc::clone(&shared),
            ui: ThemesUiState::default(),
        };
        let actions = ui.import_theme_text(&json_payload);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        let palette = ui.provide_theme_palette().unwrap();
        assert_eq!(palette.id, "cyber-mint");
        assert_eq!(palette.colors.accent, RgbColor::from_u32(0x00FFAA));
        assert!(themes_dir.join("cyber-mint.toml").exists());
    }
}
