//! Toggleable Curated Themes Catalog, Custom `themes/*.toml` Persistence, and Live Theme &
//! Color Studio plugin (`pawsh.themes`).
//!
//! Contributes:
//! - All 14 curated built-in themes (`Pawsh Obsidian`, `Pawsh Porcelain`, `Tokyo Night`,
//!   `Tokyo Night Day`, `Catppuccin Mocha`, `Catppuccin Latte`, `Dracula`, `Nord`,
//!   `Rosé Pine`, `Gruvbox Dark`, `Pawsh High Contrast Dark`, `Pawsh High Contrast Light`,
//!   `Pawsh High Contrast Amber`, `Pawsh High Contrast Desert`)
//! - Lazy `themes/*.toml` custom theme persistence (loaded ONLY on `activate()`, cleared on `deactivate()`)
//! - `Themes` & `Colors` Preferences tabs (2-col preset grid, filter, duplicate/reset, TOML/JSON
//!   clipboard export & import, 32-slot Hex/RGB/HSL live editor, harmony swatches, WCAG AA/AAA pills)
//! - Quick Theme Switcher Z4 popover (`Cmd+Alt+T` / `Ctrl+Alt+T`) & status bar active theme pill
//! - `--theme <id>` startup CLI flag
//! - `provide_theme_palette()` (falls back to `ThemePalette::core_default()` when disabled)

use pawsh_ui::ui_rem;
pub mod builtins;
pub mod color_math;
pub mod colors_tab;
pub mod i18n;
pub mod importers;
pub mod popover;
pub mod registry;
pub mod state;
pub mod themes_tab;

pub use builtins::{
    BUILTIN_THEME_IDS, all_builtins, builtin_theme, catppuccin_latte, catppuccin_mocha, dracula,
    gruvbox_dark, is_builtin_id, nord, pawsh_hc_amber, pawsh_hc_dark, pawsh_hc_desert,
    pawsh_hc_light, pawsh_obsidian, pawsh_porcelain, rose_pine, tokyo_night, tokyo_night_day,
};
pub use color_math::{
    HslColor, contrasting_label_rgb, curated_swatches, hsl_to_rgb, parse_hex_lenient, rgb_to_hsl,
};
pub use importers::{
    ContrastWarningKind, ThemeImportFormat, ThemeImportReport, WCAG_AA_MIN_RATIO,
    detect_theme_format, ensure_wcag_contrast, parse_community_color, parse_theme_with_report,
};
pub use registry::{ThemeError, ThemeRegistry};
pub use state::{
    ColorSliderMode, ColorSlotId, DEFAULT_DARK_THEME_ID, DEFAULT_HC_DARK_THEME_ID,
    DEFAULT_HC_LIGHT_THEME_ID, DEFAULT_LIGHT_THEME_ID, DEFAULT_THEME_ID, HexInputOutcome,
    ThemeFilter, ThemeImportFeedback, ThemesConfig, ThemesMessage, ThemesSharedState,
    ThemesUiState,
};

use crate::i18n::ThemesKey;
use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, rgba,
};
use pawsh_core::{CoreKey, PluginId, RgbColor, SystemHighContrast, ThemePalette, ThemeTone};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsSubSectionDescriptor, SettingsTabDescriptor, StatusAlign, ThemeCatalogEntry,
    ThemeCatalogProvider,
};
use pawsh_ui::components::{StatusDot, TooltipView, VirtualScrollHandle};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Themes plugin.
pub const PLUGIN_ID: &str = "pawsh.themes";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Command ID toggling the Quick Theme Switcher popover (`Cmd+Alt+T` / `Ctrl+Alt+T`).
pub const CMD_TOGGLE_THEME_SWITCHER: &str = "pawsh.themes.toggle_switcher";

/// Command ID cycling to the next theme in the catalog.
pub const CMD_CYCLE_NEXT_THEME: &str = "pawsh.themes.next_theme";

/// Command ID toggling Follow-System Light/Dark auto-switching.
pub const CMD_TOGGLE_FOLLOW_SYSTEM: &str = "pawsh.themes.toggle_follow_system";

/// Command ID toggling Use System Accent Color synchronization.
pub const CMD_TOGGLE_SYSTEM_ACCENT: &str = "themes.toggle_system_accent";

/// Command ID toggling automatic OS High Contrast theme switching.
pub const CMD_TOGGLE_AUTO_HIGH_CONTRAST: &str = "pawsh.themes.toggle_auto_high_contrast";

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
        | PluginCapabilities::SESSION_HOOKS
        | PluginCapabilities::CONFIG_STORAGE
        | PluginCapabilities::CLI_FLAGS
        | PluginCapabilities::FILESYSTEM_READ
        | PluginCapabilities::SERVICES
}

struct ThemesCatalogService(Arc<RwLock<ThemesSharedState>>);

