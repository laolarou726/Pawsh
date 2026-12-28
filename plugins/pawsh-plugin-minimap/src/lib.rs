//! Terminal Scrollbar Style Switcher & GPU Minimap plugin (`pawsh.minimap`) for Pawsh.
//!
//! Switches terminal scrollbars cleanly between:
//! - [`ScrollbarMode::Standard`]: Core's existing crisp 4–7 px overlay scrollbar (**zero** minimap cost).
//! - [`ScrollbarMode::Minimap`]: GPU-painted strided scrollback overview (`<= 512` buckets),
//!   interactive viewport thumb slider, click/drag scrubbing, and optional search match markers
//!   read lock-freely from `SearchOverlayStore` via `ServiceRegistry`.

pub mod config;
pub mod element;
pub mod i18n;
pub mod settings;
pub mod state;

pub use config::MinimapConfig;
pub use element::{
    MinimapElement, MinimapPromptTick, MinimapPromptTickCache, MinimapSearchTickCache,
    compute_viewport_slider, extract_mask_runs, resolve_minimap_prompt_tick_color,
    resolve_minimap_run_color, y_to_display_offset,
};
pub use state::{MinimapMessage, MinimapState};

use gpui_kit::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div, px};
use parking_lot::RwLock;
use pawsh_core::{PluginId, ScrollbarMode};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SearchOverlayStore, SettingsSearchItem, SettingsTabDescriptor,
    TerminalSessionInspector,
};
use pawsh_ui::{HostActionSink, IconName, PaneOverlayContext, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.minimap";
pub const TAB_MINIMAP: &str = "minimap";
pub const CMD_TOGGLE: &str = "minimap.toggle";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.minimap` sharing synchronized state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(MinimapState::default()));
    (
        Box::new(MinimapPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(MinimapUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin registering commands, hooks, and translations for `pawsh.minimap`.
pub struct MinimapPlugin {
    shared: Arc<RwLock<MinimapState>>,
}

impl PawshPlugin for MinimapPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Scrollbar & Minimap",
            version: env!("CARGO_PKG_VERSION"),
            description: "Switch terminal scrollbar between standard overlay mode and a GPU-painted scrollback minimap with search markers.",
            author: "Pawsh",
            category: PluginCategory::Appearance,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = true;
        st.config = MinimapConfig::from_toml(ctx.raw_config());
        drop(st);

        ctx.subscribe_hooks(HookFlags::ON_SESSION_CLOSED | HookFlags::ON_LOCALE_CHANGED)?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE, PLUGIN_ID, "Toggle Terminal Scrollbar Minimap")
                .with_description("Switch terminal scrollbar between Standard and Minimap modes")
                .with_category("Appearance")
                .with_icon(IconName::Map.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_sessions();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = MinimapConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.minimap`.
pub struct MinimapUiPlugin {
    shared: Arc<RwLock<MinimapState>>,
}

impl MinimapUiPlugin {
    fn apply_config_change(&self, f: impl FnOnce(&mut MinimapConfig)) -> Vec<HostAction> {
        let cfg = {
            let mut st = self.shared.write();
            f(&mut st.config);
            st.config = st.config.clamped();
            st.config
        };
        vec![
            HostAction::save_plugin_config(PLUGIN_ID, cfg.to_toml()),
            HostAction::RefreshScrollbarStyle,
            HostAction::NotifyPluginUi,
        ]
    }
}

impl UiPlugin for MinimapUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        40
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SESSION_CLOSED | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut st = self.shared.write();
        if !st.active {
            st.config = MinimapConfig::from_toml(config);
            st.active = true;
        }
        vec![HostAction::RefreshScrollbarStyle]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_sessions();
        vec![
            HostAction::RefreshScrollbarStyle,
            HostAction::NotifyPluginUi,
        ]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if command_id.as_str() == CMD_TOGGLE {
            let cfg = {
                let mut st = self.shared.write();
                st.toggle_mode();
                st.config
            };
            return vec![
                HostAction::save_plugin_config(PLUGIN_ID, cfg.to_toml()),
                HostAction::RefreshScrollbarStyle,
                HostAction::NotifyPluginUi,
            ];
        }
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<MinimapMessage>() else {
            return Vec::new();
        };
        match *action {
            MinimapMessage::SetMode(mode) => self.apply_config_change(|c| c.mode = mode),
            MinimapMessage::SetWidth(width) => self.apply_config_change(|c| c.width_px = width),
            MinimapMessage::SetOpacity(opacity) => {
                self.apply_config_change(|c| c.opacity = opacity)
            }
            MinimapMessage::SetReserveSpace(reserve) => {
                self.apply_config_change(|c| c.reserve_space = reserve)
            }
            MinimapMessage::SetShowSearchMarkers(show) => {
                self.apply_config_change(|c| c.show_search_markers = show)
            }
            MinimapMessage::SetShowPromptMarkers(show) => {
                self.apply_config_change(|c| c.show_prompt_markers = show)
            }
            MinimapMessage::ResetDefaults => {
                self.apply_config_change(|c| *c = MinimapConfig::default())
            }
        }
    }

    fn provides_pane_scrollbar(&self) -> bool {
        let st = self.shared.read();
        st.active && st.config.mode == ScrollbarMode::Minimap
    }

    fn pane_scrollbar_inset_px(&self) -> f32 {
        let st = self.shared.read();
        if st.active && st.config.mode == ScrollbarMode::Minimap && st.config.reserve_space {
            st.config.width_px
        } else {
            0.0
        }
    }

    fn pane_scrollbar_visual_width_px(&self) -> f32 {
        let st = self.shared.read();
        if st.active && st.config.mode == ScrollbarMode::Minimap {
            st.config.width_px
        } else {
            0.0
        }
    }

    fn render_pane_scrollbar(
        &mut self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        _window: &Window,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        // Fast-path shared read when session handles are already initialized (zero write-lock
        // contention on steady-state render frames).
        let (cfg, drag_flag, search_tick_cache, prompt_tick_cache) = {
            let existing = {
                let st = self.shared.read();
                if !st.active || st.config.mode != ScrollbarMode::Minimap {
                    return None;
                }
                st.try_session_handles(ctx.session_id)
                    .map(|(flag, search_cache, prompt_cache)| {
                        (st.config, flag, search_cache, prompt_cache)
                    })
            };
            if let Some(found) = existing {
                found
            } else {
                let mut st = self.shared.write();
                if !st.active || st.config.mode != ScrollbarMode::Minimap {
                    return None;
                }
                let cfg = st.config;
                let (flag, search_cache, prompt_cache) = st.session_handles(ctx.session_id);
                (cfg, flag, search_cache, prompt_cache)
            }
        };

        let inspector = view.services.get::<Arc<dyn TerminalSessionInspector>>()?;
        let raw_pane_h = f32::from(ctx.pane_bounds.size.height);
        let pane_h = if raw_pane_h >= 1.0 {
            raw_pane_h
        } else {
            f32::from(view.viewport_size.height)
        }
        .max(64.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "pane_h is clamped >= 64.0 and the resulting bucket count is clamped to [32, 512]"
        )]
        let max_buckets = ((pane_h * 0.5).ceil() as usize).clamp(32, 512);
        // Reads from `SessionWorkerHandle`'s lock-free `ArcSwap` minimap publication.
        let minimap = inspector.sample_minimap(ctx.session_id, max_buckets)?;

        let search_matches = cfg
            .show_search_markers
            .then(|| {
                view.services
                    .get::<SearchOverlayStore>()
                    .and_then(|store| store.get(ctx.session_id))
            })
            .flatten();

        let elem = MinimapElement::new(
            ctx.session_id,
            cfg.width_px,
            cfg.opacity,
            cfg.reserve_space,
            ctx.display_offset,
            ctx.scroll_pos_lines,
            ctx.history_size,
            ctx.rows,
            minimap,
            search_matches,
            Arc::clone(view.theme),
            view.terminal_settings.bold_as_bright,
            drag_flag,
            Rc::clone(sink),
        )
        .with_search_tick_cache(search_tick_cache)
        .with_prompt_markers(cfg.show_prompt_markers)
        .with_prompt_tick_cache(prompt_tick_cache);

        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(cfg.width_px))
                .cursor_pointer()
                .child(elem)
                .into_any_element(),
        )
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_MINIMAP.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::MinimapKey::TabLabel.key().to_string(),
            icon_path: Some(IconName::Map.asset_path().to_string()),
            priority: 44,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_MINIMAP {
            return None;
        }
        let cfg = self.shared.read().config;
        Some(settings::render_settings_tab(cfg, view, sink))
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::MinimapKey as K;
        vec![
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsModeSection.key())
                .with_section(K::SettingsTitle.key())
                .with_keywords([
                    K::SettingsModeStandard.key(),
                    K::SettingsModeMinimap.key(),
                    "scrollbar",
                    "minimap",
                ]),
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsWidth.key())
                .with_section(K::SettingsTitle.key()),
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsOpacity.key())
                .with_section(K::SettingsTitle.key()),
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsReserveSpace.key())
                .with_section(K::SettingsTitle.key())
                .with_description(K::SettingsReserveSpaceDesc.key()),
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsSearchMarkers.key())
                .with_section(K::SettingsTitle.key()),
            SettingsSearchItem::new(TAB_MINIMAP, K::SettingsPromptMarkers.key())
                .with_section(K::SettingsTitle.key())
                .with_keywords(["prompt", "osc133", "ticks", "markers"]),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginHost;
    use std::path::Path;

    #[test]
    fn minimap_lifecycle_mode_switching_and_inset_reporting() {
        let mut host = PluginHost::new();
        let (domain, ui) = create_plugin();
        assert_eq!(domain.manifest().capabilities, ui.capabilities());

        let id = host.register(domain).unwrap();
        let cfg = pawsh_plugin_api::PluginsConfig::default();
        host.activate_plugin(&id, &cfg, Path::new(".")).unwrap();
        assert!(host.commands().get(&CommandId::new(CMD_TOGGLE)).is_some());

        // Default mode is Standard -> zero scrollbar replacement, zero inset.
        assert!(!ui.provides_pane_scrollbar());
        assert_eq!(ui.pane_scrollbar_inset_px(), 0.0);

        // Switching to Minimap via config activates replacement & reserves width_px.
        let mut table = toml::map::Map::new();
        table.insert(
            "mode".to_string(),
            toml::Value::String("minimap".to_string()),
        );
        table.insert("width_px".to_string(), toml::Value::Float(80.0));
        table.insert("reserve_space".to_string(), toml::Value::Boolean(true));
        host.notify_config_changed(&id, &toml::Value::Table(table.clone()));

        assert!(ui.provides_pane_scrollbar());
        assert!((ui.pane_scrollbar_inset_px() - 80.0).abs() < 0.01);
        assert!((ui.pane_scrollbar_visual_width_px() - 80.0).abs() < 0.01);

        // Overlay mode (reserve_space = false) clears column inset while keeping visual width.
        let mut overlay_tbl = table.clone();
        overlay_tbl.insert("reserve_space".to_string(), toml::Value::Boolean(false));
        host.notify_config_changed(&id, &toml::Value::Table(overlay_tbl));
        assert!(ui.provides_pane_scrollbar());
        assert_eq!(ui.pane_scrollbar_inset_px(), 0.0);
        assert!((ui.pane_scrollbar_visual_width_px() - 80.0).abs() < 0.01);

        // Switching back to Standard disables minimap cleanly.
        let mut std_tbl = toml::map::Map::new();
        std_tbl.insert(
            "mode".to_string(),
            toml::Value::String("standard".to_string()),
        );
        host.notify_config_changed(&id, &toml::Value::Table(std_tbl));
        assert!(!ui.provides_pane_scrollbar());
        assert_eq!(ui.pane_scrollbar_inset_px(), 0.0);
        assert_eq!(ui.pane_scrollbar_visual_width_px(), 0.0);

        host.deactivate_plugin(&id).unwrap();
        assert!(!ui.provides_pane_scrollbar());
        assert_eq!(ui.pane_scrollbar_inset_px(), 0.0);
    }

    #[test]
    fn minimap_state_caches_and_cleans_up_per_session_search_tick_caches() {
        let mut state = MinimapState::default();
        let sid = pawsh_core::SessionId::new();
        assert!(state.try_session_handles(sid).is_none());

        let (drag1, cache1, prompt1) = state.session_handles(sid);
        let (drag2, cache2, prompt2) = state
            .try_session_handles(sid)
            .expect("read fast-path should find initialized session handles");
        assert!(Arc::ptr_eq(&drag1, &drag2));
        assert!(Arc::ptr_eq(&cache1, &cache2));
        assert!(Arc::ptr_eq(&prompt1, &prompt2));

        state.forget_session(sid);
        assert!(state.try_session_handles(sid).is_none());

        let _ = state.session_handles(sid);
        state.clear_sessions();
        assert!(state.try_session_handles(sid).is_none());
    }
}
