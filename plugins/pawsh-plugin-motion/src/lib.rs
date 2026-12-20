//! Toggleable smooth GPU-frame-paced animation & breathing cursor plugin (`pawsh.motion`).
//!
//! When enabled, supplies a smooth [`MotionPolicy`] with cubic/quintic easing curves and
//! a 30fps sine-breathing cursor (respecting both OS and config `reduce_motion`).
//! When disabled, Core automatically falls back to [`MotionPolicy::instant()`] (0ms snaps,
//! zero animation-frame requests, low-power `530ms` binary cursor blink).

pub mod curves;
pub mod i18n;

pub use curves::{
    CURSOR_BINARY_TICK, CURSOR_BREATHING_TICK, DURATION_FAST, DURATION_MODAL, DURATION_PANEL,
    DURATION_POPOVER, animate_fade_in, animate_modal_enter, animate_popover_enter,
    animate_tab_enter, binary_cursor_blink, cursor_opacity, ease_in_out_cubic, ease_out_cubic,
    ease_out_quint, spring_soft,
};

use gpui::{App, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, PawshPlugin, PluginActivateContext, PluginCapabilities,
    PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult,
};
use pawsh_ui::{IconName, MotionPolicy, UiPlugin, WorkspaceRenderView};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, RwLock};

/// Canonical plugin identifier for Pawsh's Motion plugin.
pub const PLUGIN_ID: &str = "pawsh.motion";

/// Command ID toggling `reduce_motion` inside `[plugins.settings."pawsh.motion"]`.
pub const CMD_TOGGLE_REDUCE_MOTION: &str = "pawsh.motion.toggle_reduce_motion";

/// Command ID toggling smooth sine-breathing cursor vs binary blink.
pub const CMD_TOGGLE_CURSOR_BREATHING: &str = "pawsh.motion.toggle_cursor_breathing";

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.motion"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotionConfig {
    /// When `true`, forces instant 0ms transitions and solid/static cursor even while active.
    pub reduce_motion: bool,
    /// When `true` (default), uses smooth 30fps sine-breathing cursor opacity (`0.20..=1.0`).
    /// When `false`, uses low-power `530ms` binary blink while keeping panel/modal transitions.
    pub smooth_cursor_breathing: bool,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            smooth_cursor_breathing: true,
        }
    }
}

impl MotionConfig {
    /// Deserializes [`MotionConfig`] from a raw plugin TOML table, falling back to defaults on error.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(value) = raw else {
            return Self::default();
        };
        match value.clone().try_into::<Self>() {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::warn!(?err, "invalid pawsh.motion config; using defaults");
                Self::default()
            }
        }
    }

    /// Serializes this configuration into a [`toml::Value`] for [`HostAction::SavePluginConfig`].
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Builds the active [`MotionPolicy`] respecting `reduce_motion` and cursor breathing settings.
    pub fn to_motion_policy(&self) -> MotionPolicy {
        if self.reduce_motion {
            return MotionPolicy::instant();
        }
        let (cursor_tick_interval, cursor_curve): (_, fn(f32) -> f32) =
            if self.smooth_cursor_breathing {
                (CURSOR_BREATHING_TICK, cursor_opacity)
            } else {
                (CURSOR_BINARY_TICK, binary_cursor_blink)
            };
        MotionPolicy {
            enabled: true,
            fast_duration: DURATION_FAST,
            popover_duration: DURATION_POPOVER,
            modal_duration: DURATION_MODAL,
            panel_duration: DURATION_PANEL,
            smooth_cursor_breathing: self.smooth_cursor_breathing,
            cursor_tick_interval,
            panel_easing: ease_out_cubic,
            modal_easing: ease_out_quint,
            cursor_curve,
        }
    }
}

/// Returns the default smooth [`MotionPolicy`] supplied when `pawsh.motion` is active.
pub fn smooth_motion_policy() -> MotionPolicy {
    MotionConfig::default().to_motion_policy()
}

#[derive(Default)]
struct MotionSharedState {
    active: bool,
    config: MotionConfig,
}

impl MotionSharedState {
    fn activate_with(&mut self, raw: Option<&toml::Value>) {
        self.config = MotionConfig::from_toml(raw);
        self.active = true;
    }