impl ThemeCatalogProvider for ThemesCatalogService {
    fn list_themes(&self) -> Vec<ThemeCatalogEntry> {
        let Ok(guard) = self.0.read() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }
        guard
            .registry
            .list()
            .into_iter()
            .map(|p| ThemeCatalogEntry {
                id: p.id.clone(),
                name: p.name.clone(),
                is_light: p.is_light,
                high_contrast: p.high_contrast,
                bg: p.colors.term_bg,
                fg: p.colors.term_fg,
                accent: p.colors.accent,
            })
            .collect()
    }

    fn resolve_theme(&self, id_or_name: &str) -> Option<ThemePalette> {
        let guard = self.0.read().ok()?;
        if !guard.active {
            return None;
        }
        guard.registry.find_flexible(id_or_name).cloned()
    }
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
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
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
            description: "14 curated built-in themes (including 4 WCAG AAA high-contrast palettes), custom themes/*.toml persistence, Quick Theme Switcher, and 32-slot live color editor.",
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
            "--theme",
            true,
            "Override active theme (e.g. pawsh-obsidian, pawsh-porcelain, tokyo-night, catppuccin-latte, dracula, nord)",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(ctx.raw_config(), Some(ctx.config_root()));
        }
        let catalog_svc: Arc<dyn ThemeCatalogProvider> =
            Arc::new(ThemesCatalogService(Arc::clone(&self.shared)));
        ctx.register_service::<Arc<dyn ThemeCatalogProvider>>(Arc::new(catalog_svc))?;
        ctx.subscribe_hooks(
            HookFlags::ON_SYSTEM_APPEARANCE_CHANGED | HookFlags::ON_LOCALE_CHANGED,
        )?;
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
            CommandSpec::new(
                CMD_TOGGLE_FOLLOW_SYSTEM,
                PLUGIN_ID,
                "Toggle Follow System Appearance",
            )
            .with_description("Automatically switch between Light and Dark themes with the OS")
            .with_category("Appearance")
            .with_icon(IconName::SunMoon.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_SYSTEM_ACCENT,
                PLUGIN_ID,
                "Toggle System Accent Color",
            )
            .with_description(
                "Use the operating system accent color for UI highlights and controls",
            )
            .with_category("Appearance")
            .with_icon(IconName::Palette.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_AUTO_HIGH_CONTRAST,
                PLUGIN_ID,
                "Toggle Auto High Contrast Theme",
            )
            .with_description(
                "Automatically switch to a high-contrast theme when OS High Contrast is active",
            )
            .with_category("Appearance")
            .with_icon(IconName::SunMoon.asset_path()),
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
            .with_icon(IconName::Pipette.asset_path()),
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
        {
            if let Ok(reloaded) = ThemeRegistry::load_from_dir(&guard.themes_dir) {
                guard.registry = reloaded;
            }
            guard.follow_system = cfg.follow_system;
            guard.use_system_accent = cfg.use_system_accent;
            guard.auto_high_contrast = cfg.auto_high_contrast;
            if let Some(id) = guard
                .registry
                .find_flexible(&cfg.light_theme_id)
                .map(|t| t.id.clone())
            {
                guard.light_theme_id = id;
            }
            if let Some(id) = guard
                .registry
                .find_flexible(&cfg.dark_theme_id)
                .map(|t| t.id.clone())
            {
                guard.dark_theme_id = id;
            }
            if let Some(id) = guard
                .registry
                .find_flexible(&cfg.high_contrast_dark_theme_id)
                .map(|t| t.id.clone())
            {
                guard.high_contrast_dark_theme_id = id;
            }
            if let Some(id) = guard
                .registry
                .find_flexible(&cfg.high_contrast_light_theme_id)
                .map(|t| t.id.clone())
            {
                guard.high_contrast_light_theme_id = id;
            }
            if let Some(id) = guard
                .registry
                .find_flexible(&cfg.active_theme)
                .map(|t| t.id.clone())
            {
                guard.active_theme_id = id;
            }
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::CliFlag { flag, value } => {
                if let Ok(mut guard) = self.shared.write()
                    && guard.apply_cli_flag(flag, value.as_deref())
                {
                    return vec![
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                    ];
                }
            }
            HostEvent::SystemAppearanceChanged { tone } => {
                if let Ok(mut guard) = self.shared.write() {
                    let changed = guard.system_tone != *tone;
                    guard.system_tone = *tone;
                    if guard.active && guard.follow_system && changed {
                        return vec![
                            HostAction::NotifyAppearanceChanged,
                            HostAction::RefreshWindowSurface,
                            HostAction::NotifyPluginUi,
                        ];
                    }
                }
            }
            HostEvent::SystemAccentChanged { accent } => {
                if let Ok(mut guard) = self.shared.write() {
                    let changed = guard.system_accent != *accent;
                    guard.system_accent = *accent;
                    if guard.active && changed {
                        if guard.use_system_accent {
                            return vec![
                                HostAction::NotifyAppearanceChanged,
                                HostAction::NotifyPluginUi,
                            ];
                        }
                        return vec![HostAction::NotifyPluginUi];
                    }
                }
            }
            HostEvent::SystemHighContrastChanged { state } => {
                if let Ok(mut guard) = self.shared.write() {
                    let changed = guard.system_high_contrast != *state;
                    guard.system_high_contrast = *state;
                    if guard.active && changed {
                        if guard.auto_high_contrast {
                            return vec![
                                HostAction::NotifyAppearanceChanged,
                                HostAction::RefreshWindowSurface,
                                HostAction::NotifyPluginUi,
                            ];
                        }
                        return vec![HostAction::NotifyPluginUi];
                    }
                }
            }
            _ => {}
        }
        Vec::new()
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.themes`.
pub struct ThemesUiPlugin {
    shared: Arc<RwLock<ThemesSharedState>>,
    ui: ThemesUiState,
    popover_scroll: VirtualScrollHandle,
    popover_scroll_pending: Cell<bool>,
}

impl ThemesUiPlugin {
    fn apply_live_color(&mut self, slot: ColorSlotId, color: RgbColor) -> Vec<HostAction> {
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }
        let active_id = guard.effective_theme_id().to_string();
        let Some(mut updated) = guard.registry.get(&active_id).cloned() else {
            return Vec::new();
        };
        let disabling_system_accent = slot == ColorSlotId::Accent && guard.use_system_accent;
        if slot.read_from(&updated) == color && !disabling_system_accent {
            return Vec::new();
        }
        if disabling_system_accent {
            guard.use_system_accent = false;
        }
        slot.apply_to(&mut updated, color);
        guard.registry.upsert_custom(updated);
        guard.persist_registry();
        let cfg = guard.config_toml();
        drop(guard);

        self.ui.record_color_applied(slot, color);
        vec![
            ACTIONS.save_config(cfg),
            HostAction::NotifyAppearanceChanged,
            HostAction::NotifyPluginUi,
        ]
    }

    fn finish_import_report(&mut self, report: &ThemeImportReport) -> Vec<HostAction> {
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        guard.follow_system = false;
        guard.cli_theme_override = None;
        guard.active_theme_id.clone_from(&report.palette.id);
        guard.persist_registry();
        let cfg = guard.config_toml();
        drop(guard);

        self.ui.sync_selected_slot(&report.palette, true);
        self.ui.last_import_feedback = Some(ThemeImportFeedback::from_report(report));
        let i18n = pawsh_core::global_i18n();
        let fmt_label = i18n.msg(report.detected_format.key());
        self.ui.set_toast(
            i18n.fmt(ThemesKey::toast_imported_with_format(
                &report.palette.name,
                fmt_label.as_str(),
            )),
            false,
        );
        vec![
            ACTIONS.save_config(cfg),
            HostAction::NotifyAppearanceChanged,
            HostAction::RefreshWindowSurface,
            HostAction::NotifyPluginUi,
        ]
    }

    fn import_theme_text(&mut self, raw: &str) -> Vec<HostAction> {
        let format = self.ui.import_format;
        let result = {
            let Ok(mut guard) = self.shared.write() else {
                return Vec::new();
            };
            if !guard.active {
                return Vec::new();
            }
            guard
                .registry
                .import_theme_str_with_format(raw, format, None)
        };
        match result {
            Ok(report) => self.finish_import_report(&report),
            Err(err) => {
                let err_s = err.to_string();
                self.ui.set_toast(
                    pawsh_core::global_i18n().fmt(ThemesKey::toast_import_failed(&err_s)),
                    true,
                );
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn import_theme_path(&mut self, path: &Path) -> Vec<HostAction> {
        let format = self.ui.import_format;
        let result = {
            let Ok(mut guard) = self.shared.write() else {
                return Vec::new();
            };
            if !guard.active {
                return Vec::new();
            }
            guard.registry.import_theme_file(path, format)
        };
        match result {
            Ok(report) => {
                self.ui.import_path_focused = false;
                self.finish_import_report(&report)
            }
            Err(err) => {
                let err_s = err.to_string();
                self.ui.set_toast(
                    pawsh_core::global_i18n().fmt(ThemesKey::toast_import_failed(&err_s)),
                    true,
                );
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
        ACTIONS.id()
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
        self.ui.import_path_focused = false;
        self.ui.last_import_feedback = None;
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

    fn provide_theme_palette_for_tone(&self, system_tone: ThemeTone) -> Option<ThemePalette> {
        self.shared
            .read()
            .ok()
            .and_then(|g| g.active_palette_for_tone(system_tone))
    }

    fn provide_theme_palette_for_appearance(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
    ) -> Option<ThemePalette> {
        self.shared
            .read()
            .ok()
            .and_then(|g| g.active_palette_for_appearance(system_tone, system_accent))
    }

    fn provide_theme_palette_for_system(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
        system_high_contrast: SystemHighContrast,
    ) -> Option<ThemePalette> {
        self.shared.read().ok().and_then(|g| {
            g.active_palette_for_system(system_tone, system_accent, system_high_contrast)
        })
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![
            SettingsTabDescriptor {
                id: TAB_THEMES.to_string(),
                owner: PluginId::from(PLUGIN_ID),
                label: ThemesKey::TabThemes.key().to_string(),
                icon_path: Some(IconName::Palette.asset_path().to_string()),
                priority: 10,
            },
            SettingsTabDescriptor {
                id: TAB_COLORS.to_string(),
                owner: PluginId::from(PLUGIN_ID),
                label: ThemesKey::TabColors.key().to_string(),
                icon_path: Some(IconName::Pipette.asset_path().to_string()),
                priority: 20,
            },
        ]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        match tab_id {
            TAB_THEMES => Some(ThemesKey::TabThemesDesc.key().to_string()),
            TAB_COLORS => Some(ThemesKey::TabColorsDesc.key().to_string()),
            _ => None,
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_THEMES {
            return Vec::new();
        }
        let Ok(guard) = self.shared.read() else {
            return Vec::new();
        };
        if !guard.active {
            return Vec::new();
        }
        themes_tab::build_sub_sections(&guard, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_THEMES {
            return None;
        }
        let guard = self.shared.read().ok()?;
        if !guard.active {
            return None;
        }
        Some(themes_tab::render_themes_overview_header(
            &self.ui, &guard, view, sink,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        match tab_id {
            TAB_THEMES => {
                let guard = self.shared.read().ok()?;
                if !guard.active {
                    return None;
                }
                Some(themes_tab::render_themes_sub_section(
                    sub_section_id,
                    &self.ui,
                    &guard,
                    view,
                    sink,
                ))
            }
            TAB_COLORS => self.render_settings_tab(tab_id, view, sink),
            _ => None,
        }
    }

    fn clear_settings_input_focus(&mut self) {
        self.ui.hex_focused = false;
        self.ui.import_path_focused = false;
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
                Some(themes_tab::render_themes_tab(&self.ui, &guard, view, sink))
            }
            TAB_COLORS => {
                let guard = self.shared.read().ok()?;
                if !guard.active {
                    return None;
                }
                Some(colors_tab::render_colors_tab(&self.ui, &guard, view, sink))
            }
            _ => None,
        }
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_THEMES, ThemesKey::FollowSystemTitle.key())
                .with_anchor(themes_tab::SUB_GALLERY)
                .with_section(ThemesKey::FollowSystemSection.key())
                .with_keywords([
                    ThemesKey::FollowSystemLightTheme.key(),
                    ThemesKey::FollowSystemDarkTheme.key(),
                    ThemesKey::ToneLight.key(),
                    ThemesKey::ToneDark.key(),
                    ThemesKey::FilterDark.key(),
                    ThemesKey::FilterLight.key(),
                    ThemesKey::FilterCustom.key(),
                    "dark mode",
                    "light mode",
                    "auto theme",
                ]),
            SettingsSearchItem::new(TAB_THEMES, ThemesKey::SystemAccentTitle.key())
                .with_anchor(themes_tab::SUB_GALLERY)
                .with_section(ThemesKey::FollowSystemSection.key())
                .with_keywords([
                    ThemesKey::SystemAccentDetected.key(),
                    ThemesKey::SystemAccentEditingHint.key(),
                    "accent color",
                    "os accent",
                ]),
            SettingsSearchItem::new(TAB_THEMES, ThemesKey::AutoHighContrastTitle.key())
                .with_anchor(themes_tab::SUB_GALLERY)
                .with_section(ThemesKey::FollowSystemSection.key())
                .with_keywords([
                    ThemesKey::AutoHighContrastDarkTheme.key(),
                    ThemesKey::AutoHighContrastLightTheme.key(),
                    ThemesKey::FilterHighContrast.key(),
                    "high contrast",
                    "contrast",
                    "accessibility",
                    "a11y",
                    "hc",
                    "高对比度",
                    "无障碍",
                ]),
            SettingsSearchItem::new(TAB_THEMES, ThemesKey::SectionCommunityImport.key())
                .with_anchor(themes_tab::SUB_MANAGE)
                .with_keywords([
                    ThemesKey::ImportFormatLabel.key(),
                    ThemesKey::ImportFormatIterm2.key(),
                    ThemesKey::ImportFormatAlacritty.key(),
                    ThemesKey::ImportFormatKitty.key(),
                    ThemesKey::ImportFormatBase16.key(),
                    ThemesKey::ImportFormatWindowsTerminal.key(),
                    ThemesKey::ImportFormatPawshToml.key(),
                    ThemesKey::ImportFormatPawshJson.key(),
                    ThemesKey::ImportBtnFile.key(),
                    ThemesKey::ImportBtnClipboard.key(),
                    ".itermcolors",
                ]),
            SettingsSearchItem::new(TAB_THEMES, ThemesKey::SectionActiveTheme.key())
                .with_anchor(themes_tab::SUB_MANAGE)
                .with_keywords([
                    ThemesKey::BtnDuplicate.key(),
                    ThemesKey::BtnDelete.key(),
                    ThemesKey::BtnReset.key(),
                    ThemesKey::BtnCopyToml.key(),
                    ThemesKey::BtnCopyJson.key(),
                ]),
            SettingsSearchItem::new(TAB_COLORS, ThemesKey::ColorsSectionTerminalCore.key())
                .with_keywords([
                    ThemesKey::SlotTermBg.key(),
                    ThemesKey::SlotTermFg.key(),
                    ThemesKey::SlotCursor.key(),
                    ThemesKey::SlotCursorText.key(),
                    ThemesKey::SlotSelectionBg.key(),
                    ThemesKey::SlotSelectionFg.key(),
                    "hex",
                    "rgb",
                ]),
            SettingsSearchItem::new(TAB_COLORS, ThemesKey::ColorsSectionUiChrome.key())
                .with_keywords([
                    ThemesKey::SlotBg.key(),
                    ThemesKey::SlotSurface.key(),
                    ThemesKey::SlotElevated.key(),
                    ThemesKey::SlotBorder.key(),
                    ThemesKey::SlotText.key(),
                    ThemesKey::SlotTextMuted.key(),
                    ThemesKey::SlotAccent.key(),
                    ThemesKey::SlotSuccess.key(),
                    ThemesKey::SlotWarning.key(),
                    ThemesKey::SlotDanger.key(),
                ]),
            SettingsSearchItem::new(TAB_COLORS, ThemesKey::ColorsSectionAnsi.key()).with_keywords(
                [
                    ThemesKey::SlotAnsi0.key(),
                    ThemesKey::SlotAnsi1.key(),
                    ThemesKey::SlotAnsi2.key(),
                    ThemesKey::SlotAnsi3.key(),
                    ThemesKey::SlotAnsi4.key(),
                    ThemesKey::SlotAnsi5.key(),
                    ThemesKey::SlotAnsi6.key(),
                    ThemesKey::SlotAnsi7.key(),
                    ThemesKey::ColorsSectionAnsiHint.key(),
                    "ansi",
                    "16 colors",
                    "palette",
                ],
            ),
        ];

        if let Ok(guard) = self.shared.read() {
            for palette in guard.registry.list() {
                items.push(
                    SettingsSearchItem::new(TAB_THEMES, palette.name.clone())
                        .with_anchor(themes_tab::SUB_GALLERY)
                        .with_section(ThemesKey::TabThemes.key())
                        .with_keyword(palette.id.clone()),
                );
            }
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
        let Some(palette) =
            guard.active_palette_for_appearance(view.system_tone, view.system_accent)
        else {
            return Vec::new();
        };
        let hc_auto = guard.auto_high_contrast
            && guard.system_high_contrast.active
            && guard.cli_theme_override.is_none();
        let follow_system = guard.follow_system && guard.cli_theme_override.is_none();
        let theme_name = if hc_auto {
            format!(
                "{} ({} · {})",
                palette.name,
                view.msg(ThemesKey::BadgeHighContrast),
                view.msg(CoreKey::CommonAuto)
            )
        } else if follow_system {
            format!("{} ({})", palette.name, view.msg(CoreKey::CommonAuto))
        } else {
            palette.name
        };
        drop(guard);

        let theme = view.theme.as_ref();
        let ct = &theme.components;
        let motion = view.effective_motion();
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_THEME_POPOVER);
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
            "⌘⌥T"
        } else {
            "Ctrl+Alt+T"
        };
        let sink_click = Rc::clone(sink);

        let rest_bg = if popover_open {
            theme.control_active_bg
        } else {
            rgba(0x00000000).into()
        };
        let segment_h = view.chrome_metrics().status_segment_h;
        let radius_xs = ct.radius_xs;
        let accent = theme.accent;
        let tip = view.msg(ThemesKey::StatusbarTooltip);
        let comp_copy = *ct;

        vec![
            pawsh_ui::motion::with_hover_motion(
                "statusbar-theme-hover",
                true,
                &motion,
                move |hover_t| {
                    div()
                        .id("statusbar-theme-popover")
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
                        .gap(ui_rem(5.0))
                        .text_size(ui_rem(11.0))
                        .text_color(pawsh_ui::motion::lerp_hsla(fg, hover_fg, hover_t))
                        .tooltip(TooltipView::for_shortcut(tip, shortcut, &comp_copy, motion))
                        .on_click(move |_ev, window, cx| {
                            sink_click(ACTIONS.toggle_popover(OVERLAY_THEME_POPOVER), window, cx);
                        })
                        .child(StatusDot::new(accent).size(6.5))
                        .child(
                            div()
                                .max_w(ui_rem(140.0))
                                .min_w(ui_rem(0.0))
                                .whitespace_nowrap()
                                .truncate()
                                .child(theme_name),
                        )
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
        if overlay_id.as_str() != OVERLAY_THEME_POPOVER {
            return None;
        }
        let guard = self.shared.read().ok()?;
        if !guard.active {
            return None;
        }
        Some(popover::render_theme_popover_with_scroll(
            &guard,
            Some((&self.popover_scroll, &self.popover_scroll_pending)),
            view,
            sink,
        ))
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SYSTEM_APPEARANCE_CHANGED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        let popover_open = view
            .active_popover
            .is_some_and(|id| id.as_str() == OVERLAY_THEME_POPOVER);
        if popover_open {
            return true;
        }
        if !view.settings_open {
            return false;
        }
        match view.active_settings_tab {
            Some(TAB_THEMES) => {
                matches!(
                    view.active_settings_sub_section,
                    None | Some(themes_tab::SUB_MANAGE)
                ) && (self.ui.import_path_focused
                    || view.active_settings_sub_section == Some(themes_tab::SUB_MANAGE))
            }
            Some(TAB_COLORS) => self.ui.hex_focused,
            _ => false,
        }
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::CliFlag { flag, value } => {
                let applied = self
                    .shared
                    .write()
                    .is_ok_and(|mut g| g.apply_cli_flag(flag, value.as_deref()));
                if applied {
                    self.sync_ui_from_active(true);
                    return vec![
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                    ];
                }
            }
            HostEvent::SystemAppearanceChanged { tone } => {
                let should_notify = if let Ok(mut g) = self.shared.write() {
                    let changed = g.system_tone != *tone;
                    g.system_tone = *tone;
                    g.active && g.follow_system && changed
                } else {
                    false
                };
                if should_notify {
                    self.sync_ui_from_active(true);
                    return vec![
                        HostAction::NotifyAppearanceChanged,
                        HostAction::RefreshWindowSurface,
                        HostAction::NotifyPluginUi,
                    ];
                }
            }
            HostEvent::SystemAccentChanged { accent } => {
                let (changed, active, use_sys) = if let Ok(mut g) = self.shared.write() {
                    let changed = g.system_accent != *accent;
                    g.system_accent = *accent;
                    (changed, g.active, g.use_system_accent)
                } else {
                    (false, false, false)
                };
                if active && use_sys {
                    self.sync_ui_from_active(true);
                }
                if active && changed {
                    if use_sys {
                        return vec![
                            HostAction::NotifyAppearanceChanged,
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::SystemHighContrastChanged { state } => {
                let (changed, active, auto_hc) = if let Ok(mut g) = self.shared.write() {
                    let changed = g.system_high_contrast != *state;
                    g.system_high_contrast = *state;
                    (changed, g.active, g.auto_high_contrast)
                } else {
                    (false, false, false)
                };
                if active && changed {
                    if auto_hc {
                        self.sync_ui_from_active(true);
                        return vec![
                            HostAction::NotifyAppearanceChanged,
                            HostAction::RefreshWindowSurface,
                            HostAction::NotifyPluginUi,
                        ];
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_)
                if self.ui.hex_focused =>
            {
                self.ui.hex_focused = false;
                self.sync_ui_from_active(false);
                return vec![HostAction::NotifyPluginUi];
            }
            _ => {}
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
                self.popover_scroll_pending.set(true);
                vec![ACTIONS.toggle_popover(OVERLAY_THEME_POPOVER)]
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
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                ]
            }
            CMD_TOGGLE_FOLLOW_SYSTEM => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let next_follow = !guard.follow_system;
                let resolved = guard.set_follow_system(next_follow);
                let cfg = guard.config_toml();
                drop(guard);
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_TOGGLE_SYSTEM_ACCENT => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let next_enabled = !guard.use_system_accent;
                let resolved = guard.set_use_system_accent(next_enabled);
                let cfg = guard.config_toml();
                drop(guard);
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_TOGGLE_AUTO_HIGH_CONTRAST => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let next_enabled = !guard.auto_high_contrast;
                let resolved = guard.set_auto_high_contrast(next_enabled);
                let cfg = guard.config_toml();
                drop(guard);
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_OPEN_THEMES_SETTINGS => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::open_settings_tab(TAB_THEMES),
                ]
            }
            CMD_OPEN_COLORS_SETTINGS => {
                self.sync_ui_from_active(true);
                vec![
                    HostAction::ClosePopover,
                    HostAction::open_settings_tab(TAB_COLORS),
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
                    HostAction::open_settings_tab(TAB_COLORS),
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
                    self.ui.hex_input.collapse_selection();
                    self.sync_ui_from_active(false);
                }
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetHexSelection { anchor, cursor } => {
                self.ui.hex_focused = true;
                self.ui.hex_input.set_selection(anchor, cursor);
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
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetFollowSystem(enabled) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_follow_system(enabled);
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                self.ui.clear_toast();
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetUseSystemAccent(enabled) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_use_system_accent(enabled);
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                self.ui.clear_toast();
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetLightTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_light_theme(&theme_id);
                let cfg = guard.config_toml();
                drop(guard);

                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetDarkTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_dark_theme(&theme_id);
                let cfg = guard.config_toml();
                drop(guard);

                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetAutoHighContrast(enabled) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_auto_high_contrast(enabled);
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                self.ui.clear_toast();
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetHighContrastDarkTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_high_contrast_dark_theme(&theme_id);
                let cfg = guard.config_toml();
                drop(guard);

                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::RefreshWindowSurface,
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::SetHighContrastLightTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                let resolved = guard.set_high_contrast_light_theme(&theme_id);
                let cfg = guard.config_toml();
                drop(guard);

                if let Some(palette) = resolved {
                    self.ui.sync_selected_slot(&palette, true);
                }
                vec![
                    ACTIONS.save_config(cfg),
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
                guard.follow_system = false;
                guard.cli_theme_override = None;
                guard.active_theme_id.clone_from(&cloned.id);
                guard.persist_registry();
                let cfg = guard.config_toml();
                drop(guard);

                self.ui.hex_focused = false;
                self.ui.sync_selected_slot(&cloned, true);
                self.ui.set_toast(
                    pawsh_core::global_i18n().fmt(ThemesKey::toast_created_custom(&cloned.name)),
                    false,
                );
                vec![
                    ACTIONS.save_config(cfg),
                    HostAction::NotifyAppearanceChanged,
                    HostAction::open_settings_tab(TAB_COLORS),
                    HostAction::NotifyPluginUi,
                ]
            }
            ThemesMessage::ResetTheme(theme_id) => {
                let Ok(mut guard) = self.shared.write() else {
                    return Vec::new();
                };
                if let Some(restored) = guard.registry.reset_to_builtin(&theme_id) {
                    if guard.use_system_accent && theme_id == guard.effective_theme_id() {
                        guard.use_system_accent = false;
                    }
                    guard.persist_registry();
                    let cfg = guard.config_toml();
                    drop(guard);

                    self.ui.hex_focused = false;
                    self.ui.sync_selected_slot(&restored, true);
                    self.ui.set_toast(
                        pawsh_core::global_i18n()
                            .fmt(ThemesKey::toast_reset_builtin(&restored.name)),
                        false,
                    );
                    vec![
                        ACTIONS.save_config(cfg),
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
                    self.ui.set_toast(
                        pawsh_core::global_i18n().msg(ThemesKey::ToastDeletedCustom),
                        false,
                    );
                    vec![
                        ACTIONS.save_config(cfg),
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
                let effective_id = guard.effective_theme_id().to_string();
                let name = guard.registry.get_or_default(&effective_id).name;
                match guard.registry.export_theme_toml(&effective_id) {
                    Ok(toml_str) => {
                        drop(guard);
                        self.ui.set_toast(
                            pawsh_core::global_i18n().fmt(ThemesKey::toast_copied_toml(&name)),
                            false,
                        );
                        vec![
                            HostAction::WriteClipboard(toml_str),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        drop(guard);
                        let err_s = err.to_string();
                        self.ui.set_toast(
                            pawsh_core::global_i18n().fmt(ThemesKey::toast_export_failed(&err_s)),
                            true,
                        );
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            ThemesMessage::ExportActiveThemeJson => {
                let Ok(guard) = self.shared.read() else {
                    return Vec::new();
                };
                let effective_id = guard.effective_theme_id().to_string();
                let name = guard.registry.get_or_default(&effective_id).name;
                match guard.registry.export_theme_json(&effective_id) {
                    Ok(json_str) => {
                        drop(guard);
                        self.ui.set_toast(
                            pawsh_core::global_i18n().fmt(ThemesKey::toast_copied_json(&name)),
                            false,
                        );
                        vec![
                            HostAction::WriteClipboard(json_str),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Err(err) => {
                        drop(guard);
                        let err_s = err.to_string();
                        self.ui.set_toast(
                            pawsh_core::global_i18n().fmt(ThemesKey::toast_export_failed(&err_s)),
                            true,
                        );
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
                            pawsh_core::global_i18n().msg(ThemesKey::ToastClipboardEmpty),
                            true,
                        );
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            ThemesMessage::SetImportFormat(format) => {
                self.ui.import_format = format;
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::ImportThemeFromFileInput => {
                let raw_path = self.ui.import_path_input.text().trim().to_string();
                if raw_path.is_empty() {
                    self.ui.set_toast(
                        pawsh_core::global_i18n().msg(ThemesKey::ImportPathEmpty),
                        true,
                    );
                    vec![HostAction::NotifyPluginUi]
                } else {
                    self.import_theme_path(Path::new(&raw_path))
                }
            }
            ThemesMessage::ImportThemeFilePath(path) => self.import_theme_path(&path),
            ThemesMessage::SetImportPathFocus(focused) => {
                self.ui.import_path_focused = focused;
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetImportPath(path) => {
                self.ui.import_path_input.set_text(path);
                self.ui.import_path_focused = true;
                self.ui.last_import_feedback = None;
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::SetImportPathSelection { anchor, cursor } => {
                self.ui.import_path_focused = true;
                self.ui.import_path_input.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::ClearImportPath => {
                self.ui.import_path_input.set_text(String::new());
                self.ui.import_path_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            ThemesMessage::ClearImportFeedback => {
                self.ui.last_import_feedback = None;
                vec![HostAction::NotifyPluginUi]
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
                    self.popover_scroll_pending.set(true);
                    self.ui.sync_selected_slot(&next, true);
                    return Some(vec![
                        ACTIONS.save_config(cfg),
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
            return match self.ui.handle_hex_key_with_cx(keystroke, cx) {
                HexInputOutcome::Ignored => None,
                HexInputOutcome::UpdatedUi => Some(vec![HostAction::NotifyPluginUi]),
                HexInputOutcome::ApplyColor { slot, color } => {
                    Some(self.apply_live_color(slot, color))
                }
            };
        }

        // 3. Community theme file path input while Settings -> Themes tab is open and focused
        if view.settings_open
            && view.active_settings_tab == Some(TAB_THEMES)
            && matches!(
                view.active_settings_sub_section,
                None | Some(themes_tab::SUB_MANAGE)
            )
            && self.ui.import_path_focused
        {
            let has_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
            if !has_cmd && !keystroke.modifiers.alt && !keystroke.modifiers.function {
                if keystroke.key.as_str() == "escape" {
                    self.ui.import_path_focused = false;
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                if keystroke.key.as_str() == "enter" {
                    let raw_path = self.ui.import_path_input.text().trim().to_string();
                    if raw_path.is_empty() {
                        self.ui.set_toast(
                            pawsh_core::global_i18n().msg(ThemesKey::ImportPathEmpty),
                            true,
                        );
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    return Some(self.import_theme_path(Path::new(&raw_path)));
                }
            }
            return match self
                .ui
                .import_path_input
                .handle_keystroke(keystroke, cx, false)
            {
                pawsh_ui::TextEditOutcome::TextChanged
                | pawsh_ui::TextEditOutcome::SelectionChanged => {
                    Some(vec![HostAction::NotifyPluginUi])
                }
                pawsh_ui::TextEditOutcome::Ignored => None,
            };
        }

        None
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if view.settings_open && view.active_settings_tab == Some(TAB_COLORS) && self.ui.hex_focused
        {
            return Some(self.ui.hex_input.copy_text(false).unwrap_or_default());
        }
        if view.settings_open
            && view.active_settings_tab == Some(TAB_THEMES)
            && matches!(
                view.active_settings_sub_section,
                None | Some(themes_tab::SUB_MANAGE)
            )
            && self.ui.import_path_focused
        {
            return Some(
                self.ui
                    .import_path_input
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
            Some(TAB_THEMES)
                if self.ui.import_path_focused
                    && matches!(
                        view.active_settings_sub_section,
                        None | Some(themes_tab::SUB_MANAGE)
                    ) =>
            {
                let clean = text.replace(['\r', '\n'], "");
                self.ui.import_path_input.insert_str(&clean);
                Some(vec![HostAction::NotifyPluginUi])
            }
            Some(TAB_THEMES)
                if matches!(
                    view.active_settings_sub_section,
                    None | Some(themes_tab::SUB_MANAGE)
                ) =>
            {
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

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !view.settings_open {
            return None;
        }
        if view.active_settings_tab == Some(TAB_THEMES)
            && matches!(
                view.active_settings_sub_section,
                None | Some(themes_tab::SUB_MANAGE)
            )
            && self.ui.import_path_focused
        {
            self.ui.import_path_input.insert_str(text);
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if view.active_settings_tab != Some(TAB_COLORS) || !self.ui.hex_focused {
            return None;
        }
        match self.ui.handle_hex_text_input(text) {
            HexInputOutcome::Ignored => None,
            HexInputOutcome::UpdatedUi => Some(vec![HostAction::NotifyPluginUi]),
            HexInputOutcome::ApplyColor { slot, color } => Some(self.apply_live_color(slot, color)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use pawsh_config::PluginsConfig;
    use pawsh_core::ThemeColorSlot;
    use pawsh_plugin_api::PluginHost;
    use pawsh_ui::MotionPolicy;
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

        let (domain, ui) = create_plugin(themes_dir);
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
                ..ThemesConfig::default()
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

        // Settings tabs metadata (`themes` and `colors`) + event subscriptions.
        let tabs = ui.settings_tabs();
        let tab_ids: Vec<&str> = tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(tab_ids, vec![TAB_THEMES, TAB_COLORS]);
        assert_eq!(tabs[0].label, ThemesKey::TabThemes.key());
        assert_eq!(tabs[1].label, ThemesKey::TabColors.key());
        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_SYSTEM_APPEARANCE_CHANGED
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
        );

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
        shared
            .write()
            .unwrap()
            .activate_with(None, Some(dir.path()));

        let mut ui = ThemesUiPlugin {
            shared: Arc::clone(&shared),
            ui: ThemesUiState::default(),
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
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
        shared
            .write()
            .unwrap()
            .activate_with(None, Some(dir.path()));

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
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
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
        let fb = ui
            .ui
            .last_import_feedback
            .as_ref()
            .expect("import feedback should be recorded");
        assert_eq!(fb.detected_format, ThemeImportFormat::PawshJson);
    }

    #[test]
    fn ui_community_file_import_records_detected_format_and_contrast_warnings() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");
        let shared = Arc::new(RwLock::new(ThemesSharedState::new(themes_dir.clone())));
        shared
            .write()
            .unwrap()
            .activate_with(None, Some(dir.path()));

        let mut ui = ThemesUiPlugin {
            shared: Arc::clone(&shared),
            ui: ThemesUiState::default(),
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
        };

        // Write a Windows Terminal JSON with deliberately low terminal contrast
        let wt_path = dir.path().join("foggy.json");
        std::fs::write(
            &wt_path,
            r##"{"schemes":[{"name":"Foggy Dusk","background":"#2A2D34","foreground":"#4E525B","blue":"#61AFEF"}]}"##,
        )
        .unwrap();

        let actions = ui.import_theme_path(&wt_path);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        let palette = ui.provide_theme_palette().unwrap();
        assert_eq!(palette.id, "foggy-dusk");
        assert!(themes_dir.join("foggy-dusk.toml").exists());

        let fb = ui
            .ui
            .last_import_feedback
            .as_ref()
            .expect("community import feedback should be set");
        assert_eq!(fb.detected_format, ThemeImportFormat::WindowsTerminalJson);
        assert!(
            fb.warnings
                .iter()
                .any(|w| matches!(w, ContrastWarningKind::LowTerminalContrast { .. }))
        );
        // Even with low terminal fg/bg, derived UI text contrast must satisfy WCAG AA >= 4.5:1
        assert!(fb.ui_contrast >= 4.5);
    }

    #[test]
    fn follow_system_resolves_light_and_dark_themes_and_preserves_legacy_config() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");

        // Legacy TOML containing ONLY `active_theme` deserializes with safe Follow-System defaults.
        let legacy: toml::Value = toml::from_str(r#"active_theme = "nord""#).unwrap();
        let parsed = ThemesConfig::from_toml(Some(&legacy));
        assert_eq!(parsed.active_theme, "nord");
        assert!(!parsed.follow_system);
        assert_eq!(parsed.light_theme_id, DEFAULT_LIGHT_THEME_ID);
        assert_eq!(parsed.dark_theme_id, DEFAULT_DARK_THEME_ID);

        // Full Follow-System round-trip & live tone resolution.
        let (domain, ui) = create_plugin(themes_dir);
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        let follow_cfg = ThemesConfig {
            active_theme: "dracula".to_string(),
            follow_system: true,
            use_system_accent: false,
            light_theme_id: "tokyo-night-day".to_string(),
            dark_theme_id: "tokyo-night".to_string(),
            ..ThemesConfig::default()
        };
        let mut plugins_cfg = PluginsConfig::default();
        plugins_cfg.set_raw(PLUGIN_ID, follow_cfg.to_toml());
        host.activate_configured(&plugins_cfg, dir.path());

        let light_palette = ui
            .provide_theme_palette_for_tone(ThemeTone::Light)
            .expect("light palette");
        assert_eq!(light_palette.id, "tokyo-night-day");
        assert!(light_palette.is_light);

        let dark_palette = ui
            .provide_theme_palette_for_tone(ThemeTone::Dark)
            .expect("dark palette");
        assert_eq!(dark_palette.id, "tokyo-night");
        assert!(!dark_palette.is_light);

        // SystemAppearanceChanged updates the default active_palette() live and emits refresh actions.
        let actions = host.dispatch_host_event(&HostEvent::SystemAppearanceChanged {
            tone: ThemeTone::Light,
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert_eq!(ui.provide_theme_palette().unwrap().id, "tokyo-night-day");

        let _ = host.deactivate_plugin(&id);
    }

    #[test]
    fn i18n_bundles_have_exact_en_zh_parity() {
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
        assert!(cmd_en.contains("cmd.themes.toggle_system_accent.title"));
        assert!(cmd_en.contains("cmd.themes.toggle_system_accent.desc"));
        assert!(en_keys.contains("themes.system_accent.title"));
        assert!(en_keys.contains("themes.popover.system_accent"));
    }

    #[test]
    fn use_system_accent_serde_default_and_roundtrip() {
        // Legacy TOML without `use_system_accent` defaults to `false`
        let legacy: toml::Value = toml::from_str(r#"active_theme = "tokyo-night""#).unwrap();
        let parsed = ThemesConfig::from_toml(Some(&legacy));
        assert!(!parsed.use_system_accent);

        // Roundtrip with `use_system_accent = true`
        let cfg = ThemesConfig {
            active_theme: "dracula".to_string(),
            follow_system: true,
            use_system_accent: true,
            light_theme_id: "pawsh-porcelain".to_string(),
            dark_theme_id: "pawsh-obsidian".to_string(),
            ..ThemesConfig::default()
        };
        let encoded = cfg.to_toml();
        let decoded = ThemesConfig::from_toml(Some(&encoded));
        assert_eq!(decoded, cfg);
        assert!(decoded.use_system_accent);
    }

    #[test]
    fn provide_theme_palette_for_appearance_adapts_system_accent_across_dark_and_light() {
        let dir = TempDir::new().unwrap();
        let (domain, ui) = create_plugin(dir.path().join("themes"));
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        let cfg = ThemesConfig {
            active_theme: "pawsh-obsidian".to_string(),
            follow_system: true,
            use_system_accent: true,
            light_theme_id: "pawsh-porcelain".to_string(),
            dark_theme_id: "pawsh-obsidian".to_string(),
            ..ThemesConfig::default()
        };
        let mut plugins_cfg = PluginsConfig::default();
        plugins_cfg.set_raw(PLUGIN_ID, cfg.to_toml());
        host.activate_configured(&plugins_cfg, dir.path());

        // Command palette command is registered
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SYSTEM_ACCENT))
                .is_some()
        );

        // Balanced OS accent passes through untouched on Dark & Light
        let win_blue = RgbColor::from_u32(0x0078D4);
        let dark_balanced = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, Some(win_blue))
            .unwrap();
        assert_eq!(dark_balanced.id, "pawsh-obsidian");
        assert_eq!(dark_balanced.colors.accent, win_blue);

        let light_balanced = ui
            .provide_theme_palette_for_appearance(ThemeTone::Light, Some(win_blue))
            .unwrap();
        assert_eq!(light_balanced.id, "pawsh-porcelain");
        assert_eq!(light_balanced.colors.accent, win_blue);

        // Extreme dark accent lifted for Dark theme legibility
        let deep_navy = RgbColor::from_u32(0x000824);
        let dark_lifted = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, Some(deep_navy))
            .unwrap();
        assert!(
            dark_lifted.colors.accent.relative_luminance()
                >= pawsh_core::DARK_ACCENT_LUMINANCE_FLOOR
        );

        // Ultra-bright accent deepened for Light theme legibility
        let mac_yellow = RgbColor::from_u32(0xFFCC00);
        let light_darkened = ui
            .provide_theme_palette_for_appearance(ThemeTone::Light, Some(mac_yellow))
            .unwrap();
        assert!(
            light_darkened.colors.accent.relative_luminance()
                <= pawsh_core::LIGHT_ACCENT_LUMINANCE_CEILING
        );

        // SystemAccentChanged updates stored accent live, emits refresh, and deduplicates repeats
        let pink = RgbColor::from_u32(0xFF2D55);
        let actions =
            host.dispatch_host_event(&HostEvent::SystemAccentChanged { accent: Some(pink) });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        // Stored accent used when caller passes `None`
        let resolved_from_stored = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, None)
            .unwrap();
        assert_eq!(resolved_from_stored.colors.accent, pink);

        // Identical accent event is deduplicated (no redundant actions)
        let dup_actions =
            host.dispatch_host_event(&HostEvent::SystemAccentChanged { accent: Some(pink) });
        assert!(dup_actions.is_empty());

        // Deactivate purges command cleanly
        host.deactivate_plugin(&id).unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SYSTEM_ACCENT))
                .is_none()
        );
    }

    #[test]
    fn manual_accent_slot_edit_auto_disables_use_system_accent_and_persists() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");
        let shared = Arc::new(RwLock::new(ThemesSharedState::new(themes_dir)));
        let init_cfg = ThemesConfig {
            use_system_accent: true,
            ..ThemesConfig::default()
        }
        .to_toml();
        {
            let mut g = shared.write().unwrap();
            g.activate_with(Some(&init_cfg), Some(dir.path()));
            g.system_accent = Some(RgbColor::from_u32(0xFF3B30));
        }

        let mut ui = ThemesUiPlugin {
            shared: Arc::clone(&shared),
            ui: ThemesUiState::default(),
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
        };

        // Editing a non-accent slot keeps `use_system_accent == true`
        let _ = ui.apply_live_color(ColorSlotId::Cursor, RgbColor::from_u32(0x11EEAA));
        assert!(shared.read().unwrap().use_system_accent);

        // Editing `ColorSlotId::Accent` (even back to the theme's original accent) disables `use_system_accent`
        let original_accent = pawsh_obsidian().colors.accent;
        let actions = ui.apply_live_color(ColorSlotId::Accent, original_accent);
        assert!(!shared.read().unwrap().use_system_accent);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        let saved_cfg = actions.iter().find_map(|a| match a {
            HostAction::SavePluginConfig { config, .. } => {
                Some(ThemesConfig::from_toml(Some(config)))
            }
            _ => None,
        });
        assert!(!saved_cfg.expect("config should be saved").use_system_accent);
        assert_eq!(
            ui.provide_theme_palette_for_appearance(
                ThemeTone::Dark,
                Some(RgbColor::from_u32(0xFF3B30))
            )
            .unwrap()
            .colors
            .accent,
            original_accent
        );
    }

    #[test]
    fn auto_high_contrast_defaults_true_switches_and_reverts_and_suppresses_system_accent() {
        let legacy: toml::Value = toml::from_str(r#"active_theme = "nord""#).unwrap();
        let parsed = ThemesConfig::from_toml(Some(&legacy));
        assert!(parsed.auto_high_contrast);
        assert_eq!(parsed.high_contrast_dark_theme_id, DEFAULT_HC_DARK_THEME_ID);
        assert_eq!(
            parsed.high_contrast_light_theme_id,
            DEFAULT_HC_LIGHT_THEME_ID
        );

        let dir = TempDir::new().unwrap();
        let (domain, ui) = create_plugin(dir.path().join("themes"));
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();

        let cfg = ThemesConfig {
            active_theme: "nord".to_string(),
            follow_system: true,
            use_system_accent: true,
            light_theme_id: "pawsh-porcelain".to_string(),
            dark_theme_id: "pawsh-obsidian".to_string(),
            auto_high_contrast: true,
            high_contrast_dark_theme_id: DEFAULT_HC_DARK_THEME_ID.to_string(),
            high_contrast_light_theme_id: DEFAULT_HC_LIGHT_THEME_ID.to_string(),
        };
        let mut plugins_cfg = PluginsConfig::default();
        plugins_cfg.set_raw(PLUGIN_ID, cfg.to_toml());
        host.activate_configured(&plugins_cfg, dir.path());

        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_AUTO_HIGH_CONTRAST))
                .is_some()
        );

        // OS High Contrast Dark switches to pawsh-hc-dark and ignores OS accent override.
        let pink = RgbColor::from_u32(0xFF2D55);
        let actions = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
            state: SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Dark),
            },
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshWindowSurface))
        );
        let hc_dark = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, Some(pink))
            .unwrap();
        assert_eq!(hc_dark.id, DEFAULT_HC_DARK_THEME_ID);
        assert!(hc_dark.high_contrast);
        assert_eq!(hc_dark.colors.accent, pawsh_hc_dark().colors.accent);
        assert_ne!(hc_dark.colors.accent, pink);

        // OS High Contrast Light switches to pawsh-hc-light.
        let _ = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
            state: SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Light),
            },
        });
        let hc_light = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, Some(pink))
            .unwrap();
        assert_eq!(hc_light.id, DEFAULT_HC_LIGHT_THEME_ID);
        assert!(hc_light.high_contrast);
        assert!(hc_light.is_light);
        assert_eq!(hc_light.colors.accent, pawsh_hc_light().colors.accent);

        // Turning OS High Contrast off cleanly restores the normal theme (with OS accent active again).
        let _ = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
            state: SystemHighContrast::inactive(),
        });
        let reverted = ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, Some(pink))
            .unwrap();
        assert_eq!(reverted.id, "pawsh-obsidian");
        assert!(!reverted.high_contrast);
        assert_eq!(reverted.colors.accent, pink);

        host.deactivate_plugin(&id).unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_AUTO_HIGH_CONTRAST))
                .is_none()
        );
    }

    struct ThemesRenderHarness {
        shared: ThemesSharedState,
        ui: ThemesUiState,
        theme: Arc<pawsh_ui::ResolvedTheme>,
        motion: MotionPolicy,
        reduce_motion: bool,
        i18n: Arc<pawsh_core::I18nSnapshot>,
        terminal_settings: pawsh_config::TerminalSettings,
        commands: pawsh_plugin_api::CommandRegistry,
        services: pawsh_plugin_api::ServiceRegistry,
        window_id: pawsh_core::WindowId,
        tab_id: pawsh_core::TabId,
        scroll: VirtualScrollHandle,
        scroll_pending: Cell<bool>,
    }

    impl gpui_kit::Render for ThemesRenderHarness {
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
                system_tone: ThemeTone::Dark,
                system_accent: Some(RgbColor::from_u32(0x0078D4)),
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
                active_settings_tab: Some(TAB_THEMES),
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
                .child(themes_tab::render_themes_tab(
                    &self.ui,
                    &self.shared,
                    &view,
                    &sink,
                ))
                .child(colors_tab::render_colors_tab(
                    &self.ui,
                    &self.shared,
                    &view,
                    &sink,
                ))
                .child(popover::render_theme_popover_with_scroll(
                    &self.shared,
                    Some((&self.scroll, &self.scroll_pending)),
                    &view,
                    &sink,
                ))
        }
    }

    #[gpui_kit::test]
    fn migrated_themes_popover_and_tabs_render_cleanly_across_motion_policies(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let dir = TempDir::new().unwrap();
        let mut shared = ThemesSharedState::new(dir.path().join("themes"));
        shared.activate_with(None, Some(dir.path()));
        shared.follow_system = true;
        shared.use_system_accent = true;

        let mut host = PluginHost::new();
        let (domain, _) = create_plugin(dir.path().join("themes"));
        host.register(domain).unwrap();
        let i18n = host.i18n().snapshot();

        for (policy, reduce_motion) in [
            (MotionPolicy::ultra(), false),
            (MotionPolicy::low_end(), false),
            (MotionPolicy::instant(), false),
            (MotionPolicy::ultra(), true),
        ] {
            let shared_clone = shared.clone();
            let i18n_clone = Arc::clone(&i18n);
            let mut ui_state = ThemesUiState::default();
            ui_state.set_toast("Saved theme", false);

            let window = cx.open_window(gpui_kit::size(px(1024.0), px(720.0)), move |_, _| {
                ThemesRenderHarness {
                    shared: shared_clone,
                    ui: ui_state,
                    theme: pawsh_ui::ResolvedTheme::core_default(),
                    motion: policy,
                    reduce_motion,
                    i18n: i18n_clone,
                    terminal_settings: pawsh_config::TerminalSettings::default(),
                    commands: pawsh_plugin_api::CommandRegistry::new(),
                    services: pawsh_plugin_api::ServiceRegistry::new(),
                    window_id: pawsh_core::WindowId::new(),
                    tab_id: pawsh_core::TabId::new(),
                    scroll: VirtualScrollHandle::new(),
                    scroll_pending: Cell::new(true),
                }
            });
            cx.run_until_parked();

            // Exercise filter change (Custom empty state), HSL mode, focused/invalid hex, error banner.
            window
                .update(cx, |v, _, cx| {
                    v.ui.theme_filter = ThemeFilter::Custom;
                    v.ui.slider_mode = ColorSliderMode::Hsl;
                    v.ui.hex_focused = true;
                    v.ui.hex_invalid = true;
                    v.ui.hex_input.set_text("#ZZ");
                    v.ui.import_format = ThemeImportFormat::Iterm2;
                    v.ui.last_import_feedback = Some(ThemeImportFeedback {
                        theme_name: "Foggy Dusk".to_string(),
                        detected_format: ThemeImportFormat::WindowsTerminalJson,
                        terminal_contrast: 2.1,
                        ui_contrast: 8.4,
                        adjusted_slots_count: 2,
                        warnings: vec![ContrastWarningKind::LowTerminalContrast { ratio: 2.1 }],
                    });
                    v.ui.set_toast("Invalid color", true);
                    v.shared.follow_system = false;
                    v.shared.use_system_accent = false;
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
                    "Off/reduce_motion must schedule zero animation frames in pawsh-plugin-themes"
                );
            }
        }
    }

    #[gpui_kit::test]
    fn hex_input_supports_selection_copy_cut_paste_and_handle_copy(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{ClipboardItem, Keystroke, Modifiers, px, size};

        let dir = TempDir::new().unwrap();
        let (domain, mut ui) = create_plugin(dir.path().join("themes"));
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        let i18n = host.i18n().snapshot();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let term_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let window_id = pawsh_core::WindowId::new();
        let tab_id = pawsh_core::TabId::new();

        let make_view = || WorkspaceRenderView {
            window_id,
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: tab_id,
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1024.0), px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_COLORS),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let primary_mods = if cfg!(target_os = "macos") {
            Modifiers {
                platform: true,
                ..Modifiers::default()
            }
        } else {
            Modifiers {
                control: true,
                ..Modifiers::default()
            }
        };

        let window = cx.open_window(size(px(400.0), px(300.0)), |_, _| gpui_kit::Empty);
        window
            .update(cx, |_, window, cx| {
                ui.on_activate(None, dir.path(), window, cx);
                let view = make_view();

                // Unfocused: handle_copy returns None so terminal copy runs normally.
                assert_eq!(ui.handle_copy(&view), None);

                // Focus & select bytes 1..3 ("60" in "#60A5FA").
                ui.handle_message(
                    Box::new(ThemesMessage::SetHexSelection {
                        anchor: Some(1),
                        cursor: 3,
                    }),
                    window,
                    cx,
                );
                assert_eq!(ui.handle_copy(&view).as_deref(), Some("60"));

                // Ctrl/Cmd+C copies selection directly without leaking to terminal.
                let copy_ks = Keystroke {
                    modifiers: primary_mods,
                    key: "c".to_string(),
                    key_char: None,
                };
                assert!(ui.handle_key_down(&copy_ks, &view, window, cx).is_some());
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some("60")
                );

                // Ctrl/Cmd+X cuts "60" -> "#A5FA", caret at 1; typing "ff" inserts at caret -> "#FFA5FA".
                let cut_ks = Keystroke {
                    modifiers: primary_mods,
                    key: "x".to_string(),
                    key_char: None,
                };
                assert!(ui.handle_key_down(&cut_ks, &view, window, cx).is_some());
                assert_eq!(
                    cx.read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref(),
                    Some("60")
                );
                let typed = ui.handle_text_input("ff", &view).expect("consumed typing");
                assert!(
                    typed
                        .iter()
                        .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
                );
                assert_eq!(
                    ui.provide_theme_palette().unwrap().colors.accent,
                    RgbColor::from_u32(0xFFA5FA)
                );

                // Collapsed caret while focused: handle_copy returns Some("") (consumes shortcut).
                ui.handle_message(
                    Box::new(ThemesMessage::SetHexSelection {
                        anchor: None,
                        cursor: 3,
                    }),
                    window,
                    cx,
                );
                assert_eq!(ui.handle_copy(&view).as_deref(), Some(""));

                // Ctrl/Cmd+A selects all, then Ctrl/Cmd+V pastes "#12AB34" live.
                let select_all_ks = Keystroke {
                    modifiers: primary_mods,
                    key: "a".to_string(),
                    key_char: None,
                };
                assert!(
                    ui.handle_key_down(&select_all_ks, &view, window, cx)
                        .is_some()
                );
                assert_eq!(ui.handle_copy(&view).as_deref(), Some("#FFA5FA"));

                cx.write_to_clipboard(ClipboardItem::new_string("#12AB34".to_string()));
                let paste_ks = Keystroke {
                    modifiers: primary_mods,
                    key: "v".to_string(),
                    key_char: None,
                };
                let pasted = ui
                    .handle_key_down(&paste_ks, &view, window, cx)
                    .expect("consumed paste");
                assert!(
                    pasted
                        .iter()
                        .any(|a| matches!(a, HostAction::NotifyAppearanceChanged))
                );
                assert_eq!(
                    ui.provide_theme_palette().unwrap().colors.accent,
                    RgbColor::from_u32(0x12AB34)
                );

                // SetImportPath updates theme import path input, focuses it, and clears stale feedback
                let mut concrete = ThemesUiPlugin {
                    shared: Arc::new(RwLock::new(ThemesSharedState::new(
                        dir.path().join("themes"),
                    ))),
                    ui: ThemesUiState::default(),
                    popover_scroll: VirtualScrollHandle::new(),
                    popover_scroll_pending: Cell::new(false),
                };
                concrete.ui.last_import_feedback = Some(ThemeImportFeedback {
                    theme_name: "old".to_string(),
                    detected_format: ThemeImportFormat::Auto,
                    terminal_contrast: 7.0,
                    ui_contrast: 7.0,
                    adjusted_slots_count: 0,
                    warnings: Vec::new(),
                });
                let actions = concrete.handle_message(
                    Box::new(ThemesMessage::SetImportPath(
                        "/tmp/custom-nord.itermcolors".to_string(),
                    )),
                    window,
                    cx,
                );
                assert!(
                    actions
                        .iter()
                        .any(|a| matches!(a, HostAction::NotifyPluginUi))
                );
                assert_eq!(
                    concrete.ui.import_path_input.text(),
                    "/tmp/custom-nord.itermcolors"
                );
                assert!(concrete.ui.import_path_focused);
                assert!(concrete.ui.last_import_feedback.is_none());
            })
            .unwrap();
    }

    #[test]
    fn themes_sub_menus_keep_colors_flat_and_gate_input_focus() {
        let dir = TempDir::new().unwrap();
        let shared = Arc::new(RwLock::new(ThemesSharedState::new(
            dir.path().join("themes"),
        )));
        let domain = Box::new(ThemesPlugin {
            shared: Arc::clone(&shared),
        });
        let mut ui = ThemesUiPlugin {
            shared,
            ui: ThemesUiState::default(),
            popover_scroll: VirtualScrollHandle::new(),
            popover_scroll_pending: Cell::new(false),
        };
        let mut host = PluginHost::new();
        host.register(domain).unwrap();
        let i18n = host.i18n().snapshot();
        {
            let mut g = ui.shared.write().unwrap();
            g.activate_with(None, Some(dir.path()));
        }

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let term_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let make_view = |tab: &'static str, sub: Option<&'static str>| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: Some(RgbColor::from_u32(0x0078D4)),
            terminal_settings: &term_settings,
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
            active_settings_tab: Some(tab),
            active_settings_sub_section: sub,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let themes_overview = make_view(TAB_THEMES, None);
        let colors_view = make_view(TAB_COLORS, None);
        assert!(
            ui.settings_tab_description(TAB_THEMES, &themes_overview)
                .is_some()
        );
        assert!(
            ui.settings_tab_description(TAB_COLORS, &colors_view)
                .is_some()
        );

        // Themes tab gets 2 sub-menus; Colors tab stays flat.
        let subs = ui.settings_sub_sections(TAB_THEMES, &themes_overview);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["gallery", "manage"]);
        assert_eq!(ui.settings_sub_sections(TAB_COLORS, &colors_view).len(), 0);
        assert!(
            ui.render_settings_overview_header(TAB_THEMES, &themes_overview, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_overview_header(TAB_COLORS, &colors_view, &sink)
                .is_none()
        );
        for sub_id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_THEMES, sub_id, &themes_overview, &sink)
                    .is_some()
            );
        }

        // All TAB_THEMES search items carry a valid sub-section anchor; TAB_COLORS stay unanchored.
        for item in ui.settings_search_items(&themes_overview) {
            if item.tab_id == TAB_THEMES {
                let anchor = item.anchor_id.as_deref().expect("themes anchor set");
                assert!(ids.contains(&anchor), "unexpected anchor {anchor}");
            } else if item.tab_id == TAB_COLORS {
                assert!(item.anchor_id.is_none());
            }
        }

        // Focus gating & clear_settings_input_focus.
        assert!(!ui.wants_input(&themes_overview));
        ui.ui.import_path_focused = true;
        ui.ui.hex_focused = true;
        assert!(ui.wants_input(&make_view(TAB_THEMES, Some(themes_tab::SUB_MANAGE))));
        assert!(!ui.wants_input(&make_view(TAB_THEMES, Some(themes_tab::SUB_GALLERY))));
        assert!(ui.wants_input(&colors_view));

        ui.clear_settings_input_focus();
        assert!(!ui.ui.import_path_focused);
        assert!(!ui.ui.hex_focused);
        assert!(!ui.wants_input(&themes_overview));
        assert!(!ui.wants_input(&colors_view));
    }
}