    fn deactivate(&mut self) {
        self.active = false;
    }

    fn policy(&self) -> Option<MotionPolicy> {
        self.active.then(|| self.config.to_motion_policy())
    }
}

fn plugin_capabilities() -> PluginCapabilities {
    PluginCapabilities::MOTION_EFFECTS
        | PluginCapabilities::COMMANDS
        | PluginCapabilities::CONFIG_STORAGE
}

/// Creates a paired `(Box<dyn PawshPlugin>, Box<dyn UiPlugin>)` for `pawsh.motion`
/// backed by shared thread-safe configuration state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(MotionSharedState::default()));
    (
        Box::new(MotionPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(MotionUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, commands, and persisted config for `pawsh.motion`.
pub struct MotionPlugin {
    shared: Arc<RwLock<MotionSharedState>>,
}

impl PawshPlugin for MotionPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Smooth Motion",
            version: env!("CARGO_PKG_VERSION"),
            description: "GPU-frame-paced drawer/modal easing curves and sine-breathing cursor animations.",
            author: "Pawsh",
            category: PluginCategory::Appearance,
            capabilities: plugin_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(ctx.raw_config());
        }
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_REDUCE_MOTION, PLUGIN_ID, "Toggle Reduce Motion")
                .with_description("Switch between smooth animations and instant 0ms transitions")
                .with_category("Appearance")
                .with_icon(IconName::Sparkles.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_CURSOR_BREATHING,
                PLUGIN_ID,
                "Toggle Breathing Cursor",
            )
            .with_description("Switch between smooth sine-breathing cursor and binary blink")
            .with_category("Appearance")
            .with_icon(IconName::Sparkles.asset_path()),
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
            guard.config = MotionConfig::from_toml(Some(config));
        }
    }
}

/// GPUI 0.3 UI companion plugin providing [`MotionPolicy`] and motion commands.
pub struct MotionUiPlugin {
    shared: Arc<RwLock<MotionSharedState>>,
}

impl UiPlugin for MotionUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        plugin_capabilities()
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write() {
            guard.activate_with(config);
        }
        vec![HostAction::NotifyAppearanceChanged]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        if let Ok(mut guard) = self.shared.write() {
            guard.deactivate();
        }
        vec![HostAction::NotifyAppearanceChanged]
    }

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        self.shared.read().ok().and_then(|g| g.policy())
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(mut guard) = self.shared.write() else {
            return Vec::new();
        };
        match command_id.as_str() {
            CMD_TOGGLE_REDUCE_MOTION => {
                guard.config.reduce_motion = !guard.config.reduce_motion;
                let config = guard.config.to_toml();
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config,
                    },
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            CMD_TOGGLE_CURSOR_BREATHING => {
                guard.config.smooth_cursor_breathing = !guard.config.smooth_cursor_breathing;
                let config = guard.config.to_toml();
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config,
                    },
                    HostAction::NotifyAppearanceChanged,
                ]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginHost;
    use pawsh_ui::AnimatedPresence;
    use std::path::PathBuf;

    #[test]
    fn easing_curves_hit_exact_endpoints() {
        for f in [
            ease_out_cubic,
            ease_out_quint,
            ease_in_out_cubic,
            spring_soft,
        ] {
            assert!((f(0.0) - 0.0).abs() < 1e-4);
            assert!((f(1.0) - 1.0).abs() < 1e-4);
            assert!(f(0.5) > 0.45 && f(0.5) <= 1.05);
        }
    }

    #[test]
    fn cursor_opacity_breathes_smoothly_and_starts_solid() {
        assert!((cursor_opacity(0.0) - 1.0).abs() < 1e-4);
        let trough = cursor_opacity(0.53);
        assert!((0.19..=0.25).contains(&trough), "unexpected trough {trough}");
        assert!((cursor_opacity(1.06) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn motion_policy_respects_reduce_motion_and_breathing_toggle() {
        let smooth = MotionConfig::default().to_motion_policy();
        assert!(smooth.enabled);
        assert!(smooth.smooth_cursor_breathing);
        assert_eq!(smooth.panel_duration, DURATION_PANEL);
        assert_eq!(smooth.modal_duration, DURATION_MODAL);
        assert_eq!(smooth.popover_duration, DURATION_POPOVER);
        assert_eq!(smooth.fast_duration, DURATION_FAST);
        assert_eq!(smooth.cursor_tick_interval, CURSOR_BREATHING_TICK);
        assert!((smooth.cursor_opacity_at(0.0, false) - 1.0).abs() < 1e-4);
        assert!(smooth.cursor_opacity_at(0.53, false) > 0.18);
        // OS reduce_motion always locks cursor solid at 1.0.
        assert_eq!(smooth.cursor_opacity_at(0.53, true), 1.0);

        // Config-level reduce_motion produces instant policy (0ms, disabled).
        let reduced = MotionConfig {
            reduce_motion: true,
            smooth_cursor_breathing: true,
        }
        .to_motion_policy();
        assert!(!reduced.enabled);
        assert!(reduced.panel_duration.is_zero());
        assert_eq!(reduced.cursor_tick_interval, CURSOR_BINARY_TICK);

        // Smooth transitions enabled, binary cursor blink chosen.
        let binary_cursor = MotionConfig {
            reduce_motion: false,
            smooth_cursor_breathing: false,
        }
        .to_motion_policy();
        assert!(binary_cursor.enabled);
        assert!(!binary_cursor.smooth_cursor_breathing);
        assert_eq!(binary_cursor.cursor_tick_interval, CURSOR_BINARY_TICK);
        assert_eq!(binary_cursor.cursor_opacity_at(0.0, false), 1.0);
        assert_eq!(binary_cursor.cursor_opacity_at(0.60, false), 0.0);
    }

    #[test]
    fn animated_presence_works_with_smooth_and_instant_policies() {
        let smooth = smooth_motion_policy();
        let mut p = AnimatedPresence::new(false, &smooth);
        assert!(!p.is_visible());
        assert_eq!(p.lerp(420.0, 0.0), 420.0);

        p.set_open(true);
        assert!(p.is_visible());
        assert!(p.is_animating());

        p.set_immediate(true);
        assert_eq!(p.value(), 1.0);
        assert_eq!(p.lerp(420.0, 0.0), 0.0);
        assert!(!p.is_animating());

        // Switching policy to instant snaps cleanly without animation.
        p.sync_policy(&MotionPolicy::instant());
        p.set_open(false);
        assert!(!p.is_visible());
        assert!(!p.is_animating());
    }

    #[test]
    fn lifecycle_activate_deactivate_toggles_provided_policy_and_commands() {
        let (domain, ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        // Inactive initially -> provides None (Core uses MotionPolicy::instant()).
        assert!(ui.provide_motion_policy().is_none());

        host.activate_configured(&pawsh_plugin_api::PluginsConfig::default(), &PathBuf::from("/tmp"));
        assert!(host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_REDUCE_MOTION))
                .is_some()
        );
        let policy = ui.provide_motion_policy().expect("active motion policy");
        assert!(policy.enabled);

        // Config change to reduce_motion updates policy live.
        host.notify_config_changed(
            &id,
            &MotionConfig {
                reduce_motion: true,
                smooth_cursor_breathing: true,
            }
            .to_toml(),
        );
        assert!(!ui.provide_motion_policy().unwrap().enabled);

        // Deactivate purges commands and drops motion policy back to None.
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_REDUCE_MOTION))
                .is_none()
        );
        assert!(ui.provide_motion_policy().is_none());
    }

    #[test]
    fn i18n_bundles_register_and_have_en_zh_parity() {
        let en_keys: std::collections::BTreeSet<&str> = i18n::BUNDLE_EN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
        let zh_keys: std::collections::BTreeSet<&str> = i18n::BUNDLE_ZH_CN
            .entries
            .iter()
            .map(|(k, _)| *k)
            .collect();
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
        assert_eq!(host.i18n().t("motion.plugin.name"), "Smooth Motion");
        host.i18n().set_locale(pawsh_core::Locale::ZhCn);
        assert_eq!(host.i18n().t("motion.plugin.name"), "平滑动效");
    }
}
